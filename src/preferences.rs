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

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Editor {
    pub font_size: u8,
    pub line_numbers: bool,
    pub wrap: bool,
    pub completion: bool,
    pub syntax_check: bool,
    pub syntax_colors: bool,
}

impl Default for Editor {
    fn default() -> Self {
        Self {
            font_size: 15,
            line_numbers: true,
            wrap: false,
            completion: true,
            syntax_check: true,
            syntax_colors: true,
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Results {
    pub query_rows: usize,
    pub preview_rows: usize,
    pub stripes: bool,
    pub copy_headers: bool,
    pub font_size: u8,
    pub row_height: u8,
    pub column_lines: bool,
    pub default_height: u8,
    pub csv_bom: bool,
    pub csv_null_literal: bool,
}

impl Default for Results {
    fn default() -> Self {
        Self {
            query_rows: db::ROW_LIMIT,
            preview_rows: db::PREVIEW_LIMIT,
            stripes: true,
            copy_headers: false,
            font_size: 13,
            row_height: 29,
            column_lines: true,
            default_height: 44,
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
    pub remember_password: bool,
    pub language: Language,
    pub theme: Theme,
    pub accent: Accent,
    pub status_bar: bool,
    pub system_schemas: bool,
    pub history_limit: usize,
    pub default_tls: TlsMode,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            editor: Editor::default(),
            results: Results::default(),
            zoom: 100,
            sidebar: true,
            remember_password: true,
            language: Language::default(),
            theme: Theme::default(),
            accent: Accent::default(),
            status_bar: true,
            system_schemas: true,
            history_limit: 60,
            default_tls: TlsMode::VerifyIdentity,
        }
    }
}

impl Preferences {
    pub fn normalize(&mut self) {
        self.editor.font_size = self.editor.font_size.clamp(10, 28);
        self.results.query_rows = self.results.query_rows.clamp(1, 10_000);
        self.results.preview_rows = self.results.preview_rows.clamp(1, 5_000);
        self.results.font_size = self.results.font_size.clamp(10, 24);
        self.results.row_height = self
            .results
            .row_height
            .clamp(22.max(self.results.font_size + 7), 48);
        self.results.default_height = self.results.default_height.clamp(25, 75);
        self.history_limit = self.history_limit.min(500);
        self.zoom = self.zoom.clamp(75, 175);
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
}
