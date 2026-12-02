use crate::{
    preferences::{AiEngine, AiSettings, ApiProtocol, LocalAgentKind},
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
        Arc, OnceLock,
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

fn find_executable_in_path(names: &[&str]) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        for name in names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

pub fn resolve_agent_binary(kind: LocalAgentKind, custom_path: &str) -> Option<PathBuf> {
    let custom = custom_path.trim();
    if !custom.is_empty() {
        let p = PathBuf::from(custom);
        if p.is_file() {
            return Some(p);
        }
    }
    #[cfg(windows)]
    {
        let mut candidates: Vec<PathBuf> = Vec::new();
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
        if let Some(appdata) = std::env::var_os("APPDATA")
            && kind == LocalAgentKind::Pi
        {
            let npm = PathBuf::from(appdata).join("npm");
            candidates.push(npm.join("pi.cmd"));
            candidates.push(npm.join("pi.ps1"));
        }
        for c in candidates {
            if c.is_file() {
                return Some(c);
            }
        }
        let path_names: &[&str] = match kind {
            LocalAgentKind::Agy => &["agy.exe", "agy.cmd", "agy"],
            LocalAgentKind::Codex => &["codex.exe", "codex.cmd", "codex"],
            LocalAgentKind::Pi => &["pi.cmd", "pi.exe", "pi.ps1", "pi"],
        };
        find_executable_in_path(path_names)
    }
    #[cfg(not(windows))]
    {
        find_executable_in_path(&[kind.binary_name()])
    }
}

pub fn detected_agents() -> &'static [DetectedAgent] {
    static DETECTED: OnceLock<Vec<DetectedAgent>> = OnceLock::new();
    DETECTED.get_or_init(|| {
        LocalAgentKind::ALL
            .iter()
            .map(|&kind| DetectedAgent {
                kind,
                path: resolve_agent_binary(kind, ""),
            })
            .collect()
    })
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
            let payload = serde_json::json!({
                "model": settings.model.trim(),
                "messages": msgs,
                "temperature": settings.temperature,
                "stream": true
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
            let mut msgs = Vec::new();
            for m in history.iter().rev().take(8).rev() {
                let role = match m.role {
                    ChatRole::User => "user",
                    ChatRole::Assistant => "assistant",
                };
                msgs.push(serde_json::json!({ "role": role, "content": m.text }));
            }
            msgs.push(serde_json::json!({ "role": "user", "content": user_full }));
            let payload = serde_json::json!({
                "model": settings.model.trim(),
                "system": system_msg,
                "max_tokens": 4096,
                "temperature": settings.temperature,
                "messages": msgs,
                "stream": true
            });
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
            cmd.arg("exec");
            if !settings.agent_model.trim().is_empty() {
                cmd.args(["-c", &format!("model=\"{}\"", settings.agent_model.trim())]);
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

#[cfg(windows)]
fn http_post_stream(
    url: &str,
    headers: &[(&str, String)],
    body: &[u8],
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

    let verb_w = wide("POST");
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
    let sent = unsafe {
        WinHttpSendRequest(
            req.0,
            hdr_w.as_ptr(),
            (hdr_w.len() - 1) as u32,
            body.as_ptr() as *mut core::ffi::c_void,
            body.len() as u32,
            body.len() as u32,
            0,
        )
    };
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
fn http_post_stream(
    url: &str,
    headers: &[(&str, String)],
    body: &[u8],
    cancel: &AtomicBool,
    mut on_chunk: impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    let mut cmd = Command::new("curl");
    cmd.args(["-sS", "-N", "-X", "POST", url]);
    for (k, v) in headers {
        cmd.arg("-H").arg(format!("{k}: {v}"));
    }
    cmd.args(["--data-binary", "@-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Could not launch curl for AI request: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(body);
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
}
