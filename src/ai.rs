use crate::{
    preferences::{AiEngine, AiSettings, ApiProtocol, LocalAgentKind, ThinkingEffort},
    profiles,
};
use eframe::egui::Context;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, OnceLock, RwLock,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{SystemTime, UNIX_EPOCH},
};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub const AI_KEY_CREDENTIAL_ID: &str = "dockline_ai_api_key";

#[derive(Clone, Copy, Debug)]
pub struct ApiPreset {
    pub name: &'static str,
    pub protocol: ApiProtocol,
    pub base_url: &'static str,
    pub default_model: &'static str,
}

pub const API_PRESETS: &[ApiPreset] = &[
    ApiPreset {
        name: "OpenAI",
        protocol: ApiProtocol::OpenAiCompatible,
        base_url: "https://api.openai.com/v1",
        default_model: "gpt-4o-mini",
    },
    ApiPreset {
        name: "DeepSeek",
        protocol: ApiProtocol::OpenAiCompatible,
        base_url: "https://api.deepseek.com/v1",
        default_model: "deepseek-chat",
    },
    ApiPreset {
        name: "Qwen / DashScope",
        protocol: ApiProtocol::OpenAiCompatible,
        base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1",
        default_model: "qwen-plus",
    },
    ApiPreset {
        name: "Zhipu / GLM",
        protocol: ApiProtocol::OpenAiCompatible,
        base_url: "https://open.bigmodel.cn/api/paas/v4",
        default_model: "glm-4-plus",
    },
    ApiPreset {
        name: "SiliconFlow",
        protocol: ApiProtocol::OpenAiCompatible,
        base_url: "https://api.siliconflow.cn/v1",
        default_model: "Qwen/Qwen2.5-Coder-32B-Instruct",
    },
    ApiPreset {
        name: "Ollama (local)",
        protocol: ApiProtocol::OpenAiCompatible,
        base_url: "http://127.0.0.1:11434/v1",
        default_model: "qwen2.5-coder:7b",
    },
    ApiPreset {
        name: "Anthropic Claude",
        protocol: ApiProtocol::Anthropic,
        base_url: "https://api.anthropic.com/v1",
        default_model: "claude-sonnet-4-20250514",
    },
];

#[derive(Clone, Debug)]
pub struct ChatMessage {
    pub role: ChatRole,
    pub text: String,
    pub updated_file: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ChatRole {
    User,
    Assistant,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ActiveContextManifest {
    pub tab_id: u64,
    pub tab_title: String,
    pub backing_file: String,
    pub is_draft: bool,
    pub connection_name: Option<String>,
    pub mysql_version: Option<String>,
    pub active_schema: Option<String>,
    pub cursor_line: usize,
    pub cursor_col: usize,
    pub updated_at_epoch_secs: u64,
}

#[derive(Clone, Debug)]
pub struct TabContextSnapshot {
    pub tab_id: u64,
    pub tab_title: String,
    pub backing_file: PathBuf,
    pub is_draft: bool,
    pub connection_name: Option<String>,
    pub mysql_version: Option<String>,
    pub active_schema: Option<String>,
    pub cursor_line: usize,
    pub cursor_col: usize,
    pub full_sql: String,
    pub selection: String,
    pub last_error: Option<String>,
    pub schema_summary: String,
}

#[derive(Clone, Debug)]
pub struct DetectedAgent {
    pub kind: LocalAgentKind,
    pub path: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ModelInfo {
    pub id: String,
    pub display_name: String,
    pub provider: String,
    pub description: String,
    pub context_window: Option<String>,
    pub max_output: Option<String>,
    pub supports_thinking: bool,
    pub supported_efforts: Vec<ThinkingEffort>,
    pub default_effort: Option<ThinkingEffort>,
    pub supports_images: bool,
}

impl ModelInfo {
    pub fn short_label(&self) -> &str {
        if self.display_name.trim().is_empty() {
            &self.id
        } else {
            &self.display_name
        }
    }

    pub fn metadata_line(&self) -> String {
        let mut parts = Vec::new();
        if !self.provider.is_empty() {
            parts.push(self.provider.clone());
        }
        if let Some(ctx) = &self.context_window {
            parts.push(format!("{ctx} ctx"));
        }
        if let Some(out) = &self.max_output {
            parts.push(format!("{out} out"));
        }
        if self.supports_thinking {
            parts.push("thinking".to_owned());
        }
        if self.supports_images {
            parts.push("vision".to_owned());
        }
        parts.join(" · ")
    }
}

#[derive(Clone, Debug, Default)]
pub struct ModelCatalog {
    pub models: Vec<ModelInfo>,
    pub default_model: Option<String>,
    pub default_effort: Option<ThinkingEffort>,
    pub source: String,
}

impl ModelCatalog {
    pub fn find_model(&self, id: &str) -> Option<&ModelInfo> {
        let trimmed = id.trim();
        if trimmed.is_empty() {
            return self
                .default_model
                .as_deref()
                .and_then(|d| self.models.iter().find(|m| m.id.eq_ignore_ascii_case(d)));
        }
        self.models
            .iter()
            .find(|m| m.id.eq_ignore_ascii_case(trimmed))
            .or_else(|| {
                // Allow matching suffix when provider prefix was omitted (e.g. Pi defaultModel).
                self.models.iter().find(|m| {
                    m.id.ends_with(&format!("/{trimmed}"))
                        || m.display_name.eq_ignore_ascii_case(trimmed)
                })
            })
    }
}

pub fn backend_cache_key(settings: &AiSettings) -> String {
    match settings.engine {
        AiEngine::DirectApi => format!(
            "api:{:?}:{}:{}",
            settings.protocol,
            settings.base_url.trim().trim_end_matches('/'),
            settings.api_key_credential_id.as_deref().unwrap_or("")
        ),
        AiEngine::LocalAgent => format!(
            "agent:{:?}:{}",
            settings.agent_kind,
            settings.agent_custom_path.trim()
        ),
    }
}

pub fn effort_options_for(settings: &AiSettings, model: Option<&ModelInfo>) -> Vec<ThinkingEffort> {
    let mut out = vec![ThinkingEffort::Auto];
    if let Some(info) = model
        && !info.supported_efforts.is_empty()
    {
        for &e in &info.supported_efforts {
            if e != ThinkingEffort::Auto && !out.contains(&e) {
                out.push(e);
            }
        }
        return out;
    }
    let defaults: &[ThinkingEffort] = match settings.engine {
        AiEngine::DirectApi => match settings.protocol {
            ApiProtocol::OpenAiCompatible => &[
                ThinkingEffort::Off,
                ThinkingEffort::Minimal,
                ThinkingEffort::Low,
                ThinkingEffort::Medium,
                ThinkingEffort::High,
                ThinkingEffort::XHigh,
            ],
            ApiProtocol::Anthropic => &[
                ThinkingEffort::Off,
                ThinkingEffort::Low,
                ThinkingEffort::Medium,
                ThinkingEffort::High,
                ThinkingEffort::Max,
            ],
        },
        AiEngine::LocalAgent => match settings.agent_kind {
            LocalAgentKind::Agy => &[
                ThinkingEffort::Low,
                ThinkingEffort::Medium,
                ThinkingEffort::High,
                ThinkingEffort::XHigh,
                ThinkingEffort::Max,
            ],
            LocalAgentKind::Codex => &[
                ThinkingEffort::Off,
                ThinkingEffort::Low,
                ThinkingEffort::Medium,
                ThinkingEffort::High,
                ThinkingEffort::XHigh,
                ThinkingEffort::Max,
            ],
            LocalAgentKind::Pi => &[
                ThinkingEffort::Off,
                ThinkingEffort::Minimal,
                ThinkingEffort::Low,
                ThinkingEffort::Medium,
                ThinkingEffort::High,
                ThinkingEffort::XHigh,
                ThinkingEffort::Max,
            ],
        },
    };
    out.extend_from_slice(defaults);
    out
}

pub fn format_token_count(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        let m = tokens as f64 / 1_000_000.0;
        if (m - m.round()).abs() < 0.05 {
            format!("{}M", m.round() as u64)
        } else {
            format!("{m:.1}M")
        }
    } else if tokens >= 1_000 {
        let k = tokens as f64 / 1_000.0;
        if (k - k.round()).abs() < 0.05 {
            format!("{}K", k.round() as u64)
        } else {
            format!("{k:.1}K")
        }
    } else {
        tokens.to_string()
    }
}

pub fn fetch_models_async(
    ctx: Context,
    settings: AiSettings,
    api_key: String,
) -> Receiver<Result<ModelCatalog, String>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let res = match settings.engine {
            AiEngine::DirectApi => fetch_direct_api_models(&settings, &api_key),
            AiEngine::LocalAgent => fetch_local_agent_models(&settings),
        };
        let _ = tx.send(res);
        ctx.request_repaint();
    });
    rx
}

fn fetch_direct_api_models(settings: &AiSettings, api_key: &str) -> Result<ModelCatalog, String> {
    let base = settings.base_url.trim().trim_end_matches('/');
    if base.is_empty() {
        return Err("Base URL cannot be empty.".into());
    }
    let root = base
        .strip_suffix("/chat/completions")
        .or_else(|| base.strip_suffix("/messages"))
        .unwrap_or(base);
    let models_url = if root.ends_with("/models") {
        root.to_owned()
    } else {
        format!("{root}/models")
    };
    let headers: Vec<(&str, String)> = match settings.protocol {
        ApiProtocol::OpenAiCompatible => {
            let mut h = vec![("Accept", "application/json".to_owned())];
            if !api_key.trim().is_empty() {
                h.push(("Authorization", format!("Bearer {}", api_key.trim())));
            }
            h
        }
        ApiProtocol::Anthropic => vec![
            ("Accept", "application/json".to_owned()),
            ("x-api-key", api_key.trim().to_owned()),
            ("anthropic-version", "2023-06-01".to_owned()),
        ],
    };

    let primary = http_get_bytes(&models_url, &headers);
    match primary {
        Ok(bytes) => {
            let text = String::from_utf8_lossy(&bytes);
            let mut catalog = parse_api_models_json(&text, settings.protocol)?;
            catalog.source = models_url;
            Ok(catalog)
        }
        Err(primary_err) => {
            // Fallback for local Ollama servers (/api/tags)
            if settings.protocol == ApiProtocol::OpenAiCompatible
                && (root.contains("127.0.0.1") || root.contains("localhost"))
            {
                let ollama_origin = root.strip_suffix("/v1").unwrap_or(root);
                let tags_url = format!("{ollama_origin}/api/tags");
                if let Ok(bytes) =
                    http_get_bytes(&tags_url, &[("Accept", "application/json".into())])
                    && let Ok(mut catalog) =
                        parse_ollama_tags_json(&String::from_utf8_lossy(&bytes))
                {
                    catalog.source = tags_url;
                    return Ok(catalog);
                }
            }
            Err(primary_err)
        }
    }
}

fn infer_api_model_thinking(id: &str, protocol: ApiProtocol) -> (bool, Vec<ThinkingEffort>) {
    let lower = id.to_ascii_lowercase();
    match protocol {
        ApiProtocol::Anthropic => {
            let supports = lower.contains("claude-3-7")
                || lower.contains("claude-3.7")
                || lower.contains("claude-4")
                || lower.contains("claude-5")
                || lower.contains("sonnet-4")
                || lower.contains("opus-4")
                || lower.contains("sonnet-5")
                || lower.contains("opus-5");
            if supports {
                (
                    true,
                    vec![
                        ThinkingEffort::Off,
                        ThinkingEffort::Low,
                        ThinkingEffort::Medium,
                        ThinkingEffort::High,
                        ThinkingEffort::Max,
                    ],
                )
            } else {
                (false, vec![ThinkingEffort::Off])
            }
        }
        ApiProtocol::OpenAiCompatible => {
            let supports = lower.starts_with("o1")
                || lower.starts_with("o3")
                || lower.starts_with("o4")
                || lower.contains("/o1")
                || lower.contains("/o3")
                || lower.contains("/o4")
                || lower.contains("gpt-5")
                || lower.contains("gpt-6")
                || lower.contains("reasoner")
                || lower.contains("thinking")
                || lower.contains("deepseek-r")
                || lower.contains("deepseek-v4")
                || lower.contains("qwq")
                || lower.contains("qwen3")
                || lower.contains("gemini-2.5")
                || lower.contains("gemini-3")
                || lower.contains("gemini-4")
                || lower.contains("claude-3.7")
                || lower.contains("claude-4")
                || lower.contains("claude-5")
                || lower.contains("glm-4.5")
                || lower.contains("glm-5");
            if supports {
                (
                    true,
                    vec![
                        ThinkingEffort::Off,
                        ThinkingEffort::Minimal,
                        ThinkingEffort::Low,
                        ThinkingEffort::Medium,
                        ThinkingEffort::High,
                        ThinkingEffort::XHigh,
                    ],
                )
            } else {
                (false, vec![ThinkingEffort::Off])
            }
        }
    }
}

pub fn parse_api_models_json(body: &str, protocol: ApiProtocol) -> Result<ModelCatalog, String> {
    let val: serde_json::Value =
        serde_json::from_str(body).map_err(|e| format!("Invalid /models JSON: {e}"))?;
    let arr = val
        .get("data")
        .and_then(|v| v.as_array())
        .or_else(|| val.get("models").and_then(|v| v.as_array()))
        .or_else(|| val.as_array())
        .ok_or_else(|| "API response does not contain a model list.".to_owned())?;

    let mut models = Vec::new();
    for item in arr {
        let Some(id) = item
            .get("id")
            .or_else(|| item.get("slug"))
            .or_else(|| item.get("name"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let display_name = item
            .get("display_name")
            .or_else(|| item.get("name"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(id)
            .to_owned();
        let provider = item
            .get("owned_by")
            .or_else(|| item.get("provider"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_owned();
        let description = item
            .get("description")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_owned();
        let ctx_num = item
            .get("context_window")
            .or_else(|| item.get("context_length"))
            .or_else(|| item.get("max_context_length"))
            .or_else(|| item.get("max_input_tokens"))
            .or_else(|| {
                item.get("top_provider")
                    .and_then(|t| t.get("context_length"))
            })
            .and_then(|v| v.as_u64());
        let out_num = item
            .get("max_output_tokens")
            .or_else(|| item.get("max_completion_tokens"))
            .or_else(|| item.get("max_tokens"))
            .or_else(|| {
                item.get("top_provider")
                    .and_then(|t| t.get("max_completion_tokens"))
            })
            .and_then(|v| v.as_u64());

        let mut supported_efforts = Vec::new();
        if let Some(levels) = item
            .get("supported_reasoning_levels")
            .and_then(|v| v.as_array())
        {
            for lv in levels {
                let raw = lv
                    .as_str()
                    .or_else(|| lv.get("effort").and_then(|e| e.as_str()));
                if let Some(eff) = raw.and_then(ThinkingEffort::parse_level)
                    && !supported_efforts.contains(&eff)
                {
                    supported_efforts.push(eff);
                }
            }
        }
        let (supports_thinking, supported_efforts) = if !supported_efforts.is_empty() {
            let has_think = supported_efforts.iter().any(|&e| e != ThinkingEffort::Off);
            (has_think, supported_efforts)
        } else {
            infer_api_model_thinking(id, protocol)
        };
        let default_effort = item
            .get("default_reasoning_level")
            .and_then(|v| v.as_str())
            .and_then(ThinkingEffort::parse_level);
        let supports_images = item
            .get("input_modalities")
            .and_then(|v| v.as_array())
            .is_some_and(|arr| {
                arr.iter()
                    .any(|m| m.as_str().is_some_and(|s| s.eq_ignore_ascii_case("image")))
            });

        models.push(ModelInfo {
            id: id.to_owned(),
            display_name,
            provider,
            description,
            context_window: ctx_num.map(format_token_count),
            max_output: out_num.map(format_token_count),
            supports_thinking,
            supported_efforts,
            default_effort,
            supports_images,
        });
    }

    models.sort_by(|a, b| a.id.cmp(&b.id));
    models.dedup_by(|a, b| a.id.eq_ignore_ascii_case(&b.id));
    Ok(ModelCatalog {
        models,
        default_model: None,
        default_effort: None,
        source: String::new(),
    })
}

pub fn parse_ollama_tags_json(body: &str) -> Result<ModelCatalog, String> {
    let val: serde_json::Value =
        serde_json::from_str(body).map_err(|e| format!("Invalid Ollama /api/tags JSON: {e}"))?;
    let arr = val
        .get("models")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "Ollama response missing models array.".to_owned())?;
    let mut models = Vec::new();
    for item in arr {
        let Some(name) = item.get("name").and_then(|v| v.as_str()) else {
            continue;
        };
        let details = item.get("details");
        let family = details
            .and_then(|d| d.get("family"))
            .and_then(|v| v.as_str())
            .unwrap_or("ollama");
        let param_size = details
            .and_then(|d| d.get("parameter_size"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let (supports_thinking, supported_efforts) =
            infer_api_model_thinking(name, ApiProtocol::OpenAiCompatible);
        models.push(ModelInfo {
            id: name.to_owned(),
            display_name: name.to_owned(),
            provider: family.to_owned(),
            description: param_size.to_owned(),
            context_window: None,
            max_output: None,
            supports_thinking,
            supported_efforts,
            default_effort: None,
            supports_images: false,
        });
    }
    Ok(ModelCatalog {
        models,
        default_model: None,
        default_effort: None,
        source: String::new(),
    })
}

fn fetch_local_agent_models(settings: &AiSettings) -> Result<ModelCatalog, String> {
    match settings.agent_kind {
        LocalAgentKind::Codex => fetch_codex_models(),
        LocalAgentKind::Agy => fetch_agy_models(settings),
        LocalAgentKind::Pi => fetch_pi_models(settings),
    }
}

fn home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .or_else(std::env::home_dir)
    }
    #[cfg(not(windows))]
    {
        std::env::home_dir()
    }
}

fn parse_top_level_toml_string(toml: &str, key: &str) -> Option<String> {
    for raw in toml.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            break;
        }
        if let Some((k, v)) = line.split_once('=')
            && k.trim() == key
        {
            let val = v.split('#').next().unwrap_or("").trim();
            let unquoted = val
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .or_else(|| val.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
                .unwrap_or(val);
            if !unquoted.is_empty() {
                return Some(unquoted.to_owned());
            }
        }
    }
    None
}

fn fetch_codex_models() -> Result<ModelCatalog, String> {
    let home = home_dir().ok_or_else(|| "Could not determine user home directory.".to_owned())?;
    let codex_dir = home.join(".codex");
    let config_toml = fs::read_to_string(codex_dir.join("config.toml")).unwrap_or_default();
    let default_model = parse_top_level_toml_string(&config_toml, "model");
    let default_effort = parse_top_level_toml_string(&config_toml, "model_reasoning_effort")
        .and_then(|s| ThinkingEffort::parse_level(&s));

    let cache_path = codex_dir.join("models_cache.json");
    if let Ok(raw) = fs::read_to_string(&cache_path) {
        let mut catalog = parse_codex_models_cache_json(&raw)?;
        catalog.default_model = default_model;
        catalog.default_effort = default_effort;
        catalog.source = cache_path.display().to_string();
        return Ok(catalog);
    }

    if let Some(model_id) = default_model.clone() {
        return Ok(ModelCatalog {
            models: vec![ModelInfo {
                id: model_id.clone(),
                display_name: model_id,
                provider: "codex".into(),
                description: String::new(),
                context_window: None,
                max_output: None,
                supports_thinking: true,
                supported_efforts: vec![
                    ThinkingEffort::Low,
                    ThinkingEffort::Medium,
                    ThinkingEffort::High,
                    ThinkingEffort::XHigh,
                    ThinkingEffort::Max,
                ],
                default_effort,
                supports_images: true,
            }],
            default_model,
            default_effort,
            source: codex_dir.join("config.toml").display().to_string(),
        });
    }

    Err("Codex models_cache.json not found. Run `codex` once to populate the model cache.".into())
}

pub fn parse_codex_models_cache_json(raw: &str) -> Result<ModelCatalog, String> {
    let val: serde_json::Value =
        serde_json::from_str(raw).map_err(|e| format!("Invalid Codex models_cache.json: {e}"))?;
    let arr = val
        .get("models")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "Codex models_cache.json missing models array.".to_owned())?;

    let mut models = Vec::new();
    for item in arr {
        if item.get("visibility").and_then(|v| v.as_str()) == Some("hide") {
            continue;
        }
        let Some(slug) = item.get("slug").and_then(|v| v.as_str()) else {
            continue;
        };
        let display_name = item
            .get("display_name")
            .and_then(|v| v.as_str())
            .unwrap_or(slug)
            .to_owned();
        let description = item
            .get("description")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned();
        let provider = slug
            .split_once('/')
            .map_or_else(|| "codex".to_owned(), |(p, _)| p.to_owned());
        let ctx_num = item
            .get("context_window")
            .or_else(|| item.get("max_context_window"))
            .and_then(|v| v.as_u64());
        let default_effort = item
            .get("default_reasoning_level")
            .and_then(|v| v.as_str())
            .and_then(ThinkingEffort::parse_level);
        let mut supported_efforts = Vec::new();
        if let Some(levels) = item
            .get("supported_reasoning_levels")
            .and_then(|v| v.as_array())
        {
            for lv in levels {
                if let Some(eff_str) = lv.get("effort").and_then(|v| v.as_str())
                    && let Some(eff) = ThinkingEffort::parse_level(eff_str)
                    && !supported_efforts.contains(&eff)
                {
                    supported_efforts.push(eff);
                }
            }
        }
        let supports_thinking = supported_efforts.iter().any(|&e| e != ThinkingEffort::Off);
        let supports_images = item
            .get("input_modalities")
            .and_then(|v| v.as_array())
            .is_some_and(|mods| {
                mods.iter()
                    .any(|m| m.as_str().is_some_and(|s| s.eq_ignore_ascii_case("image")))
            });
        models.push(ModelInfo {
            id: slug.to_owned(),
            display_name,
            provider,
            description,
            context_window: ctx_num.map(format_token_count),
            max_output: None,
            supports_thinking,
            supported_efforts,
            default_effort,
            supports_images,
        });
    }

    Ok(ModelCatalog {
        models,
        default_model: None,
        default_effort: None,
        source: String::new(),
    })
}

fn fetch_agy_models(settings: &AiSettings) -> Result<ModelCatalog, String> {
    let bin = resolve_agent_binary(LocalAgentKind::Agy, &settings.agent_custom_path)
        .ok_or_else(|| "Could not find AGY CLI executable.".to_owned())?;
    let mut cmd = build_cli_command(&bin);
    cmd.arg("models");
    let out = cmd
        .output()
        .map_err(|e| format!("Failed to run agy models: {e}"))?;
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let mut catalog = parse_agy_models_output(&combined)?;
    catalog.source = "agy models".into();
    Ok(catalog)
}

pub fn parse_agy_models_output(output: &str) -> Result<ModelCatalog, String> {
    let mut models = Vec::new();
    for raw in output.lines() {
        let line = raw.trim();
        if line.is_empty()
            || line.starts_with("Fetching ")
            || line.starts_with("Usage:")
            || line.starts_with("Warning:")
        {
            continue;
        }
        let Some((id, label)) = line.split_once('\t') else {
            continue;
        };
        let id = id.trim();
        let label = label.trim();
        if id.is_empty() {
            continue;
        }
        let default_effort = if id.ends_with("-xhigh") {
            Some(ThinkingEffort::XHigh)
        } else if id.ends_with("-high") {
            Some(ThinkingEffort::High)
        } else if id.ends_with("-medium") {
            Some(ThinkingEffort::Medium)
        } else if id.ends_with("-low") {
            Some(ThinkingEffort::Low)
        } else {
            None
        };
        let provider = if id.starts_with("gemini") {
            "Google"
        } else if id.starts_with("claude") {
            "Anthropic"
        } else {
            "AGY"
        };
        models.push(ModelInfo {
            id: id.to_owned(),
            display_name: if label.is_empty() {
                id.to_owned()
            } else {
                label.to_owned()
            },
            provider: provider.to_owned(),
            description: String::new(),
            context_window: None,
            max_output: None,
            supports_thinking: true,
            supported_efforts: vec![
                ThinkingEffort::Low,
                ThinkingEffort::Medium,
                ThinkingEffort::High,
                ThinkingEffort::XHigh,
                ThinkingEffort::Max,
            ],
            default_effort,
            supports_images: true,
        });
    }
    if models.is_empty() {
        return Err("No models returned by `agy models`.".into());
    }
    Ok(ModelCatalog {
        models,
        default_model: None,
        default_effort: None,
        source: String::new(),
    })
}

fn fetch_pi_models(settings: &AiSettings) -> Result<ModelCatalog, String> {
    let bin = resolve_agent_binary(LocalAgentKind::Pi, &settings.agent_custom_path)
        .ok_or_else(|| "Could not find Pi CLI executable.".to_owned())?;
    let mut cmd = build_cli_command(&bin);
    cmd.arg("--list-models");
    let out = cmd
        .output()
        .map_err(|e| format!("Failed to run pi --list-models: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let mut catalog = parse_pi_models_output(&stdout)?;
    if let Some(home) = home_dir()
        && let Ok(raw) = fs::read_to_string(home.join(".pi").join("agent").join("settings.json"))
        && let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw)
    {
        let def_prov = val.get("defaultProvider").and_then(|v| v.as_str());
        let def_model = val.get("defaultModel").and_then(|v| v.as_str());
        catalog.default_model = match (def_prov, def_model) {
            (Some(p), Some(m)) if !p.is_empty() && !m.is_empty() => Some(format!("{p}/{m}")),
            (_, Some(m)) if !m.is_empty() => Some(m.to_owned()),
            _ => None,
        };
        catalog.default_effort = val
            .get("defaultThinkingLevel")
            .and_then(|v| v.as_str())
            .and_then(ThinkingEffort::parse_level);
    }
    catalog.source = "pi --list-models".into();
    Ok(catalog)
}

pub fn parse_pi_models_output(output: &str) -> Result<ModelCatalog, String> {
    let mut models = Vec::new();
    let mut seen_header = false;
    for raw in output.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with("Warning:") {
            continue;
        }
        let cols: Vec<&str> = line.split_whitespace().collect();
        if !seen_header {
            if cols.len() >= 5
                && cols[0].eq_ignore_ascii_case("provider")
                && cols[1].eq_ignore_ascii_case("model")
            {
                seen_header = true;
            }
            continue;
        }
        if cols.len() < 6 {
            continue;
        }
        let provider = cols[0];
        let images = cols[cols.len() - 1];
        let thinking = cols[cols.len() - 2];
        let max_out = cols[cols.len() - 3];
        let context = cols[cols.len() - 4];
        let model_name = cols[1..cols.len() - 4].join(" ");
        if model_name.is_empty() {
            continue;
        }
        let full_id = format!("{provider}/{model_name}");
        let supports_thinking = thinking.eq_ignore_ascii_case("yes");
        let supports_images = images.eq_ignore_ascii_case("yes");
        let supported_efforts = if supports_thinking {
            vec![
                ThinkingEffort::Off,
                ThinkingEffort::Minimal,
                ThinkingEffort::Low,
                ThinkingEffort::Medium,
                ThinkingEffort::High,
                ThinkingEffort::XHigh,
                ThinkingEffort::Max,
            ]
        } else {
            vec![ThinkingEffort::Off]
        };
        models.push(ModelInfo {
            id: full_id,
            display_name: model_name,
            provider: provider.to_owned(),
            description: String::new(),
            context_window: Some(context.to_owned()),
            max_output: Some(max_out.to_owned()),
            supports_thinking,
            supported_efforts,
            default_effort: None,
            supports_images,
        });
    }
    if models.is_empty() {
        return Err("No models returned by `pi --list-models`.".into());
    }
    Ok(ModelCatalog {
        models,
        default_model: None,
        default_effort: None,
        source: String::new(),
    })
}

#[derive(Clone, Debug)]
pub enum AiEvent {
    Delta(String),
    Done {
        full_text: String,
        updated_file_content: Option<String>,
    },
    Error(String),
}

pub fn config_dir() -> PathBuf {
    profiles::path()
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn draft_path(tab_id: u64) -> PathBuf {
    config_dir()
        .join("drafts")
        .join(format!("tab-{tab_id}.sql"))
}

pub fn active_context_path() -> PathBuf {
    config_dir().join("active_context.json")
}

/// Ensures the active tab has a concrete backing file on disk (its real `.sql` path, or
/// a live draft mirror at `drafts/tab-<id>.sql`) and writes `active_context.json` so both
/// Direct API and Local CLI Agents know the exact physical file for the active tab.
pub fn sync_tab_backing_file(
    snapshot: &TabContextSnapshot,
    sync_real_file: bool,
) -> Result<(), String> {
    if snapshot.is_draft || sync_real_file {
        if let Some(parent) = snapshot.backing_file.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        fs::write(&snapshot.backing_file, &snapshot.full_sql).map_err(|e| e.to_string())?;
    }
    let manifest = ActiveContextManifest {
        tab_id: snapshot.tab_id,
        tab_title: snapshot.tab_title.clone(),
        backing_file: snapshot.backing_file.to_string_lossy().into_owned(),
        is_draft: snapshot.is_draft,
        connection_name: snapshot.connection_name.clone(),
        mysql_version: snapshot.mysql_version.clone(),
        active_schema: snapshot.active_schema.clone(),
        cursor_line: snapshot.cursor_line,
        cursor_col: snapshot.cursor_col,
        updated_at_epoch_secs: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
    };
    let bytes = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    profiles::write_atomic(&active_context_path(), &bytes).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn detect_external_file_update(backing_file: &Path, before_sql: &str) -> Option<String> {
    let raw = fs::read_to_string(backing_file).ok()?;
    let normalized = raw.replace("\r\n", "\n");
    let before_norm = before_sql.replace("\r\n", "\n");
    (normalized != before_norm).then_some(normalized)
}

pub fn load_api_key(settings: &AiSettings) -> String {
    settings
        .api_key_credential_id
        .as_deref()
        .and_then(|id| profiles::password(id).ok())
        .unwrap_or_default()
}

pub fn save_api_key(settings: &mut AiSettings, key: &str) -> Result<(), String> {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        if let Some(id) = settings.api_key_credential_id.take() {
            let _ = profiles::forget_password(&id);
        }
        return Ok(());
    }
    let id = profiles::store_password(AI_KEY_CREDENTIAL_ID, trimmed)?;
    settings.api_key_credential_id = Some(id);
    Ok(())
}

#[cfg(windows)]
fn is_existing_file(path: &Path) -> bool {
    if path.is_file() {
        return true;
    }
    // Fallback to Win32 GetFileAttributesW so endpoint-security Detours hooks on CreateFileW
    // (for example on chained NTFS junctions) cannot cause false negatives.
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileAttributesW(lp_file_name: *const u16) -> u32;
    }
    const INVALID_FILE_ATTRIBUTES: u32 = u32::MAX;
    const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let attr = unsafe { GetFileAttributesW(wide.as_ptr()) };
    attr != INVALID_FILE_ATTRIBUTES && (attr & FILE_ATTRIBUTE_DIRECTORY) == 0
}

#[cfg(not(windows))]
fn is_existing_file(path: &Path) -> bool {
    path.is_file()
}

fn find_executable_in_path(names: &[&str]) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        for name in names {
            let candidate = dir.join(name);
            if is_existing_file(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

#[cfg(windows)]
fn parse_release_version(name: &str) -> (u32, u32, u32) {
    let ver = name.split('-').next().unwrap_or(name);
    let mut parts = ver.split('.').map(|s| s.parse::<u32>().unwrap_or(0));
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

#[cfg(windows)]
fn find_latest_codex_standalone_release(home: &Path) -> Option<PathBuf> {
    let standalone = home.join(".codex").join("packages").join("standalone");
    let releases = standalone.join("releases");
    // 1. Prefer the exact active version recorded in auto-update-version (avoids NTFS junctions).
    if let Ok(active) = fs::read_to_string(standalone.join("auto-update-version")) {
        let trimmed = active.trim();
        if !trimmed.is_empty() {
            let direct = releases.join(trimmed).join("bin").join("codex.exe");
            if is_existing_file(&direct) {
                return Some(direct);
            }
        }
    }
    // 2. Otherwise pick the highest semver release directory directly (zero junctions).
    let mut found: Vec<((u32, u32, u32), String, PathBuf)> = fs::read_dir(&releases)
        .ok()?
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let exe = entry.path().join("bin").join("codex.exe");
            is_existing_file(&exe).then(|| (parse_release_version(&name), name, exe))
        })
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    found.into_iter().next().map(|(_, _, p)| p)
}

#[cfg(all(windows, not(test)))]
fn find_via_where_exe(binary_name: &str) -> Option<PathBuf> {
    use std::os::windows::process::CommandExt;
    let out = Command::new("where.exe")
        .arg(binary_name)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let mut fallback: Option<PathBuf> = None;
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let path = PathBuf::from(trimmed);
        if !is_existing_file(&path) {
            continue;
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if matches!(ext.as_str(), "exe" | "cmd" | "bat" | "ps1") {
            return Some(path);
        }
        fallback.get_or_insert(path);
    }
    fallback
}

pub fn resolve_agent_binary(kind: LocalAgentKind, custom_path: &str) -> Option<PathBuf> {
    let custom = custom_path.trim();
    if !custom.is_empty() {
        let p = PathBuf::from(custom);
        if is_existing_file(&p) {
            return Some(p);
        }
    }
    #[cfg(windows)]
    {
        let mut candidates: Vec<PathBuf> = Vec::new();
        let home = std::env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .or_else(std::env::home_dir);
        if let Some(home) = &home
            && kind == LocalAgentKind::Codex
            && let Some(direct) = find_latest_codex_standalone_release(home)
        {
            // Prefer the concrete standalone release path directly (avoids chained NTFS junctions).
            candidates.push(direct);
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let local = PathBuf::from(local);
            match kind {
                LocalAgentKind::Agy => {
                    candidates.push(local.join("agy").join("bin").join("agy.exe"));
                }
                LocalAgentKind::Codex => {
                    candidates.push(
                        local
                            .join("Programs")
                            .join("OpenAI")
                            .join("Codex")
                            .join("bin")
                            .join("codex.exe"),
                    );
                }
                LocalAgentKind::Pi => {}
            }
        }
        if let Some(home) = &home {
            match kind {
                LocalAgentKind::Codex => {
                    candidates.push(
                        home.join(".codex")
                            .join("packages")
                            .join("standalone")
                            .join("current")
                            .join("bin")
                            .join("codex.exe"),
                    );
                    candidates.push(home.join(".cargo").join("bin").join("codex.exe"));
                    candidates.push(home.join("scoop").join("shims").join("codex.exe"));
                }
                LocalAgentKind::Agy => {
                    candidates.push(home.join("scoop").join("shims").join("agy.exe"));
                }
                LocalAgentKind::Pi => {
                    candidates.push(home.join("scoop").join("shims").join("pi.cmd"));
                }
            }
        }
        if let Some(appdata) = std::env::var_os("APPDATA") {
            let npm = PathBuf::from(appdata).join("npm");
            match kind {
                LocalAgentKind::Pi => {
                    candidates.push(npm.join("pi.cmd"));
                    candidates.push(npm.join("pi.ps1"));
                }
                LocalAgentKind::Codex => {
                    candidates.push(npm.join("codex.cmd"));
                    candidates.push(npm.join("codex.ps1"));
                }
                LocalAgentKind::Agy => {
                    candidates.push(npm.join("agy.cmd"));
                }
            }
        }
        for c in candidates {
            if is_existing_file(&c) {
                return Some(c);
            }
        }
        let path_names: &[&str] = match kind {
            LocalAgentKind::Agy => &["agy.exe", "agy.cmd", "agy"],
            LocalAgentKind::Codex => &["codex.exe", "codex.cmd", "codex.ps1", "codex"],
            LocalAgentKind::Pi => &["pi.cmd", "pi.exe", "pi.ps1", "pi"],
        };
        if let Some(found) = find_executable_in_path(path_names) {
            return Some(found);
        }
        #[cfg(not(test))]
        if let Some(found) = find_via_where_exe(kind.binary_name()) {
            return Some(found);
        }
        None
    }
    #[cfg(not(windows))]
    {
        find_executable_in_path(&[kind.binary_name()])
    }
}

fn scan_detected_agents() -> Vec<DetectedAgent> {
    LocalAgentKind::ALL
        .iter()
        .map(|&kind| DetectedAgent {
            kind,
            path: resolve_agent_binary(kind, ""),
        })
        .collect()
}

fn detected_cache() -> &'static RwLock<Option<Vec<DetectedAgent>>> {
    static DETECTED: OnceLock<RwLock<Option<Vec<DetectedAgent>>>> = OnceLock::new();
    DETECTED.get_or_init(|| RwLock::new(None))
}

pub fn detected_agents() -> Vec<DetectedAgent> {
    if let Ok(guard) = detected_cache().read()
        && let Some(list) = guard.as_ref()
    {
        return list.clone();
    }
    let fresh = scan_detected_agents();
    if let Ok(mut guard) = detected_cache().write() {
        *guard = Some(fresh.clone());
    }
    fresh
}

pub fn refresh_detected_agents() -> Vec<DetectedAgent> {
    let fresh = scan_detected_agents();
    if let Ok(mut guard) = detected_cache().write() {
        *guard = Some(fresh.clone());
    }
    fresh
}

pub fn extract_sql_blocks(markdown: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut lines = markdown.lines();
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("```") {
            let lang = rest.trim().to_ascii_lowercase();
            let mut body = String::new();
            for inner in lines.by_ref() {
                if inner.trim().starts_with("```") {
                    break;
                }
                if !body.is_empty() {
                    body.push('\n');
                }
                body.push_str(inner);
            }
            let cleaned = body.trim();
            if cleaned.is_empty() {
                continue;
            }
            let is_sql_lang = lang.is_empty() || lang == "sql" || lang == "mysql";
            if is_sql_lang {
                blocks.push(cleaned.to_owned());
            }
        }
    }
    blocks
}

fn build_system_instruction(settings: &AiSettings, sql_only: bool) -> String {
    let mut s = String::from(
        "You are an expert MySQL database engineer embedded inside Dockline SQL.\n\
         Rules:\n\
         - Use exact table and column names from the provided schema metadata; never invent columns.\n\
         - Prefer valid MySQL 8.0 syntax and backtick-quote reserved or non-ASCII identifiers.\n\
         - Put every executable SQL query inside a fenced ```sql ... ``` code block.\n",
    );
    if sql_only {
        s.push_str(
            "- The user invoked inline SQL generation directly inside the SQL editor. Return ONLY a single clean ```sql ... ``` block with minimal comments and no extra prose.\n",
        );
    } else {
        s.push_str("- Keep explanations concise and match the user's language (Simplified Chinese if asked in Chinese).\n");
    }
    if !settings.system_prompt.trim().is_empty() {
        s.push_str("\nAdditional user instructions:\n");
        s.push_str(settings.system_prompt.trim());
        s.push('\n');
    }
    s
}

fn truncate_sql_around_line(sql: &str, cursor_line: usize, max_chars: usize) -> String {
    if sql.len() <= max_chars {
        return sql.to_owned();
    }
    let lines: Vec<&str> = sql.lines().collect();
    let center = cursor_line
        .saturating_sub(1)
        .min(lines.len().saturating_sub(1));
    let mut start = center;
    let mut end = center + 1;
    let mut total = lines.get(center).map_or(0, |l| l.len() + 1);
    while total < max_chars && (start > 0 || end < lines.len()) {
        if start > 0 {
            start -= 1;
            total += lines[start].len() + 1;
        }
        if end < lines.len() && total < max_chars {
            total += lines[end].len() + 1;
            end += 1;
        }
    }
    let mut out = String::new();
    if start > 0 {
        out.push_str(&format!("-- ... ({start} earlier lines omitted) ...\n"));
    }
    out.push_str(&lines[start..end].join("\n"));
    if end < lines.len() {
        out.push_str(&format!(
            "\n-- ... ({} later lines omitted) ...",
            lines.len() - end
        ));
    }
    out
}

fn build_context_block(
    snapshot: &TabContextSnapshot,
    settings: &AiSettings,
    for_local_agent: bool,
) -> String {
    let mut ctx = String::new();
    ctx.push_str("[Dockline SQL Active Tab Context]\n");
    ctx.push_str(&format!(
        "- Active tab: {} (tab_id={})\n",
        snapshot.tab_title, snapshot.tab_id
    ));
    ctx.push_str(&format!(
        "- Backing SQL file: {} ({})\n",
        snapshot.backing_file.display(),
        if snapshot.is_draft {
            "unsaved draft mirror"
        } else {
            "saved SQL file"
        }
    ));
    if let Some(conn) = &snapshot.connection_name {
        let ver = snapshot.mysql_version.as_deref().unwrap_or("unknown");
        ctx.push_str(&format!("- Connection: {conn} (MySQL {ver})\n"));
    }
    if let Some(schema) = &snapshot.active_schema {
        ctx.push_str(&format!("- Active database: `{schema}`\n"));
    }
    ctx.push_str(&format!(
        "- Cursor position: line {}, col {}\n",
        snapshot.cursor_line, snapshot.cursor_col
    ));
    if for_local_agent {
        if settings.agent_allow_file_edit {
            ctx.push_str(
                "- File access note: If the user asks to edit the current SQL file directly, you may edit the Backing SQL file path above; otherwise return SQL inside a ```sql code block.\n",
            );
        } else {
            ctx.push_str(
                "- File access note: Do NOT edit files on disk; reply with SQL inside a ```sql code block.\n",
            );
        }
    }
    if !snapshot.schema_summary.trim().is_empty() {
        ctx.push_str("\n[Database Schema Metadata]\n");
        ctx.push_str(snapshot.schema_summary.trim());
        ctx.push('\n');
    }
    if !snapshot.selection.trim().is_empty() {
        ctx.push_str("\n[Selected SQL in Active Tab]\n```sql\n");
        ctx.push_str(snapshot.selection.trim());
        ctx.push_str("\n```\n");
    }
    if settings.include_editor_sql && !snapshot.full_sql.trim().is_empty() {
        ctx.push_str("\n[Current Tab SQL Content]\n```sql\n");
        ctx.push_str(&truncate_sql_around_line(
            &snapshot.full_sql,
            snapshot.cursor_line,
            8_000,
        ));
        ctx.push_str("\n```\n");
    }
    if let Some(err) = &snapshot.last_error {
        ctx.push_str("\n[Latest MySQL Error]\n");
        ctx.push_str(err);
        ctx.push('\n');
    }
    ctx
}

#[allow(clippy::too_many_arguments)]
pub fn start_request(
    ctx: Context,
    settings: AiSettings,
    api_key: String,
    snapshot: TabContextSnapshot,
    history: Vec<ChatMessage>,
    user_prompt: String,
    sql_only: bool,
) -> (Receiver<AiEvent>, Arc<AtomicBool>) {
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_worker = Arc::clone(&cancel);

    thread::spawn(move || {
        let send = |ev: AiEvent| {
            let _ = tx.send(ev);
            ctx.request_repaint();
        };

        let sync_real = settings.engine == AiEngine::LocalAgent && settings.agent_allow_file_edit;
        if let Err(err) = sync_tab_backing_file(&snapshot, sync_real) {
            // Non-fatal for Direct API, warn only for Local Agent if file sync failed.
            if settings.engine == AiEngine::LocalAgent {
                send(AiEvent::Error(format!(
                    "Could not sync active tab backing file: {err}"
                )));
                return;
            }
        }

        let before_sql = snapshot.full_sql.clone();
        let result = match settings.engine {
            AiEngine::DirectApi => run_direct_api(
                &settings,
                &api_key,
                &snapshot,
                &history,
                &user_prompt,
                sql_only,
                &tx,
                &ctx,
                &cancel_worker,
            ),
            AiEngine::LocalAgent => run_local_agent(
                &settings,
                &snapshot,
                &history,
                &user_prompt,
                sql_only,
                &tx,
                &ctx,
                &cancel_worker,
            ),
        };

        match result {
            Ok(full_text) => {
                let updated_file_content =
                    if settings.engine == AiEngine::LocalAgent && settings.agent_allow_file_edit {
                        detect_external_file_update(&snapshot.backing_file, &before_sql)
                    } else {
                        None
                    };
                send(AiEvent::Done {
                    full_text,
                    updated_file_content,
                });
            }
            Err(err) => {
                if cancel_worker.load(Ordering::Relaxed) {
                    send(AiEvent::Error("Generation cancelled.".into()));
                } else {
                    send(AiEvent::Error(err));
                }
            }
        }
    });

    (rx, cancel)
}

pub fn test_connection_async(
    ctx: Context,
    settings: AiSettings,
    api_key: String,
) -> Receiver<Result<String, String>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let res = match settings.engine {
            AiEngine::DirectApi => test_direct_api(&settings, &api_key),
            AiEngine::LocalAgent => test_local_agent(&settings),
        };
        let _ = tx.send(res);
        ctx.request_repaint();
    });
    rx
}

fn test_local_agent(settings: &AiSettings) -> Result<String, String> {
    let bin = resolve_agent_binary(settings.agent_kind, &settings.agent_custom_path).ok_or_else(
        || {
            format!(
                "Could not find {} in PATH or standard installation folders.",
                settings.agent_kind.binary_name()
            )
        },
    )?;
    let mut cmd = build_cli_command(&bin);
    cmd.arg("--version");
    let out = cmd
        .output()
        .map_err(|e| format!("Failed to run {}: {e}", bin.display()))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("Agent exited with error: {}", stderr.trim()));
    }
    let ver = String::from_utf8_lossy(&out.stdout)
        .lines()
        .next()
        .unwrap_or("ok")
        .trim()
        .to_owned();
    Ok(format!("{} · {ver}", bin.display()))
}

fn test_direct_api(settings: &AiSettings, api_key: &str) -> Result<String, String> {
    let base = settings.base_url.trim().trim_end_matches('/');
    if base.is_empty() {
        return Err("Base URL cannot be empty.".into());
    }
    if settings.model.trim().is_empty() {
        return Err("Model name cannot be empty.".into());
    }
    let cancel = AtomicBool::new(false);
    let (url, headers, body) = match settings.protocol {
        ApiProtocol::OpenAiCompatible => {
            let url = if base.ends_with("/chat/completions") {
                base.to_owned()
            } else {
                format!("{base}/chat/completions")
            };
            let mut headers = vec![("Content-Type", "application/json".to_owned())];
            if !api_key.trim().is_empty() {
                headers.push(("Authorization", format!("Bearer {}", api_key.trim())));
            }
            let payload = serde_json::json!({
                "model": settings.model.trim(),
                "messages": [{"role": "user", "content": "Reply with OK"}],
                "max_tokens": 8,
                "stream": false
            });
            (url, headers, payload.to_string())
        }
        ApiProtocol::Anthropic => {
            let url = if base.ends_with("/messages") {
                base.to_owned()
            } else {
                format!("{base}/messages")
            };
            let headers = vec![
                ("Content-Type", "application/json".to_owned()),
                ("x-api-key", api_key.trim().to_owned()),
                ("anthropic-version", "2023-06-01".to_owned()),
            ];
            let payload = serde_json::json!({
                "model": settings.model.trim(),
                "max_tokens": 8,
                "messages": [{"role": "user", "content": "Reply with OK"}],
                "stream": false
            });
            (url, headers, payload.to_string())
        }
    };
    let mut response_buf = Vec::new();
    http_post_stream(&url, &headers, body.as_bytes(), &cancel, |chunk| {
        response_buf.extend_from_slice(chunk);
        Ok(())
    })?;
    let text = String::from_utf8_lossy(&response_buf);
    if serde_json::from_str::<serde_json::Value>(&text).is_ok() {
        Ok(format!("Connected · {}", settings.model.trim()))
    } else {
        Ok("Connected".into())
    }
}

#[allow(clippy::too_many_arguments)]
fn run_direct_api(
    settings: &AiSettings,
    api_key: &str,
    snapshot: &TabContextSnapshot,
    history: &[ChatMessage],
    user_prompt: &str,
    sql_only: bool,
    tx: &Sender<AiEvent>,
    ctx: &Context,
    cancel: &AtomicBool,
) -> Result<String, String> {
    let base = settings.base_url.trim().trim_end_matches('/');
    if base.is_empty() {
        return Err("Configure AI Base URL in Settings first.".into());
    }
    if settings.model.trim().is_empty() {
        return Err("Configure AI model name in Settings first.".into());
    }

    let system_msg = build_system_instruction(settings, sql_only);
    let context_block = build_context_block(snapshot, settings, false);
    let user_full = format!("{context_block}\n[User Request]\n{user_prompt}");

    let (url, headers, body) = match settings.protocol {
        ApiProtocol::OpenAiCompatible => {
            let url = if base.ends_with("/chat/completions") {
                base.to_owned()
            } else {
                format!("{base}/chat/completions")
            };
            let mut headers = vec![("Content-Type", "application/json".to_owned())];
            if !api_key.trim().is_empty() {
                headers.push(("Authorization", format!("Bearer {}", api_key.trim())));
            }
            let mut msgs = vec![serde_json::json!({ "role": "system", "content": system_msg })];
            for m in history.iter().rev().take(8).rev() {
                let role = match m.role {
                    ChatRole::User => "user",
                    ChatRole::Assistant => "assistant",
                };
                msgs.push(serde_json::json!({ "role": role, "content": m.text }));
            }
            msgs.push(serde_json::json!({ "role": "user", "content": user_full }));
            let mut payload = serde_json::json!({
                "model": settings.model.trim(),
                "messages": msgs,
                "temperature": settings.temperature,
                "stream": true
            });
            if let Some(effort) = settings.thinking_effort.openai_reasoning_effort()
                && let Some(obj) = payload.as_object_mut()
            {
                obj.insert("reasoning_effort".into(), serde_json::json!(effort));
            }
            (url, headers, payload.to_string())
        }
        ApiProtocol::Anthropic => {
            let url = if base.ends_with("/messages") {
                base.to_owned()
            } else {
                format!("{base}/messages")
            };
            let headers = vec![
                ("Content-Type", "application/json".to_owned()),
                ("x-api-key", api_key.trim().to_owned()),
                ("anthropic-version", "2023-06-01".to_owned()),
            ];
            let mut msgs = Vec::new();
            for m in history.iter().rev().take(8).rev() {
                let role = match m.role {
                    ChatRole::User => "user",
                    ChatRole::Assistant => "assistant",
                };
                msgs.push(serde_json::json!({ "role": role, "content": m.text }));
            }
            msgs.push(serde_json::json!({ "role": "user", "content": user_full }));
            let payload = if let Some(budget) = settings.thinking_effort.anthropic_budget_tokens() {
                serde_json::json!({
                    "model": settings.model.trim(),
                    "system": system_msg,
                    "max_tokens": budget + 4096,
                    "thinking": { "type": "enabled", "budget_tokens": budget },
                    "messages": msgs,
                    "stream": true
                })
            } else {
                serde_json::json!({
                    "model": settings.model.trim(),
                    "system": system_msg,
                    "max_tokens": 4096,
                    "temperature": settings.temperature,
                    "messages": msgs,
                    "stream": true
                })
            };
            (url, headers, payload.to_string())
        }
    };

    let mut full_text = String::new();
    let mut sse_buf = String::new();
    let mut raw_fallback = Vec::new();
    let protocol = settings.protocol;

    http_post_stream(&url, &headers, body.as_bytes(), cancel, |chunk| {
        raw_fallback.extend_from_slice(chunk);
        sse_buf.push_str(&String::from_utf8_lossy(chunk));
        while let Some(pos) = sse_buf.find('\n') {
            let line = sse_buf[..pos].trim().to_owned();
            sse_buf.drain(..=pos);
            if let Some(delta) = parse_sse_line(&line, protocol)
                && !delta.is_empty()
            {
                full_text.push_str(&delta);
                let _ = tx.send(AiEvent::Delta(delta));
                ctx.request_repaint();
            }
        }
        Ok(())
    })?;

    // If the server returned a non-streaming JSON response despite stream: true, parse it gracefully.
    if full_text.is_empty()
        && !raw_fallback.is_empty()
        && let Some(extracted) =
            parse_non_stream_json(&String::from_utf8_lossy(&raw_fallback), protocol)
    {
        let _ = tx.send(AiEvent::Delta(extracted.clone()));
        ctx.request_repaint();
        full_text = extracted;
    }

    Ok(full_text)
}

pub fn parse_sse_line(line: &str, protocol: ApiProtocol) -> Option<String> {
    let data = line.strip_prefix("data:")?.trim();
    if data.is_empty() || data == "[DONE]" {
        return None;
    }
    let val: serde_json::Value = serde_json::from_str(data).ok()?;
    match protocol {
        ApiProtocol::OpenAiCompatible => val
            .get("choices")?
            .get(0)?
            .get("delta")?
            .get("content")?
            .as_str()
            .map(str::to_owned),
        ApiProtocol::Anthropic => {
            if val.get("type").and_then(|t| t.as_str()) == Some("content_block_delta") {
                val.get("delta")?.get("text")?.as_str().map(str::to_owned)
            } else {
                None
            }
        }
    }
}

fn parse_non_stream_json(raw: &str, protocol: ApiProtocol) -> Option<String> {
    let val: serde_json::Value = serde_json::from_str(raw).ok()?;
    match protocol {
        ApiProtocol::OpenAiCompatible => val
            .get("choices")?
            .get(0)?
            .get("message")?
            .get("content")?
            .as_str()
            .map(str::to_owned),
        ApiProtocol::Anthropic => val
            .get("content")?
            .get(0)?
            .get("text")?
            .as_str()
            .map(str::to_owned),
    }
}

pub fn parse_agy_stream_json_line(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if !trimmed.starts_with('{') {
        return None;
    }
    let val: serde_json::Value = serde_json::from_str(trimmed).ok()?;
    if let Some(delta) = val
        .get("delta")
        .and_then(|d| d.get("text").or_else(|| d.get("content")))
        .and_then(|s| s.as_str())
    {
        return Some(delta.to_owned());
    }
    if let Some(msg) = val.get("message").and_then(|m| m.get("content")) {
        if let Some(s) = msg.as_str() {
            return Some(s.to_owned());
        }
        if let Some(arr) = msg.as_array() {
            let joined: String = arr
                .iter()
                .filter_map(|item| item.get("text").and_then(|t| t.as_str()))
                .collect();
            if !joined.is_empty() {
                return Some(joined);
            }
        }
    }
    if val.get("type").and_then(|t| t.as_str()) == Some("result")
        && let Some(res) = val.get("result").and_then(|r| r.as_str())
    {
        return Some(res.to_owned());
    }
    None
}

fn build_cli_command(bin: &Path) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let ext = bin
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let mut cmd = if ext == "ps1" {
            let mut c = Command::new("pwsh");
            c.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]);
            c.arg(bin);
            c
        } else if ext == "cmd" || ext == "bat" {
            let mut c = Command::new("cmd");
            c.args(["/C"]);
            c.arg(bin);
            c
        } else {
            Command::new(bin)
        };
        cmd.creation_flags(CREATE_NO_WINDOW);
        cmd
    }
    #[cfg(not(windows))]
    {
        Command::new(bin)
    }
}

#[allow(clippy::too_many_arguments)]
fn run_local_agent(
    settings: &AiSettings,
    snapshot: &TabContextSnapshot,
    history: &[ChatMessage],
    user_prompt: &str,
    sql_only: bool,
    tx: &Sender<AiEvent>,
    ctx: &Context,
    cancel: &AtomicBool,
) -> Result<String, String> {
    let bin = resolve_agent_binary(settings.agent_kind, &settings.agent_custom_path)
        .ok_or_else(|| {
            format!(
                "Local agent '{}' was not found. Install it or configure its path in Settings -> AI.",
                settings.agent_kind.binary_name()
            )
        })?;

    let mut prompt = String::new();
    prompt.push_str(&build_system_instruction(settings, sql_only));
    prompt.push('\n');
    prompt.push_str(&build_context_block(snapshot, settings, true));
    if !history.is_empty() {
        prompt.push_str("\n[Recent Conversation]\n");
        for m in history.iter().rev().take(6).rev() {
            let who = match m.role {
                ChatRole::User => "User",
                ChatRole::Assistant => "Assistant",
            };
            let snippet: String = m.text.chars().take(600).collect();
            prompt.push_str(&format!("{who}: {snippet}\n"));
        }
    }
    prompt.push_str(&format!("\n[User Request]\n{user_prompt}\n"));

    let mut cmd = build_cli_command(&bin);
    if let Some(dir) = snapshot.backing_file.parent()
        && dir.is_dir()
    {
        cmd.current_dir(dir);
    }

    let use_stdin = match settings.agent_kind {
        LocalAgentKind::Codex => {
            cmd.args([
                "exec",
                "--skip-git-repo-check",
                "--ephemeral",
                "--color",
                "never",
            ]);
            if settings.agent_allow_file_edit {
                cmd.args(["-s", "workspace-write"]);
            } else {
                cmd.args(["-s", "read-only"]);
            }
            if !settings.agent_model.trim().is_empty() {
                cmd.args(["-m", settings.agent_model.trim()]);
            }
            if let Some(effort) = settings.thinking_effort.codex_effort() {
                cmd.args(["-c", &format!("model_reasoning_effort=\"{effort}\"")]);
            }
            for extra in settings.agent_extra_args.split_whitespace() {
                cmd.arg(extra);
            }
            cmd.arg("-");
            true
        }
        LocalAgentKind::Agy => {
            cmd.arg("-p");
            cmd.args(["--output-format", "text"]);
            if let Some(dir) = snapshot.backing_file.parent() {
                cmd.arg("--add-dir").arg(dir);
            }
            if settings.agent_allow_file_edit {
                cmd.args(["--mode", "accept-edits"]);
            } else {
                cmd.args(["--mode", "plan"]);
            }
            if !settings.agent_model.trim().is_empty() {
                cmd.args(["--model", settings.agent_model.trim()]);
            }
            if let Some(effort) = settings.thinking_effort.agy_effort() {
                cmd.args(["--effort", effort]);
            }
            for extra in settings.agent_extra_args.split_whitespace() {
                cmd.arg(extra);
            }
            cmd.arg(&prompt);
            false
        }
        LocalAgentKind::Pi => {
            cmd.args(["-p", "--mode", "text", "--no-session"]);
            if !settings.agent_allow_file_edit {
                cmd.arg("--no-tools");
            }
            if !settings.agent_model.trim().is_empty() {
                cmd.args(["--model", settings.agent_model.trim()]);
            }
            if let Some(level) = settings.thinking_effort.cli_value() {
                cmd.args(["--thinking", level]);
            }
            for extra in settings.agent_extra_args.split_whitespace() {
                cmd.arg(extra);
            }
            cmd.arg("--");
            if snapshot.backing_file.is_file() {
                cmd.arg(format!("@{}", snapshot.backing_file.display()));
            }
            cmd.arg(&prompt);
            false
        }
    };

    cmd.stdin(if use_stdin {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Could not start {}: {e}", bin.display()))?;

    if use_stdin && let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(prompt.as_bytes());
    }

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "Could not capture agent stdout.".to_owned())?;
    let stderr = child.stderr.take();
    let stderr_handle = thread::spawn(move || {
        let mut buf = String::new();
        if let Some(s) = stderr {
            let mut r = BufReader::new(s);
            let _ = std::io::Read::read_to_string(&mut r, &mut buf);
        }
        buf
    });

    let mut full_text = String::new();
    let reader = BufReader::new(stdout);
    for line in reader.lines() {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Generation cancelled.".into());
        }
        let Ok(line) = line else {
            break;
        };
        let chunk = if settings.agent_kind == LocalAgentKind::Agy && line.trim().starts_with('{') {
            parse_agy_stream_json_line(&line).unwrap_or_default()
        } else {
            format!("{line}\n")
        };
        if !chunk.is_empty() {
            full_text.push_str(&chunk);
            let _ = tx.send(AiEvent::Delta(chunk));
            ctx.request_repaint();
        }
    }

    let status = child
        .wait()
        .map_err(|e| format!("Agent process error: {e}"))?;
    let err_out = stderr_handle.join().unwrap_or_default();
    if !status.success() && full_text.trim().is_empty() {
        let msg = err_out.trim();
        return Err(if msg.is_empty() {
            format!("Agent exited with status {status}.")
        } else {
            msg.to_owned()
        });
    }
    Ok(full_text.trim_end().to_owned())
}

// ---------------------------------------------------------------------------
// Streaming HTTP POST (WinHTTP on Windows, curl fallback on non-Windows)
// ---------------------------------------------------------------------------

#[cfg(windows)]
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn parse_http_url(url: &str) -> Result<(bool, String, u16, String), String> {
    let (secure, rest) = if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(format!("URL must start with http:// or https://: {url}"));
    };
    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    let (host, port) = if let Some((h, p)) = authority.rsplit_once(':')
        && let Ok(port) = p.parse::<u16>()
    {
        (h.to_owned(), port)
    } else {
        (authority.to_owned(), if secure { 443 } else { 80 })
    };
    if host.is_empty() {
        return Err(format!("Missing host in URL: {url}"));
    }
    Ok((secure, host, port, path.to_owned()))
}

fn http_get_bytes(url: &str, headers: &[(&str, String)]) -> Result<Vec<u8>, String> {
    let cancel = AtomicBool::new(false);
    let mut out = Vec::new();
    http_request_stream("GET", url, headers, None, &cancel, |chunk| {
        out.extend_from_slice(chunk);
        Ok(())
    })?;
    Ok(out)
}

fn http_post_stream(
    url: &str,
    headers: &[(&str, String)],
    body: &[u8],
    cancel: &AtomicBool,
    on_chunk: impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    http_request_stream("POST", url, headers, Some(body), cancel, on_chunk)
}

#[cfg(windows)]
fn http_request_stream(
    method: &str,
    url: &str,
    headers: &[(&str, String)],
    body: Option<&[u8]>,
    cancel: &AtomicBool,
    mut on_chunk: impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    use std::ptr;
    use windows_sys::Win32::Networking::WinHttp::*;

    struct Handle(*mut core::ffi::c_void);
    impl Drop for Handle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    let (secure, host, port, path) = parse_http_url(url)?;
    let agent = wide(&format!("Dockline-SQL/{}", crate::updater::CURRENT_VERSION));
    let session_raw = unsafe {
        let h = WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            ptr::null(),
            ptr::null(),
            0,
        );
        if h.is_null() {
            WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                ptr::null(),
                ptr::null(),
                0,
            )
        } else {
            h
        }
    };
    if session_raw.is_null() {
        return Err("Failed to initialize Windows HTTP client.".into());
    }
    let session = Handle(session_raw);
    unsafe {
        WinHttpSetTimeouts(session.0, 15_000, 15_000, 30_000, 180_000);
    }

    let host_w = wide(&host);
    let conn_raw = unsafe { WinHttpConnect(session.0, host_w.as_ptr(), port, 0) };
    if conn_raw.is_null() {
        return Err(format!("Could not connect to {host}:{port}."));
    }
    let conn = Handle(conn_raw);

    let verb_w = wide(method);
    let path_w = wide(&path);
    let flags = if secure { WINHTTP_FLAG_SECURE } else { 0 };
    let req_raw = unsafe {
        WinHttpOpenRequest(
            conn.0,
            verb_w.as_ptr(),
            path_w.as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            flags,
        )
    };
    if req_raw.is_null() {
        return Err("Could not create HTTP request.".into());
    }
    let req = Handle(req_raw);

    let mut hdr_block = String::new();
    for (k, v) in headers {
        hdr_block.push_str(&format!("{k}: {v}\r\n"));
    }
    let hdr_w = wide(&hdr_block);
    let (hdr_ptr, hdr_len) = if hdr_block.is_empty() {
        (ptr::null(), 0u32)
    } else {
        (hdr_w.as_ptr(), (hdr_w.len() - 1) as u32)
    };
    let (body_ptr, body_len) = match body {
        Some(bytes) if !bytes.is_empty() => {
            (bytes.as_ptr() as *mut core::ffi::c_void, bytes.len() as u32)
        }
        _ => (ptr::null_mut(), 0u32),
    };
    let sent =
        unsafe { WinHttpSendRequest(req.0, hdr_ptr, hdr_len, body_ptr, body_len, body_len, 0) };
    if sent == 0 {
        return Err(format!("HTTP request failed to {host}:{port}."));
    }
    if unsafe { WinHttpReceiveResponse(req.0, ptr::null_mut()) } == 0 {
        return Err(format!("No HTTP response received from {host}:{port}."));
    }

    let mut status: u32 = 0;
    let mut status_len = std::mem::size_of::<u32>() as u32;
    let _ = unsafe {
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            ptr::null(),
            &mut status as *mut u32 as *mut core::ffi::c_void,
            &mut status_len,
            ptr::null_mut(),
        )
    };

    let mut buf = [0u8; 4096];
    let mut err_body = Vec::new();
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("Generation cancelled.".into());
        }
        let mut avail: u32 = 0;
        if unsafe { WinHttpQueryDataAvailable(req.0, &mut avail) } == 0 {
            return Err("Failed while reading AI stream.".into());
        }
        if avail == 0 {
            break;
        }
        let to_read = (avail as usize).min(buf.len()) as u32;
        let mut read_n: u32 = 0;
        if unsafe {
            WinHttpReadData(
                req.0,
                buf.as_mut_ptr() as *mut core::ffi::c_void,
                to_read,
                &mut read_n,
            )
        } == 0
        {
            return Err("Failed while reading AI response bytes.".into());
        }
        if read_n == 0 {
            break;
        }
        let chunk = &buf[..read_n as usize];
        if status >= 400 {
            if err_body.len() < 4096 {
                err_body.extend_from_slice(chunk);
            }
        } else {
            on_chunk(chunk)?;
        }
    }

    if status >= 400 {
        let detail = String::from_utf8_lossy(&err_body);
        let msg = serde_json::from_str::<serde_json::Value>(&detail)
            .ok()
            .and_then(|v| {
                v.get("error")
                    .and_then(|e| e.get("message").and_then(|m| m.as_str()))
                    .or_else(|| v.get("message").and_then(|m| m.as_str()))
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| detail.trim().to_owned());
        return Err(format!("HTTP {status}: {msg}"));
    }
    Ok(())
}

#[cfg(not(windows))]
fn http_request_stream(
    method: &str,
    url: &str,
    headers: &[(&str, String)],
    body: Option<&[u8]>,
    cancel: &AtomicBool,
    mut on_chunk: impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    let mut cmd = Command::new("curl");
    cmd.args(["-sS", "-N", "-X", method, url]);
    for (k, v) in headers {
        cmd.arg("-H").arg(format!("{k}: {v}"));
    }
    if body.is_some() {
        cmd.args(["--data-binary", "@-"]).stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Could not launch curl for AI request: {e}"))?;
    if let (Some(bytes), Some(mut stdin)) = (body, child.stdin.take()) {
        let _ = stdin.write_all(bytes);
    }
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "Could not read curl stdout.".to_owned())?;
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    while reader.read_line(&mut line).unwrap_or(0) > 0 {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Generation cancelled.".into());
        }
        on_chunk(line.as_bytes())?;
        line.clear();
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    if !status.success() {
        return Err(format!("HTTP request failed ({status})."));
    }
    Ok(())
}

/// Builds a compact MySQL schema summary from loaded tables and column caches,
/// prioritizing tables mentioned in the user's prompt, explicitly pinned via `@table`,
/// or referenced in the current editor SQL.
#[allow(clippy::too_many_arguments)]
pub fn build_schema_summary(
    schema: Option<&str>,
    tables: &[String],
    columns_cache: &HashMap<(String, String), Vec<crate::db::ColumnInfo>>,
    pinned_tables: &[String],
    editor_sql: &str,
    user_prompt: &str,
    max_tables: usize,
    include_comments: bool,
) -> String {
    let Some(schema) = schema.filter(|s| !s.is_empty()) else {
        return String::new();
    };
    if tables.is_empty() {
        return format!("Active schema `{schema}` (tables not expanded yet).");
    }
    let sql_lower = editor_sql.to_ascii_lowercase();
    let prompt_lower = user_prompt.to_ascii_lowercase();

    let mut ranked: Vec<(u8, &String)> = tables
        .iter()
        .map(|t| {
            let tl = t.to_ascii_lowercase();
            let priority = if pinned_tables.iter().any(|p| p.eq_ignore_ascii_case(t)) {
                0
            } else if prompt_lower.contains(&tl) {
                1
            } else if sql_lower.contains(&tl) {
                2
            } else if columns_cache.contains_key(&(schema.to_owned(), t.clone())) {
                3
            } else {
                4
            };
            (priority, t)
        })
        .collect();
    ranked.sort_by_key(|&(prio, name)| (prio, name.as_str()));

    let mut out = format!("Schema `{schema}` ({} tables):\n", tables.len());
    for (_, table) in ranked.iter().take(max_tables) {
        if let Some(cols) = columns_cache.get(&(schema.to_owned(), (*table).clone())) {
            let col_list: Vec<String> = cols
                .iter()
                .take(40)
                .map(|c| {
                    let mut s = format!("`{}`", c.name);
                    if !c.column_type.is_empty() {
                        s.push(' ');
                        s.push_str(&c.column_type);
                    }
                    if c.is_primary_key {
                        s.push_str(" PK");
                    }
                    if include_comments && !c.comment.trim().is_empty() {
                        let note: String = c.comment.trim().chars().take(28).collect();
                        s.push_str(&format!(" /*{note}*/"));
                    }
                    s
                })
                .collect();
            out.push_str(&format!("- `{table}` ({})\n", col_list.join(", ")));
        } else {
            out.push_str(&format!("- `{table}`\n"));
        }
    }
    if tables.len() > max_tables {
        let remaining: Vec<&str> = ranked
            .iter()
            .skip(max_tables)
            .take(30)
            .map(|(_, t)| t.as_str())
            .collect();
        out.push_str(&format!(
            "Other tables in `{schema}`: {}\n",
            remaining.join(", ")
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_openai_and_anthropic_sse_deltas_and_sql_blocks() {
        let openai = r#"data: {"choices":[{"delta":{"content":"SELECT 1;"}}]}"#;
        assert_eq!(
            parse_sse_line(openai, ApiProtocol::OpenAiCompatible).as_deref(),
            Some("SELECT 1;")
        );
        assert_eq!(
            parse_sse_line("data: [DONE]", ApiProtocol::OpenAiCompatible),
            None
        );

        let claude = r#"data: {"type":"content_block_delta","delta":{"type":"text_delta","text":"FROM users"}}"#;
        assert_eq!(
            parse_sse_line(claude, ApiProtocol::Anthropic).as_deref(),
            Some("FROM users")
        );

        let reply = "Here is the query:\n```sql\nSELECT id, name\nFROM users\nWHERE active = 1;\n```\nSecond:\n```mysql\nSELECT COUNT(*) FROM orders;\n```";
        let blocks = extract_sql_blocks(reply);
        assert_eq!(blocks.len(), 2);
        assert!(blocks[0].starts_with("SELECT id, name"));
        assert_eq!(blocks[1], "SELECT COUNT(*) FROM orders;");
    }

    #[test]
    fn detects_external_backing_file_edits_cleanly() {
        let path = std::env::temp_dir().join("dockline_ai_backing_test.sql");
        fs::write(&path, "SELECT 1;\n").unwrap();
        assert_eq!(detect_external_file_update(&path, "SELECT 1;\n"), None);
        fs::write(&path, "SELECT 1, 2;\r\n").unwrap();
        assert_eq!(
            detect_external_file_update(&path, "SELECT 1;\n").as_deref(),
            Some("SELECT 1, 2;\n")
        );
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn prioritizes_referenced_and_pinned_tables_in_schema_summary() {
        let tables = vec![
            "audit_log".into(),
            "orders".into(),
            "users".into(),
            "settings".into(),
        ];
        let mut cache = HashMap::new();
        cache.insert(
            ("shop".into(), "orders".into()),
            vec![crate::db::ColumnInfo {
                name: "order_id".into(),
                column_type: "bigint".into(),
                comment: "订单号".into(),
                is_primary_key: true,
            }],
        );
        let summary = build_schema_summary(
            Some("shop"),
            &tables,
            &cache,
            &["users".into()],
            "SELECT * FROM orders",
            "查一下 orders",
            2,
            true,
        );
        assert!(summary.contains("`users`"), "{summary}");
        assert!(
            summary.contains("`orders` (`order_id` bigint PK /*订单号*/)"),
            "{summary}"
        );
    }

    #[cfg(windows)]
    #[test]
    fn finds_codex_standalone_release_directly_without_junctions() {
        let root = std::env::temp_dir().join(format!(
            "dockline_codex_probe_{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let standalone = root.join(".codex").join("packages").join("standalone");
        let old_bin = standalone
            .join("releases")
            .join("0.159.2-x86_64-pc-windows-msvc")
            .join("bin");
        let new_bin = standalone
            .join("releases")
            .join("0.172.0-x86_64-pc-windows-msvc")
            .join("bin");
        fs::create_dir_all(&old_bin).unwrap();
        fs::create_dir_all(&new_bin).unwrap();
        fs::write(old_bin.join("codex.exe"), b"old").unwrap();
        fs::write(new_bin.join("codex.exe"), b"new").unwrap();

        let picked = find_latest_codex_standalone_release(&root).unwrap();
        assert_eq!(picked, new_bin.join("codex.exe"));

        fs::write(
            standalone.join("auto-update-version"),
            "0.159.2-x86_64-pc-windows-msvc\n",
        )
        .unwrap();
        let pinned = find_latest_codex_standalone_release(&root).unwrap();
        assert_eq!(pinned, old_bin.join("codex.exe"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn parses_model_catalogs_for_api_codex_agy_and_pi() {
        // Direct API /models
        let api_json = r#"{
            "data": [
                {
                    "id": "deepseek-reasoner",
                    "owned_by": "deepseek",
                    "context_length": 131072,
                    "max_output_tokens": 32768
                },
                {
                    "id": "gpt-4o-mini",
                    "owned_by": "openai",
                    "context_window": 128000
                }
            ]
        }"#;
        let api_cat = parse_api_models_json(api_json, ApiProtocol::OpenAiCompatible).unwrap();
        assert_eq!(api_cat.models.len(), 2);
        let ds = api_cat.find_model("deepseek-reasoner").unwrap();
        assert_eq!(ds.context_window.as_deref(), Some("131.1K"));
        assert_eq!(ds.max_output.as_deref(), Some("32.8K"));
        assert!(ds.supports_thinking);

        // Ollama /api/tags
        let ollama_json = r#"{"models":[{"name":"qwen3:14b","details":{"family":"qwen3","parameter_size":"14B"}}]}"#;
        let ol = parse_ollama_tags_json(ollama_json).unwrap();
        assert_eq!(ol.models.len(), 1);
        assert_eq!(ol.models[0].id, "qwen3:14b");
        assert!(ol.models[0].supports_thinking);

        // Codex models_cache.json
        let codex_json = r#"{
            "models": [
                {
                    "slug": "codex/gpt-6.2-sol",
                    "display_name": "GPT-6.2-Sol",
                    "description": "Fast reasoning model",
                    "context_window": 500000,
                    "visibility": "list",
                    "default_reasoning_level": "low",
                    "supported_reasoning_levels": [
                        {"effort": "low"}, {"effort": "medium"}, {"effort": "high"}, {"effort": "xhigh"}, {"effort": "max"}
                    ],
                    "input_modalities": ["text", "image"]
                },
                {
                    "slug": "hidden-model",
                    "visibility": "hide"
                }
            ]
        }"#;
        let cx = parse_codex_models_cache_json(codex_json).unwrap();
        assert_eq!(cx.models.len(), 1);
        assert_eq!(cx.models[0].display_name, "GPT-6.2-Sol");
        assert_eq!(cx.models[0].context_window.as_deref(), Some("500K"));
        assert_eq!(cx.models[0].default_effort, Some(ThinkingEffort::Low));
        assert_eq!(cx.models[0].supported_efforts.len(), 5);
        assert!(cx.models[0].supports_images);

        // AGY models
        let agy_out = "Fetching available models...\ngemini-4-neon-xhigh\tGemini 4 Neon (XHigh)\nclaude-sonnet-5-5-high\tClaude Sonnet 5.5 (High)\n";
        let agy = parse_agy_models_output(agy_out).unwrap();
        assert_eq!(agy.models.len(), 2);
        assert_eq!(agy.models[0].id, "gemini-4-neon-xhigh");
        assert_eq!(agy.models[0].default_effort, Some(ThinkingEffort::XHigh));
        assert_eq!(agy.models[1].provider, "Anthropic");

        // Pi --list-models
        let pi_out = "Warning: No models match pattern \"x\"\nprovider      model              context  max-out  thinking  images\nagy-router    codex/gpt-6.2-sol  500K     65.5K    yes       yes\nopencode-go   glm-5.3            1M       131.1K   no        no\n";
        let pi = parse_pi_models_output(pi_out).unwrap();
        assert_eq!(pi.models.len(), 2);
        assert_eq!(pi.models[0].id, "agy-router/codex/gpt-6.2-sol");
        assert_eq!(pi.models[0].context_window.as_deref(), Some("500K"));
        assert_eq!(pi.models[0].max_output.as_deref(), Some("65.5K"));
        assert!(pi.models[0].supports_thinking);
        assert!(!pi.models[1].supports_thinking);
    }
}
