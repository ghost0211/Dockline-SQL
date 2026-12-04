use crate::{db::ExportFormat, profiles};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

const MAX_LOGS_PER_TASK: usize = 50;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskActionKind {
    #[default]
    RunSql,
    ExportQuery,
    BackupSchema,
}

impl TaskActionKind {
    pub const ALL: [Self; 3] = [Self::RunSql, Self::ExportQuery, Self::BackupSchema];

    pub fn label(self) -> &'static str {
        match self {
            Self::RunSql => "Run SQL script",
            Self::ExportQuery => "Export query results",
            Self::BackupSchema => "Backup schema (.sql)",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleKind {
    #[default]
    IntervalMinutes,
    DailyTime,
}

impl ScheduleKind {
    pub const ALL: [Self; 2] = [Self::IntervalMinutes, Self::DailyTime];

    pub fn label(self) -> &'static str {
        match self {
            Self::IntervalMinutes => "Every N minutes",
            Self::DailyTime => "Daily at HH:MM",
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct TaskRunLog {
    pub started_unix: u64,
    pub elapsed_ms: u64,
    pub success: bool,
    pub summary: String,
    pub output_path: Option<PathBuf>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct ScheduledTask {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub profile_id: String,
    pub schema: String,
    pub kind: TaskActionKind,
    pub sql: String,
    pub export_format: ExportFormat,
    pub output_dir: PathBuf,
    pub file_prefix: String,
    pub backup_include_data: bool,
    pub backup_include_structure: bool,
    pub schedule_kind: ScheduleKind,
    pub interval_minutes: u32,
    pub daily_hour: u8,
    pub daily_minute: u8,
    pub tz_offset_hours: i8,
    pub last_run_unix: Option<u64>,
    pub last_daily_key: Option<String>,
    pub logs: Vec<TaskRunLog>,
}

impl Default for ScheduledTask {
    fn default() -> Self {
        Self {
            id: profiles::new_id(),
            name: "New scheduled task".into(),
            enabled: false,
            profile_id: String::new(),
            schema: String::new(),
            kind: TaskActionKind::RunSql,
            sql: "SELECT NOW() AS run_at;\n".into(),
            export_format: ExportFormat::Csv,
            output_dir: default_output_dir(),
            file_prefix: "dockline_task".into(),
            backup_include_data: true,
            backup_include_structure: true,
            schedule_kind: ScheduleKind::IntervalMinutes,
            interval_minutes: 60,
            daily_hour: 2,
            daily_minute: 0,
            tz_offset_hours: 8,
            last_run_unix: None,
            last_daily_key: None,
            logs: Vec::new(),
        }
    }
}

fn default_output_dir() -> PathBuf {
    profiles::path()
        .parent()
        .map_or_else(|| PathBuf::from("."), |p| p.join("scheduled_outputs"))
}

pub fn path() -> PathBuf {
    profiles::path().with_file_name("scheduled_tasks.json")
}

pub fn load() -> Vec<ScheduledTask> {
    match fs::read(path()) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(_) => Vec::new(),
    }
}

pub fn save(tasks: &[ScheduledTask]) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(tasks).map_err(|e| e.to_string())?;
    profiles::write_atomic(&path(), &bytes).map_err(|e| e.to_string())
}

pub fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// Converts Unix seconds + fixed timezone hour offset to `(year, month, day, hour, minute, second)`.
pub fn unix_to_ymdhms(unix_secs: u64, tz_offset_hours: i8) -> (i32, u32, u32, u32, u32, u32) {
    let shifted = (unix_secs as i64) + i64::from(tz_offset_hours) * 3600;
    let days = shifted.div_euclid(86_400);
    let secs_of_day = shifted.rem_euclid(86_400) as u32;
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;
    let second = secs_of_day % 60;

    // Howard Hinnant's civil_from_days algorithm (exact Gregorian calendar)
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let year = (y + i64::from(m <= 2)) as i32;
    (year, m, d, hour, minute, second)
}

pub fn format_timestamp_display(unix_secs: u64, tz_offset_hours: i8) -> String {
    let (y, m, d, hh, mm, ss) = unix_to_ymdhms(unix_secs, tz_offset_hours);
    format!("{y:04}-{m:02}-{d:02} {hh:02}:{mm:02}:{ss:02}")
}

pub fn format_timestamp_filename(unix_secs: u64, tz_offset_hours: i8) -> String {
    let (y, m, d, hh, mm, ss) = unix_to_ymdhms(unix_secs, tz_offset_hours);
    format!("{y:04}{m:02}{d:02}_{hh:02}{mm:02}{ss:02}")
}

impl ScheduledTask {
    pub fn schedule_summary(&self) -> String {
        match self.schedule_kind {
            ScheduleKind::IntervalMinutes => {
                let mins = self.interval_minutes.max(1);
                if mins.is_multiple_of(60) {
                    format!("Every {}h", mins / 60)
                } else {
                    format!("Every {mins}m")
                }
            }
            ScheduleKind::DailyTime => {
                let sign = if self.tz_offset_hours >= 0 { "+" } else { "" };
                format!(
                    "Daily {:02}:{:02} (UTC{sign}{})",
                    self.daily_hour.min(23),
                    self.daily_minute.min(59),
                    self.tz_offset_hours
                )
            }
        }
    }

    pub fn is_due(&self, now_unix: u64) -> bool {
        if !self.enabled {
            return false;
        }
        match self.schedule_kind {
            ScheduleKind::IntervalMinutes => {
                let interval = u64::from(self.interval_minutes.max(1)) * 60;
                match self.last_run_unix {
                    None => true,
                    Some(last) => now_unix.saturating_sub(last) >= interval,
                }
            }
            ScheduleKind::DailyTime => {
                let (y, m, d, hh, mm, _) = unix_to_ymdhms(now_unix, self.tz_offset_hours);
                let today_key = format!("{y:04}-{m:02}-{d:02}");
                if self.last_daily_key.as_deref() == Some(today_key.as_str()) {
                    return false;
                }
                let target_mins =
                    u32::from(self.daily_hour.min(23)) * 60 + u32::from(self.daily_minute.min(59));
                let cur_mins = hh * 60 + mm;
                cur_mins >= target_mins
            }
        }
    }

    pub fn record_log(&mut self, log: TaskRunLog) {
        let (y, m, d, _, _, _) = unix_to_ymdhms(log.started_unix, self.tz_offset_hours);
        self.last_run_unix = Some(log.started_unix);
        self.last_daily_key = Some(format!("{y:04}-{m:02}-{d:02}"));
        self.logs.insert(0, log);
        self.logs.truncate(MAX_LOGS_PER_TASK);
    }

    pub fn build_output_path(&self, now_unix: u64, ext: &str) -> PathBuf {
        let safe_prefix: String = self
            .file_prefix
            .trim()
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '_' | '-') {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let prefix = if safe_prefix.is_empty() {
            "dockline_task"
        } else {
            safe_prefix.as_str()
        };
        let stamp = format_timestamp_filename(now_unix, self.tz_offset_hours);
        self.output_dir.join(format!("{prefix}_{stamp}.{ext}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_civil_dates_and_schedule_due_checks() {
        // 2026-12-04 02:30:00 UTC == 2026-12-04 10:30:00 UTC+8
        let ts = 1_796_351_400u64;
        assert_eq!(unix_to_ymdhms(ts, 0), (2026, 12, 4, 2, 30, 0));
        assert_eq!(unix_to_ymdhms(ts, 8), (2026, 12, 4, 10, 30, 0));
        assert_eq!(format_timestamp_display(ts, 8), "2026-12-04 10:30:00");

        let mut task = ScheduledTask {
            enabled: true,
            schedule_kind: ScheduleKind::IntervalMinutes,
            interval_minutes: 30,
            last_run_unix: Some(ts - 1700),
            ..Default::default()
        };
        assert!(!task.is_due(ts));
        task.last_run_unix = Some(ts - 1800);
        assert!(task.is_due(ts));

        let mut daily = ScheduledTask {
            enabled: true,
            schedule_kind: ScheduleKind::DailyTime,
            daily_hour: 10,
            daily_minute: 15,
            tz_offset_hours: 8,
            ..Default::default()
        };
        assert!(daily.is_due(ts));
        daily.record_log(TaskRunLog {
            started_unix: ts,
            elapsed_ms: 42,
            success: true,
            summary: "OK".into(),
            output_path: None,
            error: None,
        });
        assert!(!daily.is_due(ts + 60));
        assert!(daily.is_due(ts + 86_400));
    }
}
