use crate::profiles;
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::PathBuf,
    sync::{OnceLock, mpsc},
    thread,
};

pub(crate) const MAX_SAVED_SQL: usize = 256 * 1024;
const MAX_SAVED_TABS: usize = 32;
const MAX_HISTORY_SQL: usize = 32 * 1024;

/// Truncates SQL to `MAX_SAVED_SQL` on a UTF-8 character boundary before cloning
/// on the UI thread so large scripts never stall periodic autosave snapshots.
pub(crate) fn truncate_for_save(sql: &str) -> String {
    if sql.len() <= MAX_SAVED_SQL {
        return sql.to_owned();
    }
    let mut end = MAX_SAVED_SQL;
    while end > 0 && !sql.is_char_boundary(end) {
        end -= 1;
    }
    sql[..end].to_owned()
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct SavedTab {
    pub name: String,
    pub profile: Option<String>,
    pub schema: Option<String>,
    pub sql: String,
    pub path: Option<PathBuf>,
    pub dirty: bool,
    pub result_fraction: Option<f32>,
    pub split_mode: Option<String>,
    pub secondary_sql: String,
    pub timeout_override_secs: Option<u16>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct SavedHistory {
    pub profile_id: String,
    pub connection: String,
    pub schema: Option<String>,
    pub sql: String,
    pub elapsed_ms: u64,
    pub returned_rows: Option<u64>,
    pub affected_rows: Option<u64>,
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
    pub window_x: Option<f32>,
    pub window_y: Option<f32>,
}

#[derive(Clone, Debug, Default)]
pub struct LoadOutcome {
    pub state: WorkspaceState,
    pub warning: Option<String>,
}

fn path() -> PathBuf {
    profiles::path().with_file_name("workspace.json")
}

pub fn load() -> WorkspaceState {
    load_with_warning().state
}

pub fn load_with_warning() -> LoadOutcome {
    let target = path();
    match fs::read(&target) {
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(state) => LoadOutcome {
                state,
                warning: None,
            },
            Err(err) => {
                let backup = target.with_file_name("workspace.json.bad");
                let _ = fs::copy(&target, &backup);
                LoadOutcome {
                    state: WorkspaceState::default(),
                    warning: Some(format!(
                        "Workspace file was corrupted ({err}); backed up to {} and reset.",
                        backup.display()
                    )),
                }
            }
        },
        Err(err) if err.kind() == io::ErrorKind::NotFound => LoadOutcome::default(),
        Err(err) => LoadOutcome {
            state: WorkspaceState::default(),
            warning: Some(format!("Could not read workspace state: {err}")),
        },
    }
}

fn normalize_state(mut state: WorkspaceState) -> (WorkspaceState, Option<String>) {
    let mut warnings = Vec::new();
    if state.tabs.len() > MAX_SAVED_TABS {
        warnings.push(format!(
            "Only the first {MAX_SAVED_TABS} query tabs are persisted."
        ));
        state.tabs.truncate(MAX_SAVED_TABS);
    }
    let mut truncated_tabs = 0usize;
    for tab in &mut state.tabs {
        if tab.sql.len() > MAX_SAVED_SQL {
            let mut end = MAX_SAVED_SQL;
            while end > 0 && !tab.sql.is_char_boundary(end) {
                end -= 1;
            }
            tab.sql.truncate(end);
            truncated_tabs += 1;
        }
        if tab.secondary_sql.len() > MAX_SAVED_SQL {
            let mut end = MAX_SAVED_SQL;
            while end > 0 && !tab.secondary_sql.is_char_boundary(end) {
                end -= 1;
            }
            tab.secondary_sql.truncate(end);
            truncated_tabs += 1;
        }
    }
    if truncated_tabs > 0 {
        warnings.push(format!(
            "{truncated_tabs} unsaved tab draft(s) exceeded 256 KiB and were truncated in workspace.json; save to a .sql file to keep full contents."
        ));
    }
    for entry in &mut state.history {
        if entry.sql.len() > MAX_HISTORY_SQL {
            let mut end = MAX_HISTORY_SQL;
            while end > 0 && !entry.sql.is_char_boundary(end) {
                end -= 1;
            }
            entry.sql.truncate(end);
        }
    }
    let warning = (!warnings.is_empty()).then(|| warnings.join(" "));
    (state, warning)
}

pub fn save(state: WorkspaceState) -> Result<Option<String>, String> {
    let (state, warning) = normalize_state(state);
    let bytes = serde_json::to_vec_pretty(&state).map_err(|err| err.to_string())?;
    profiles::write_atomic(&path(), &bytes).map_err(|err| err.to_string())?;
    Ok(warning)
}

/// Queues a non-blocking workspace save on a dedicated background writer thread,
/// coalescing rapid bursts so the UI thread never blocks on disk I/O.
pub fn save_async(state: WorkspaceState) {
    static TX: OnceLock<mpsc::Sender<WorkspaceState>> = OnceLock::new();
    let tx = TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<WorkspaceState>();
        thread::spawn(move || {
            while let Ok(mut latest) = rx.recv() {
                while let Ok(newer) = rx.try_recv() {
                    latest = newer;
                }
                let _ = save(latest);
            }
        });
        tx
    });
    let _ = tx.send(state);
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
                schema: Some("erow_biz".into()),
                sql: "SELECT 1;".into(),
                path: None,
                dirty: true,
                result_fraction: Some(0.42),
                split_mode: Some("vertical".into()),
                secondary_sql: "SELECT 2;".into(),
                timeout_override_secs: Some(30),
            }],
            active_index: 0,
            history: vec![SavedHistory {
                profile_id: "p1".into(),
                connection: "Local".into(),
                schema: Some("erow_biz".into()),
                sql: "SELECT 1;".into(),
                elapsed_ms: 14,
                returned_rows: Some(1),
                affected_rows: None,
                error: false,
                reopen: true,
                timestamp: 1_700_000_000,
            }],
            window_width: Some(1360.0),
            window_height: Some(860.0),
            window_x: None,
            window_y: None,
        };
        let encoded = serde_json::to_vec(&state).unwrap();
        let decoded: WorkspaceState = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(decoded.tabs.len(), 1);
        assert_eq!(decoded.tabs[0].schema.as_deref(), Some("erow_biz"));
        assert_eq!(decoded.tabs[0].sql, "SELECT 1;");
        assert_eq!(decoded.history[0].elapsed_ms, 14);
        assert_eq!(decoded.window_width, Some(1360.0));
    }

    #[test]
    fn normalize_state_truncates_utf8_safely_and_reports_warnings() {
        let huge_sql = "中文查询语句;\n".repeat(25_000);
        let state = WorkspaceState {
            tabs: vec![SavedTab {
                name: "Big".into(),
                sql: huge_sql.clone(),
                ..Default::default()
            }],
            history: vec![SavedHistory {
                sql: huge_sql,
                ..Default::default()
            }],
            ..Default::default()
        };
        let (normalized, warning) = normalize_state(state);
        assert!(warning.is_some());
        assert!(normalized.tabs[0].sql.len() <= MAX_SAVED_SQL);
        assert!(normalized.history[0].sql.len() <= MAX_HISTORY_SQL);
    }

    #[test]
    fn truncate_for_save_respects_utf8_boundaries() {
        let huge = "汉".repeat(MAX_SAVED_SQL);
        let out = truncate_for_save(&huge);
        assert!(out.len() <= MAX_SAVED_SQL);
        assert!(out.len() > MAX_SAVED_SQL - 4);
        assert!(out.is_char_boundary(out.len()));
    }
}
