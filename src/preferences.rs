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
    pub highlight_active_line: bool,
    pub highlight_matching_brackets: bool,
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
            highlight_active_line: true,
            highlight_matching_brackets: true,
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

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Preferences {
    pub editor: Editor,
    pub results: Results,
    pub zoom: u8,
    pub sidebar: bool,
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
    pub confirm_dangerous_sql: bool,
    pub confirm_production_writes: bool,
    pub check_updates_on_startup: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            editor: Editor::default(),
            results: Results::default(),
            zoom: 100,
            sidebar: true,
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
