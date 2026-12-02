use crate::profiles;
use serde::{Deserialize, Serialize};
use std::{fs, io, path::PathBuf};

const MAX_SAVED_SQL: usize = 256 * 1024;
const MAX_SAVED_TABS: usize = 32;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct SavedTab {
    pub name: String,
    pub profile: Option<String>,
    pub sql: String,
    pub path: Option<PathBuf>,
    pub dirty: bool,
    pub result_fraction: Option<f32>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct SavedHistory {
    pub profile_id: String,
    pub connection: String,
    pub sql: String,
    pub elapsed_ms: u64,
    pub error: bool,
    pub reopen: bool,
    pub timestamp: u64,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct WorkspaceState {
    pub tabs: Vec<SavedTab>,
    pub active_index: usize,
    pub history: Vec<SavedHistory>,
    pub window_width: Option<f32>,
    pub window_height: Option<f32>,
}

fn path() -> PathBuf {
    profiles::path().with_file_name("workspace.json")
}

pub fn load() -> WorkspaceState {
    match fs::read(path()) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
        Err(err) if err.kind() == io::ErrorKind::NotFound => WorkspaceState::default(),
        Err(_) => WorkspaceState::default(),
    }
}

pub fn save(mut state: WorkspaceState) -> Result<(), String> {
    state.tabs.truncate(MAX_SAVED_TABS);
    for tab in &mut state.tabs {
        if tab.sql.len() > MAX_SAVED_SQL {
            let mut end = MAX_SAVED_SQL;
            while !tab.sql.is_char_boundary(end) {
                end -= 1;
            }
            tab.sql.truncate(end);
        }
    }
    let bytes = serde_json::to_vec_pretty(&state).map_err(|err| err.to_string())?;
    profiles::write_atomic(&path(), &bytes).map_err(|err| err.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_state_round_trips_json() {
        let state = WorkspaceState {
            tabs: vec![SavedTab {
                name: "Query 1".into(),
                profile: Some("p1".into()),
                sql: "SELECT 1;".into(),
                path: None,
                dirty: true,
                result_fraction: Some(0.42),
            }],
            active_index: 0,
            history: vec![SavedHistory {
                profile_id: "p1".into(),
                connection: "Local".into(),
                sql: "SELECT 1;".into(),
                elapsed_ms: 14,
                error: false,
                reopen: true,
                timestamp: 1_700_000_000,
            }],
            window_width: Some(1360.0),
            window_height: Some(860.0),
        };
        let encoded = serde_json::to_vec(&state).unwrap();
        let decoded: WorkspaceState = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(decoded.tabs.len(), 1);
        assert_eq!(decoded.tabs[0].sql, "SELECT 1;");
        assert_eq!(decoded.history[0].elapsed_ms, 14);
        assert_eq!(decoded.window_width, Some(1360.0));
    }
}
