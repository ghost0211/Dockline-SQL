use crate::{
    db,
    profiles::{self, TlsMode},
};
use serde::{Deserialize, Serialize};
use std::{fs, io, path::PathBuf};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    #[default]
    English,
    SimplifiedChinese,
}

impl Language {
    pub const ALL: [Self; 2] = [Self::English, Self::SimplifiedChinese];

    pub fn label(self) -> &'static str {
        match self {
            Self::English => "English",
            Self::SimplifiedChinese => "简体中文",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    Light,
    Dark,
    System,
}

impl Theme {
    pub const ALL: [Self; 3] = [Self::Light, Self::Dark, Self::System];

    pub fn label(self) -> &'static str {
        match self {
            Self::Light => "Light",
            Self::Dark => "Dark",
            Self::System => "Follow system",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Accent {
    #[default]
    Teal,
    Blue,
    Purple,
    Amber,
}

impl Accent {
    pub const ALL: [Self; 4] = [Self::Teal, Self::Blue, Self::Purple, Self::Amber];

    pub fn label(self) -> &'static str {
        match self {
            Self::Teal => "Teal",
            Self::Blue => "Blue",
            Self::Purple => "Purple",
            Self::Amber => "Amber",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NullStyle {
    #[default]
    Badge,
    Text,
    Empty,
}

impl NullStyle {
    pub const ALL: [Self; 3] = [Self::Badge, Self::Text, Self::Empty];

    pub fn label(self) -> &'static str {
        match self {
            Self::Badge => "NULL badge",
            Self::Text => "Muted NULL text",
            Self::Empty => "Blank cell",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IdentifierQuote {
    #[default]
    Always,
    Needed,
    Never,
}

impl IdentifierQuote {
    pub const ALL: [Self; 3] = [Self::Always, Self::Needed, Self::Never];

    pub fn label(self) -> &'static str {
        match self {
            Self::Always => "Always quote (`name`)",
            Self::Needed => "Only when needed",
            Self::Never => "Never quote",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum KeywordCase {
    #[default]
    Upper,
    Lower,
    Preserve,
}

impl KeywordCase {
    pub const ALL: [Self; 3] = [Self::Upper, Self::Lower, Self::Preserve];

    pub fn label(self) -> &'static str {
        match self {
            Self::Upper => "UPPERCASE",
            Self::Lower => "lowercase",
            Self::Preserve => "Preserve original",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CommaStyle {
    #[default]
    Trailing,
    Leading,
}

impl CommaStyle {
    pub const ALL: [Self; 2] = [Self::Trailing, Self::Leading];

    pub fn label(self) -> &'static str {
        match self {
            Self::Trailing => "Trailing (col,)",
            Self::Leading => "Leading (, col)",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ListLayout {
    #[default]
    NewLineEach,
    FirstOnSameLine,
    Inline,
}

impl ListLayout {
    pub const ALL: [Self; 3] = [Self::NewLineEach, Self::FirstOnSameLine, Self::Inline];

    pub fn label(self) -> &'static str {
        match self {
            Self::NewLineEach => "Each item on new line",
            Self::FirstOnSameLine => "First item after keyword",
            Self::Inline => "Keep inline",
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct SqlFormat {
    pub keyword_case: KeywordCase,
    pub select_columns: ListLayout,
    pub comma_style: CommaStyle,
    pub break_and_or: bool,
    pub indent_join_on: bool,
    pub break_group_order: bool,
    pub format_case_expr: bool,
    pub indent_subqueries: bool,
    pub space_around_operators: bool,
    pub blank_lines_between_statements: u8,
}

impl Default for SqlFormat {
    fn default() -> Self {
        Self {
            keyword_case: KeywordCase::Upper,
            select_columns: ListLayout::NewLineEach,
            comma_style: CommaStyle::Trailing,
            break_and_or: true,
            indent_join_on: true,
            break_group_order: false,
            format_case_expr: true,
            indent_subqueries: true,
            space_around_operators: true,
            blank_lines_between_statements: 1,
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Editor {
    pub font_size: u8,
    pub tab_size: u8,
    pub line_numbers: bool,
    pub wrap: bool,
    pub completion: bool,
    pub completion_uppercase_keywords: bool,
    pub completion_quote_identifiers: IdentifierQuote,
    pub completion_auto_parens: bool,
    pub completion_min_chars: u8,
    pub syntax_check: bool,
    pub syntax_colors: bool,
    pub format_uppercase: bool,
    pub format: SqlFormat,
    pub highlight_active_line: bool,
    pub highlight_matching_brackets: bool,
    pub highlight_occurrences: bool,
    pub auto_close_pairs: bool,
    pub trim_trailing_whitespace_on_save: bool,
}

impl Default for Editor {
    fn default() -> Self {
        Self {
            font_size: 15,
            tab_size: 4,
            line_numbers: true,
            wrap: false,
            completion: true,
            completion_uppercase_keywords: true,
            completion_quote_identifiers: IdentifierQuote::Always,
            completion_auto_parens: true,
            completion_min_chars: 2,
            syntax_check: true,
            syntax_colors: true,
            format_uppercase: true,
            format: SqlFormat::default(),
            highlight_active_line: true,
            highlight_matching_brackets: true,
            highlight_occurrences: true,
            auto_close_pairs: true,
            trim_trailing_whitespace_on_save: false,
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Results {
    pub page_size: usize,
    pub query_rows: usize,
    pub preview_rows: usize,
    pub auto_limit: bool,
    pub show_column_types: bool,
    pub show_column_comments: bool,
    pub stripes: bool,
    pub copy_headers: bool,
    pub font_size: u8,
    pub row_height: u8,
    pub column_lines: bool,
    pub default_height: u8,
    pub max_auto_column_width: u16,
    pub null_style: NullStyle,
    pub default_export: db::ExportFormat,
    pub csv_bom: bool,
    pub csv_null_literal: bool,
}

impl Default for Results {
    fn default() -> Self {
        Self {
            page_size: db::DEFAULT_PAGE_SIZE,
            query_rows: db::ROW_LIMIT,
            preview_rows: db::PREVIEW_LIMIT,
            auto_limit: true,
            show_column_types: true,
            show_column_comments: true,
            stripes: true,
            copy_headers: false,
            font_size: 13,
            row_height: 29,
            column_lines: true,
            default_height: 44,
            max_auto_column_width: 320,
            null_style: NullStyle::Badge,
            default_export: db::ExportFormat::Csv,
            csv_bom: false,
            csv_null_literal: false,
        }
    }
}

pub const DEFAULT_CODE_FONT: &str = "Sarasa Term SC";

#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(default)]
pub struct Fonts {
    /// Empty means system default UI font (Segoe UI + Microsoft YaHei).
    pub ui: String,
    pub editor: String,
    pub console: String,
    pub results: String,
}

impl Default for Fonts {
    fn default() -> Self {
        Self {
            ui: String::new(),
            editor: DEFAULT_CODE_FONT.into(),
            console: DEFAULT_CODE_FONT.into(),
            results: DEFAULT_CODE_FONT.into(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AiEngine {
    #[default]
    DirectApi,
    LocalAgent,
}

impl AiEngine {
    pub const ALL: [Self; 2] = [Self::DirectApi, Self::LocalAgent];

    pub fn label(self) -> &'static str {
        match self {
            Self::DirectApi => "Direct LLM API",
            Self::LocalAgent => "Local Agent CLI",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ApiProtocol {
    #[default]
    OpenAiCompatible,
    Anthropic,
}

impl ApiProtocol {
    pub const ALL: [Self; 2] = [Self::OpenAiCompatible, Self::Anthropic];

    pub fn label(self) -> &'static str {
        match self {
            Self::OpenAiCompatible => "OpenAI compatible",
            Self::Anthropic => "Anthropic Claude",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LocalAgentKind {
    #[default]
    Agy,
    Codex,
    Pi,
}

impl LocalAgentKind {
    pub const ALL: [Self; 3] = [Self::Agy, Self::Codex, Self::Pi];

    pub fn label(self) -> &'static str {
        match self {
            Self::Agy => "AGY CLI (agy)",
            Self::Codex => "Codex CLI (codex)",
            Self::Pi => "Pi CLI (pi)",
        }
    }

    pub fn binary_name(self) -> &'static str {
        match self {
            Self::Agy => "agy",
            Self::Codex => "codex",
            Self::Pi => "pi",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ThinkingEffort {
    #[default]
    Auto,
    Off,
    Minimal,
    Low,
    Medium,
    High,
    XHigh,
    Max,
}

impl ThinkingEffort {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto (default)",
            Self::Off => "Off",
            Self::Minimal => "Minimal",
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
            Self::XHigh => "XHigh",
            Self::Max => "Max",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Off => "Off",
            Self::Minimal => "Minimal",
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
            Self::XHigh => "XHigh",
            Self::Max => "Max",
        }
    }

    pub fn parse_level(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" | "default" => Some(Self::Auto),
            "off" | "none" | "disabled" => Some(Self::Off),
            "minimal" | "min" => Some(Self::Minimal),
            "low" => Some(Self::Low),
            "medium" | "med" => Some(Self::Medium),
            "high" => Some(Self::High),
            "xhigh" | "extra_high" | "extra-high" => Some(Self::XHigh),
            "max" | "maximum" => Some(Self::Max),
            _ => None,
        }
    }

    pub fn cli_value(self) -> Option<&'static str> {
        match self {
            Self::Auto => None,
            Self::Off => Some("off"),
            Self::Minimal => Some("minimal"),
            Self::Low => Some("low"),
            Self::Medium => Some("medium"),
            Self::High => Some("high"),
            Self::XHigh => Some("xhigh"),
            Self::Max => Some("max"),
        }
    }

    pub fn agy_effort(self) -> Option<&'static str> {
        match self {
            Self::Auto | Self::Off => None,
            Self::Minimal | Self::Low => Some("low"),
            Self::Medium => Some("medium"),
            Self::High => Some("high"),
            Self::XHigh => Some("xhigh"),
            Self::Max => Some("max"),
        }
    }

    pub fn codex_effort(self) -> Option<&'static str> {
        match self {
            Self::Auto => None,
            Self::Off => Some("none"),
            Self::Minimal | Self::Low => Some("low"),
            Self::Medium => Some("medium"),
            Self::High => Some("high"),
            Self::XHigh => Some("xhigh"),
            Self::Max => Some("max"),
        }
    }

    pub fn openai_reasoning_effort(self) -> Option<&'static str> {
        match self {
            Self::Auto | Self::Off => None,
            Self::Minimal => Some("minimal"),
            Self::Low => Some("low"),
            Self::Medium => Some("medium"),
            Self::High => Some("high"),
            Self::XHigh | Self::Max => Some("xhigh"),
        }
    }

    pub fn anthropic_budget_tokens(self) -> Option<u32> {
        match self {
            Self::Auto | Self::Off => None,
            Self::Minimal => Some(1024),
            Self::Low => Some(2048),
            Self::Medium => Some(8192),
            Self::High => Some(16384),
            Self::XHigh => Some(24576),
            Self::Max => Some(32768),
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct AiSettings {
    pub engine: AiEngine,
    pub protocol: ApiProtocol,
    pub base_url: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key_credential_id: Option<String>,
    pub temperature: f32,
    pub thinking_effort: ThinkingEffort,
    pub system_prompt: String,
    pub agent_kind: LocalAgentKind,
    pub agent_custom_path: String,
    pub agent_model: String,
    pub agent_extra_args: String,
    pub agent_allow_file_edit: bool,
    pub max_schema_tables: u8,
    pub include_column_comments: bool,
    pub include_editor_sql: bool,
    pub auto_save_backing_file: bool,
    pub remote_consent_accepted: bool,
    pub allow_read_only_probe: bool,
}

impl Default for AiSettings {
    fn default() -> Self {
        Self {
            engine: AiEngine::DirectApi,
            protocol: ApiProtocol::OpenAiCompatible,
            base_url: "https://api.openai.com/v1".into(),
            model: "gpt-4o-mini".into(),
            api_key_credential_id: None,
            temperature: 0.2,
            thinking_effort: ThinkingEffort::Auto,
            system_prompt: String::new(),
            agent_kind: LocalAgentKind::Agy,
            agent_custom_path: String::new(),
            agent_model: String::new(),
            agent_extra_args: String::new(),
            agent_allow_file_edit: false,
            max_schema_tables: 12,
            include_column_comments: true,
            include_editor_sql: true,
            auto_save_backing_file: false,
            remote_consent_accepted: false,
            allow_read_only_probe: false,
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct MaskingSettings {
    pub enabled: bool,
    pub prod_and_readonly_only: bool,
    pub patterns: Vec<String>,
}

impl Default for MaskingSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            prod_and_readonly_only: true,
            patterns: vec![
                "phone".into(),
                "mobile".into(),
                "tel".into(),
                "id_card".into(),
                "idcard".into(),
                "ssn".into(),
                "email".into(),
                "bank_card".into(),
                "card_no".into(),
                "password".into(),
                "secret".into(),
                "token".into(),
            ],
        }
    }
}

impl MaskingSettings {
    pub fn matches_column(&self, column_name: &str) -> bool {
        if !self.enabled {
            return false;
        }
        let lower = column_name.to_ascii_lowercase();
        self.patterns
            .iter()
            .map(|p| p.trim().to_ascii_lowercase())
            .filter(|p| !p.is_empty())
            .any(|p| lower.contains(&p))
    }

    pub fn mask_value(column_name: &str, value: &str) -> String {
        let lower = column_name.to_ascii_lowercase();
        if lower.contains("password") || lower.contains("secret") || lower.contains("token") {
            return "••••••••".into();
        }
        if let Some((local, domain)) = value.split_once('@') {
            let prefix: String = local.chars().take(2).collect();
            return format!("{prefix}***@{domain}");
        }
        let chars: Vec<char> = value.chars().collect();
        match chars.len() {
            0 => String::new(),
            1..=4 => "****".into(),
            5..=8 => {
                let head: String = chars[..2].iter().collect();
                let tail: String = chars[chars.len() - 2..].iter().collect();
                format!("{head}****{tail}")
            }
            _ => {
                let head: String = chars[..3].iter().collect();
                let tail: String = chars[chars.len() - 4..].iter().collect();
                format!("{head}****{tail}")
            }
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Preferences {
    pub editor: Editor,
    pub results: Results,
    pub fonts: Fonts,
    pub ai: AiSettings,
    pub masking: MaskingSettings,
    pub zoom: u8,
    pub sidebar: bool,
    pub ai_panel: bool,
    pub restore_workspace: bool,
    pub confirm_close_dirty: bool,
    pub remember_password: bool,
    pub language: Language,
    pub theme: Theme,
    pub accent: Accent,
    pub status_bar: bool,
    pub system_schemas: bool,
    pub history_limit: usize,
    pub default_tls: TlsMode,
    pub query_timeout_secs: u16,
    pub keepalive_secs: u16,
    pub auto_reconnect: bool,
    pub confirm_dangerous_sql: bool,
    pub confirm_production_writes: bool,
    pub check_updates_on_startup: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            editor: Editor::default(),
            results: Results::default(),
            fonts: Fonts::default(),
            ai: AiSettings::default(),
            masking: MaskingSettings::default(),
            zoom: 100,
            sidebar: true,
            ai_panel: false,
            restore_workspace: true,
            confirm_close_dirty: true,
            remember_password: true,
            language: Language::default(),
            theme: Theme::default(),
            accent: Accent::default(),
            status_bar: true,
            system_schemas: true,
            history_limit: 60,
            default_tls: TlsMode::VerifyIdentity,
            query_timeout_secs: 300,
            keepalive_secs: 30,
            auto_reconnect: true,
            confirm_dangerous_sql: true,
            confirm_production_writes: true,
            check_updates_on_startup: true,
        }
    }
}

impl Preferences {
    pub fn normalize(&mut self) {
        self.editor.font_size = self.editor.font_size.clamp(10, 28);
        self.editor.tab_size = self.editor.tab_size.clamp(2, 8);
        self.editor.completion_min_chars = self.editor.completion_min_chars.clamp(1, 4);
        self.editor.format.blank_lines_between_statements =
            self.editor.format.blank_lines_between_statements.min(2);
        self.results.page_size = self.results.page_size.clamp(10, 5_000);
        self.results.query_rows = self.results.query_rows.clamp(1, 50_000);
        self.results.preview_rows = self.results.preview_rows.clamp(10, 5_000);
        self.results.font_size = self.results.font_size.clamp(10, 24);
        self.results.row_height = self
            .results
            .row_height
            .clamp(22.max(self.results.font_size + 7), 48);
        self.results.default_height = self.results.default_height.clamp(25, 75);
        self.results.max_auto_column_width = self.results.max_auto_column_width.clamp(140, 640);
        self.history_limit = self.history_limit.min(500);
        self.zoom = self.zoom.clamp(75, 175);
        self.query_timeout_secs = self.query_timeout_secs.clamp(5, 3600);
        self.keepalive_secs = self.keepalive_secs.min(600);
        self.ai.temperature = self.ai.temperature.clamp(0.0, 2.0);
        self.ai.max_schema_tables = self.ai.max_schema_tables.clamp(1, 50);
    }

    pub fn load() -> Result<Self, String> {
        match fs::read(path()) {
            Ok(bytes) => {
                let mut value: Self =
                    serde_json::from_slice(&bytes).map_err(|err| err.to_string())?;
                value.normalize();
                Ok(value)
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(err) => Err(err.to_string()),
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(self).map_err(|err| err.to_string())?;
        profiles::write_atomic(&path(), &bytes).map_err(|err| err.to_string())
    }
}

fn path() -> PathBuf {
    profiles::path().with_file_name("settings.json")
}

#[cfg(test)]
#[test]
fn previous_settings_keep_their_values_when_new_options_are_added() {
    let legacy =
        r#"{"zoom":115,"sidebar":false,"results":{"query_rows":3200},"editor":{"wrap":true}}"#;
    let saved: Preferences = serde_json::from_str(legacy).unwrap();
    let defaults = Preferences::default();
    assert_eq!(saved.zoom, 115);
    assert!(!saved.sidebar);
    assert_eq!(saved.results.query_rows, 3200);
    assert!(saved.editor.wrap);
    assert_eq!(saved.language, defaults.language);
    assert_eq!(saved.theme, defaults.theme);
    assert_eq!(saved.results.row_height, defaults.results.row_height);
    assert_eq!(saved.results.page_size, defaults.results.page_size);
    assert_eq!(
        saved.results.show_column_types,
        defaults.results.show_column_types
    );
    assert_eq!(
        saved.results.show_column_comments,
        defaults.results.show_column_comments
    );
    assert_eq!(saved.query_timeout_secs, defaults.query_timeout_secs);
}

#[cfg(test)]
#[test]
fn masking_matches_sensitive_columns_and_masks_values() {
    let mut cfg = MaskingSettings::default();
    assert!(!cfg.matches_column("phone"));
    cfg.enabled = true;
    assert!(cfg.matches_column("user_phone"));
    assert!(cfg.matches_column("API_SECRET_TOKEN"));
    assert!(!cfg.matches_column("order_amount"));
    assert_eq!(
        MaskingSettings::mask_value("password_hash", "s3cr3t"),
        "••••••••"
    );
    assert_eq!(
        MaskingSettings::mask_value("email", "alice@example.com"),
        "al***@example.com"
    );
    assert_eq!(
        MaskingSettings::mask_value("mobile_phone", "13812345678"),
        "138****5678"
    );
}
