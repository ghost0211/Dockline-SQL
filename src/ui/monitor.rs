use super::locale::{msg, tr};
use super::{Action, Load, Session, style::*};
use crate::{db, profiles::Profile};
use eframe::egui::*;
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum VarCategory {
    #[default]
    All,
    InnoDb,
    Connections,
    Charset,
    Memory,
    Logs,
    Timeouts,
    SqlMode,
}

impl VarCategory {
    const ALL: [Self; 8] = [
        Self::All,
        Self::InnoDb,
        Self::Connections,
        Self::Charset,
        Self::Memory,
        Self::Logs,
        Self::Timeouts,
        Self::SqlMode,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::All => "All categories",
            Self::InnoDb => "InnoDB",
            Self::Connections => "Connections",
            Self::Charset => "Charset",
            Self::Memory => "Memory & cache",
            Self::Logs => "Logs & binlog",
            Self::Timeouts => "Timeouts",
            Self::SqlMode => "SQL & security",
        }
    }

    pub(crate) fn matches(self, name: &str) -> bool {
        let lower = name.to_ascii_lowercase();
        match self {
            Self::All => true,
            Self::InnoDb => lower.starts_with("innodb_"),
            Self::Connections => {
                lower.contains("connect")
                    || lower.contains("thread")
                    || lower.contains("port")
                    || lower.contains("host")
                    || lower.contains("bind_")
            }
            Self::Charset => lower.contains("character_set") || lower.contains("collation"),
            Self::Memory => {
                lower.contains("buffer")
                    || lower.contains("cache")
                    || lower.contains("memory")
                    || lower.contains("tmp_table")
                    || lower.contains("sort_")
                    || lower.contains("join_buffer")
                    || lower.contains("max_heap")
            }
            Self::Logs => {
                lower.contains("log")
                    || lower.contains("binlog")
                    || lower.contains("gtid")
                    || lower.contains("relay")
                    || lower.contains("repl")
                    || lower.contains("sync_")
            }
            Self::Timeouts => lower.contains("timeout") || lower.contains("wait_"),
            Self::SqlMode => {
                lower.contains("sql_")
                    || lower.contains("read_only")
                    || lower.contains("autocommit")
                    || lower.contains("transaction")
                    || lower.contains("ssl")
                    || lower.contains("tls")
            }
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct PendingKill {
    pub pid: u64,
    pub user: String,
    pub db: String,
    pub info: String,
    pub query_only: bool,
}

#[derive(Clone, Debug)]
pub(super) struct EditingVar {
    pub name: String,
    pub value: String,
    pub global: bool,
}

pub(super) struct Monitor {
    pub kind: db::MonitorKind,
    pub global: bool,
    pub data: Load<db::MonitorPayload>,
    pub loading: bool,
    pub last_updated: Option<Instant>,
    pub last_attempt: Option<Instant>,
    pub consecutive_errors: u32,
    pub prev_status: Option<(Instant, HashMap<String, f64>)>,
    pub curr_status: Option<(Instant, HashMap<String, f64>)>,
    pub auto_refresh_secs: u64,
    pub filter: String,
    pub hide_sleep: bool,
    pub only_nonzero: bool,
    pub only_changed: bool,
    pub category: VarCategory,
    pub sub_tab: usize,
    pub sort_col: usize,
    pub sort_asc: bool,
    pub selected_key: Option<String>,
    pub pending_kill: Option<PendingKill>,
    pub editing_var: Option<EditingVar>,
}

impl Monitor {
    pub(super) fn new(kind: db::MonitorKind) -> Self {
        let (sort_col, sort_asc) = Self::default_sort(kind);
        Self {
            kind,
            global: true,
            data: Load::Loading,
            loading: true,
            last_updated: None,
            last_attempt: None,
            consecutive_errors: 0,
            prev_status: None,
            curr_status: None,
            auto_refresh_secs: match kind {
                db::MonitorKind::Processes | db::MonitorKind::Locks => 5,
                _ => 0,
            },
            filter: String::new(),
            hide_sleep: false,
            only_nonzero: false,
            only_changed: false,
            category: VarCategory::All,
            sub_tab: 0,
            sort_col,
            sort_asc,
            selected_key: None,
            pending_kill: None,
            editing_var: None,
        }
    }

    fn default_sort(kind: db::MonitorKind) -> (usize, bool) {
        match kind {
            db::MonitorKind::Processes => (5, false),
            db::MonitorKind::Locks => (3, false),
            db::MonitorKind::SlowSql => (2, false),
            db::MonitorKind::TableHealth => (6, false),
            db::MonitorKind::Variables | db::MonitorKind::Status | db::MonitorKind::Replication => {
                (0, true)
            }
        }
    }

    pub(super) fn apply_data(
        &mut self,
        kind: db::MonitorKind,
        global: bool,
        result: Result<db::MonitorPayload, db::Failure>,
    ) {
        if kind != self.kind || global != self.global {
            return;
        }
        self.loading = false;
        let now = Instant::now();
        self.last_attempt = Some(now);
        if let Ok(payload) = &result {
            self.last_updated = Some(now);
            self.consecutive_errors = 0;
            if kind == db::MonitorKind::Status {
                let map = extract_numeric_kv(&payload.grid);
                if let Some(prev) = self.curr_status.take() {
                    self.prev_status = Some(prev);
                }
                self.curr_status = Some((now, map));
            }
        } else {
            self.consecutive_errors = self.consecutive_errors.saturating_add(1).min(6);
        }
        self.data = result.into();
    }

    pub(super) fn switch_kind(&mut self, kind: db::MonitorKind) {
        if self.kind == kind {
            return;
        }
        self.kind = kind;
        self.data = Load::Loading;
        self.loading = true;
        self.last_updated = None;
        self.last_attempt = None;
        self.consecutive_errors = 0;
        self.prev_status = None;
        self.curr_status = None;
        self.selected_key = None;
        self.pending_kill = None;
        self.editing_var = None;
        self.filter.clear();
        self.category = VarCategory::All;
        self.sub_tab = 0;
        let (col, asc) = Self::default_sort(kind);
        self.sort_col = col;
        self.sort_asc = asc;
        self.auto_refresh_secs = match kind {
            db::MonitorKind::Processes | db::MonitorKind::Locks => 5,
            _ => 0,
        };
    }

    pub(super) fn switch_scope(&mut self, global: bool) {
        if self.global == global {
            return;
        }
        self.global = global;
        self.data = Load::Loading;
        self.loading = true;
        self.prev_status = None;
        self.curr_status = None;
        self.editing_var = None;
    }

    pub(super) fn active_grid(&self) -> Option<&db::Grid> {
        match &self.data {
            Load::Ready(payload) => {
                if self.sub_tab > 0
                    && let Some((_, sec)) = payload.secondary.get(self.sub_tab - 1)
                {
                    Some(sec)
                } else {
                    Some(&payload.grid)
                }
            }
            _ => None,
        }
    }
}

fn extract_numeric_kv(grid: &db::Grid) -> HashMap<String, f64> {
    let mut map = HashMap::with_capacity(grid.rows.len());
    for row in &grid.rows {
        let Some(k) = row.first().map(db::Cell::text) else {
            continue;
        };
        let Some(v) = row.get(1).map(db::Cell::text) else {
            continue;
        };
        if let Ok(num) = v.parse::<f64>()
            && num.is_finite()
        {
            map.insert(k.to_owned(), num);
        }
    }
    map
}

fn format_uptime(secs: f64) -> String {
    let total = secs.max(0.0) as u64;
    let days = total / 86_400;
    let hours = (total % 86_400) / 3_600;
    let mins = (total % 3_600) / 60;
    let rem = total % 60;
    if days > 0 {
        format!("{days}d {hours}h {mins}m")
    } else if hours > 0 {
        format!("{hours}h {mins}m {rem}s")
    } else if mins > 0 {
        format!("{mins}m {rem}s")
    } else {
        format!("{rem}s")
    }
}

fn format_bytes(bytes: f64) -> String {
    let abs = bytes.abs();
    if abs >= 1_073_741_824.0 {
        format!("{:.2} GB", bytes / 1_073_741_824.0)
    } else if abs >= 1_048_576.0 {
        format!("{:.2} MB", bytes / 1_048_576.0)
    } else if abs >= 1_024.0 {
        format!("{:.1} KB", bytes / 1_024.0)
    } else {
        format!("{:.0} B", bytes)
    }
}

fn format_count(n: f64) -> String {
    if n >= 1_000_000_000.0 {
        format!("{:.2}G", n / 1_000_000_000.0)
    } else if n >= 1_000_000.0 {
        format!("{:.2}M", n / 1_000_000.0)
    } else if n >= 10_000.0 {
        format!("{:.1}K", n / 1_000.0)
    } else {
        format!("{:.0}", n)
    }
}

fn format_delta(delta: f64, dt_secs: f64) -> String {
    if delta.abs() < 1e-9 {
        return String::new();
    }
    let sign = if delta > 0.0 { "+" } else { "" };
    if dt_secs > 0.05 {
        let rate = delta / dt_secs;
        if rate.abs() >= 10.0 {
            format!("{sign}{delta:.0} ({rate:+.1}/s)")
        } else {
            format!("{sign}{delta:.0} ({rate:+.2}/s)")
        }
    } else {
        format!("{sign}{delta:.0}")
    }
}

fn status_delta(monitor: &Monitor, key: &str) -> Option<(f64, f64)> {
    let (curr_t, curr_map) = monitor.curr_status.as_ref()?;
    let (prev_t, prev_map) = monitor.prev_status.as_ref()?;
    let curr = *curr_map.get(key)?;
    let prev = *prev_map.get(key)?;
    let dt = curr_t.saturating_duration_since(*prev_t).as_secs_f64();
    Some((curr - prev, dt))
}

fn refresh_interval_label(secs: u64) -> String {
    if secs == 0 {
        tr("Manual").into()
    } else {
        msg!("Every {secs}s", "每 {secs} 秒")
    }
}

fn col_index(grid: &db::Grid, name: &str, fallback: usize) -> usize {
    grid.columns
        .iter()
        .position(|c| c.eq_ignore_ascii_case(name))
        .unwrap_or(fallback)
}

fn loading(ui: &mut Ui, label: &str) {
    ui.centered_and_justified(|ui| {
        ui.horizontal(|ui| {
            ui.add(Spinner::new().size(16.0).color(palette().accent));
            ui.label(text(label, 13.0, palette().muted));
        });
    });
}

fn cell_text(row: &[db::Cell], idx: usize) -> &str {
    row.get(idx).map_or("", |c| match c {
        db::Cell::Null => "",
        db::Cell::Text(s) | db::Cell::Truncated(s) => s.as_str(),
    })
}

pub(super) fn show(
    ui: &mut Ui,
    tab_id: u64,
    monitor: &mut Monitor,
    profile: Option<&Profile>,
    session: Option<&Session>,
    actions: &mut Vec<Action>,
) {
    let online = session.is_some_and(|s| s.info.is_some());
    let read_only = profile.is_some_and(|p| p.read_only);
    let my_conn_id = session
        .and_then(|s| s.info.as_ref())
        .map(|i| u64::from(i.id));

    // Auto-refresh scheduling with exponential backoff on errors (only when online and not already loading).
    if online && monitor.auto_refresh_secs > 0 && monitor.kind.supports_auto_refresh() {
        let backoff_mult = 1u64
            .checked_shl(monitor.consecutive_errors.min(4))
            .unwrap_or(16);
        let interval = Duration::from_secs(
            monitor
                .auto_refresh_secs
                .saturating_mul(backoff_mult)
                .min(60),
        );
        if let Some(last) = monitor.last_attempt.or(monitor.last_updated) {
            let elapsed = last.elapsed();
            if !monitor.loading && elapsed >= interval {
                monitor.loading = true;
                actions.push(Action::RefreshMonitor(tab_id));
            } else {
                let remaining = interval
                    .saturating_sub(elapsed)
                    .max(Duration::from_millis(200));
                ui.ctx().request_repaint_after(remaining);
            }
        }
    }

    // Header strip: mode switcher + connection pill + refresh + auto-refresh + export.
    let header_resp = frame(palette().canvas, 12, 6).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(5.0, 4.0);
            for kind in db::MonitorKind::ALL {
                let active = monitor.kind == kind;
                let icon = match kind {
                    db::MonitorKind::Processes => Icon::Server,
                    db::MonitorKind::Variables => Icon::Sliders,
                    db::MonitorKind::Status => Icon::Event,
                    db::MonitorKind::Locks => Icon::Shield,
                    db::MonitorKind::SlowSql => Icon::Query,
                    db::MonitorKind::TableHealth => Icon::Table,
                    db::MonitorKind::Replication => Icon::Link,
                };
                let resp = button(
                    ui,
                    Some(icon),
                    tr(kind.label()),
                    if active {
                        ButtonKind::Primary
                    } else {
                        ButtonKind::Ghost
                    },
                );
                if resp.clicked() && !active {
                    monitor.switch_kind(kind);
                    actions.push(Action::RefreshMonitor(tab_id));
                }
            }

            if let Some(profile) = profile {
                ui.separator();
                let env_col = env_color(profile.environment).unwrap_or(palette().accent);
                dot(ui, if online { env_col } else { palette().muted });
                ui.label(text(&profile.name, 12.0, palette().ink));
                if profile.read_only {
                    pill(ui, tr("Read-only"), palette().soft, palette().muted);
                }
            }

            ui.separator();
            if monitor.kind.supports_scope() {
                let scope_changed = ui
                    .horizontal(|ui| {
                        let mut changed = false;
                        if ui.selectable_label(!monitor.global, "SESSION").clicked()
                            && monitor.global
                        {
                            monitor.switch_scope(false);
                            changed = true;
                        }
                        if ui.selectable_label(monitor.global, "GLOBAL").clicked()
                            && !monitor.global
                        {
                            monitor.switch_scope(true);
                            changed = true;
                        }
                        changed
                    })
                    .inner;
                if scope_changed {
                    actions.push(Action::RefreshMonitor(tab_id));
                }
            }

            if monitor.kind.supports_auto_refresh() {
                ui.label(text(tr("Auto-refresh"), 11.5, palette().muted));
                ComboBox::from_id_salt(("monitor_refresh", tab_id))
                    .width(90.0)
                    .selected_text(refresh_interval_label(monitor.auto_refresh_secs))
                    .show_ui(ui, |ui| {
                        for secs in [0u64, 2, 5, 10, 30] {
                            ui.selectable_value(
                                &mut monitor.auto_refresh_secs,
                                secs,
                                refresh_interval_label(secs),
                            );
                        }
                    });
            }

            let refresh_enabled = online && !monitor.loading;
            if ui
                .add_enabled_ui(refresh_enabled, |ui| {
                    button(ui, Some(Icon::Refresh), tr("Refresh"), ButtonKind::Outline)
                })
                .inner
                .clicked()
            {
                monitor.loading = true;
                actions.push(Action::RefreshMonitor(tab_id));
            }
            if button(ui, Some(Icon::Export), tr("Export"), ButtonKind::Outline)
                .on_hover_text(tr("Export table to CSV / Excel / JSON"))
                .clicked()
            {
                actions.push(Action::Export);
            }
            if monitor.loading {
                ui.add(Spinner::new().size(13.0).color(palette().accent));
            } else if let Some(at) = monitor.last_updated {
                let secs = at.elapsed().as_secs();
                let updated = if secs < 2 {
                    tr("Updated just now").into()
                } else {
                    msg!("Updated {secs}s ago", "{secs} 秒前更新")
                };
                ui.label(text(updated, 11.5, palette().muted));
            }
        });
    });
    ui.painter().hline(
        header_resp.response.rect.x_range(),
        header_resp.response.rect.bottom() - 0.5,
        Stroke::new(1.0_f32, palette().border),
    );

    if !online {
        empty(
            ui,
            Icon::Server,
            tr("Connection is offline"),
            tr("Reconnect to this server in the sidebar to inspect live diagnostics."),
        );
        return;
    }

    let profile_id = profile.map(|p| p.id.as_str()).unwrap_or("");
    match monitor.kind {
        db::MonitorKind::Processes => {
            show_processes(ui, tab_id, monitor, read_only, my_conn_id, actions);
        }
        db::MonitorKind::Variables => {
            show_variables(ui, tab_id, monitor, read_only, actions);
        }
        db::MonitorKind::Status => {
            show_status(ui, tab_id, monitor, actions);
        }
        db::MonitorKind::Locks => {
            show_locks(ui, tab_id, monitor, read_only, my_conn_id, actions);
        }
        db::MonitorKind::SlowSql => {
            show_slow_sql(ui, tab_id, profile_id, monitor, actions);
        }
        db::MonitorKind::TableHealth => {
            show_table_health(ui, tab_id, profile_id, monitor, read_only, actions);
        }
        db::MonitorKind::Replication => {
            show_replication(ui, tab_id, monitor);
        }
    }
}

fn show_processes(
    ui: &mut Ui,
    tab_id: u64,
    monitor: &mut Monitor,
    read_only: bool,
    my_conn_id: Option<u64>,
    actions: &mut Vec<Action>,
) {
    let grid = match &monitor.data {
        Load::Loading => {
            loading(ui, tr("Loading active sessions…"));
            return;
        }
        Load::Error(err) => {
            empty(ui, Icon::Server, tr("Could not load active sessions"), err);
            return;
        }
        Load::Ready(payload) => payload.grid.clone(),
    };

    let c_id = col_index(&grid, "Id", 0);
    let c_user = col_index(&grid, "User", 1);
    let c_host = col_index(&grid, "Host", 2);
    let c_db = col_index(&grid, "db", 3);
    let c_cmd = col_index(&grid, "Command", 4);
    let c_time = col_index(&grid, "Time", 5);
    let c_state = col_index(&grid, "State", 6);
    let c_info = col_index(&grid, "Info", 7);

    let total = grid.rows.len();
    let mut active_count = 0usize;
    let mut sleep_count = 0usize;
    let mut max_active_time = 0u64;
    for row in &grid.rows {
        let cmd = cell_text(row, c_cmd);
        if cmd.eq_ignore_ascii_case("Sleep") {
            sleep_count += 1;
        } else {
            active_count += 1;
            if let Ok(t) = cell_text(row, c_time).parse::<u64>() {
                max_active_time = max_active_time.max(t);
            }
        }
    }

    // Summary & filter toolbar.
    frame(palette().surface, 12, 8).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            pill(
                ui,
                &msg!("Total {total}", "总会话 {total}"),
                palette().canvas,
                palette().ink,
            );
            pill(
                ui,
                &msg!("Active {active_count}", "活跃 {active_count}"),
                palette().soft,
                palette().accent,
            );
            pill(
                ui,
                &msg!("Sleep {sleep_count}", "休眠 {sleep_count}"),
                palette().canvas,
                palette().muted,
            );
            if max_active_time > 0 {
                let warn = max_active_time >= 10;
                pill(
                    ui,
                    &msg!("Longest {max_active_time}s", "最长执行 {max_active_time}s"),
                    if warn {
                        palette().error_bg
                    } else {
                        palette().canvas
                    },
                    if warn {
                        palette().error
                    } else {
                        palette().muted
                    },
                );
            }
            ui.separator();
            ui.add(
                TextEdit::singleline(&mut monitor.filter)
                    .hint_text(tr("Filter by user, host, db, state, SQL…"))
                    .desired_width(240.0),
            );
            if !monitor.filter.is_empty()
                && button(ui, Some(Icon::Close), "", ButtonKind::Ghost).clicked()
            {
                monitor.filter.clear();
            }
            ui.checkbox(&mut monitor.hide_sleep, tr("Hide Sleep"));

            // Selected row action buttons.
            let selected_row = monitor
                .selected_key
                .as_deref()
                .and_then(|key| grid.rows.iter().find(|row| cell_text(row, c_id) == key));
            if let Some(row) = selected_row
                && let Ok(pid) = cell_text(row, c_id).parse::<u64>()
            {
                ui.separator();
                let is_self = my_conn_id == Some(pid);
                let can_kill = !read_only && !is_self;
                let make_pending = |query_only: bool| PendingKill {
                    pid,
                    user: cell_text(row, c_user).to_owned(),
                    db: cell_text(row, c_db).to_owned(),
                    info: cell_text(row, c_info).to_owned(),
                    query_only,
                };
                if ui
                    .add_enabled_ui(can_kill, |ui| {
                        button(ui, Some(Icon::Stop), tr("Kill query"), ButtonKind::Outline)
                    })
                    .inner
                    .on_hover_text(if is_self {
                        tr("Cannot terminate current connection")
                    } else if read_only {
                        tr("Disabled on read-only connections")
                    } else {
                        tr("Stop the running query on this thread (KILL QUERY)")
                    })
                    .clicked()
                {
                    monitor.pending_kill = Some(make_pending(true));
                }
                if ui
                    .add_enabled_ui(can_kill, |ui| {
                        button(
                            ui,
                            Some(Icon::Close),
                            tr("Kill session"),
                            ButtonKind::Outline,
                        )
                    })
                    .inner
                    .on_hover_text(if is_self {
                        tr("Cannot terminate current connection")
                    } else if read_only {
                        tr("Disabled on read-only connections")
                    } else {
                        tr("Terminate this MySQL client connection (KILL)")
                    })
                    .clicked()
                {
                    monitor.pending_kill = Some(make_pending(false));
                }
            }
        });

        // Inline kill confirmation bar.
        if let Some(kill) = monitor.pending_kill.clone() {
            ui.add_space(6.0);
            frame(palette().error_bg, 10, 7)
                .corner_radius(6)
                .stroke(Stroke::new(1.0_f32, palette().error.linear_multiply(0.35)))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let cmd = if kill.query_only {
                            format!("KILL QUERY {}", kill.pid)
                        } else {
                            format!("KILL {}", kill.pid)
                        };
                        let who = if kill.db.is_empty() {
                            kill.user.clone()
                        } else {
                            format!("{} / {}", kill.user, kill.db)
                        };
                        let desc = if kill.query_only {
                            msg!(
                                "Stop query on session #{} ({who})? Command: {cmd}",
                                "确认终止会话 #{}（{who}）当前执行的查询？将执行：{cmd}",
                                kill.pid
                            )
                        } else {
                            msg!(
                                "Disconnect session #{} ({who})? Command: {cmd}",
                                "确认强制断开会话 #{}（{who}）的连接？将执行：{cmd}",
                                kill.pid
                            )
                        };
                        ui.label(text(desc, 12.5, palette().error).strong());
                        if !kill.info.is_empty() {
                            let preview: String = kill.info.chars().take(80).collect();
                            ui.label(
                                RichText::new(preview)
                                    .monospace()
                                    .size(11.5)
                                    .color(palette().ink),
                            );
                        }
                        if button(ui, None, tr("Confirm"), ButtonKind::Primary).clicked() {
                            actions.push(Action::KillProcess {
                                tab: tab_id,
                                process_id: kill.pid,
                                query_only: kill.query_only,
                            });
                            monitor.pending_kill = None;
                        }
                        if button(ui, None, tr("Cancel"), ButtonKind::Ghost).clicked() {
                            monitor.pending_kill = None;
                        }
                    });
                });
        }
    });

    // Build filtered + sorted row indices.
    let needle = monitor.filter.trim().to_ascii_lowercase();
    let mut rows: Vec<usize> = (0..grid.rows.len())
        .filter(|&i| {
            let row = &grid.rows[i];
            if monitor.hide_sleep && cell_text(row, c_cmd).eq_ignore_ascii_case("Sleep") {
                return false;
            }
            if needle.is_empty() {
                return true;
            }
            row.iter()
                .any(|c| c.text().to_ascii_lowercase().contains(&needle))
        })
        .collect();

    let sort_col_idx = match monitor.sort_col {
        0 => c_id,
        1 => c_user,
        2 => c_host,
        3 => c_db,
        4 => c_cmd,
        5 => c_time,
        6 => c_state,
        _ => c_info,
    };
    let numeric_sort = matches!(monitor.sort_col, 0 | 5);
    rows.sort_by(|&a, &b| {
        let ta = cell_text(&grid.rows[a], sort_col_idx);
        let tb = cell_text(&grid.rows[b], sort_col_idx);
        let ord = if numeric_sort {
            ta.parse::<i64>()
                .unwrap_or(-1)
                .cmp(&tb.parse::<i64>().unwrap_or(-1))
        } else {
            ta.to_ascii_lowercase().cmp(&tb.to_ascii_lowercase())
        };
        if monitor.sort_asc { ord } else { ord.reverse() }
    });

    let headers: [(&str, f32); 8] = [
        ("ID", 76.0),
        ("User", 104.0),
        ("Host", 148.0),
        ("Database", 110.0),
        ("Command", 96.0),
        ("Time (s)", 74.0),
        ("State", 156.0),
        ("SQL / Info", 380.0),
    ];

    render_monitor_table(
        ui,
        ("monitor processes", tab_id),
        &headers,
        &mut monitor.sort_col,
        &mut monitor.sort_asc,
        rows.len(),
        |ui, row_pos, widths| {
            let row = &grid.rows[rows[row_pos]];
            let id_str = cell_text(row, c_id);
            let pid = id_str.parse::<u64>().ok();
            let is_self = pid.is_some() && pid == my_conn_id;
            let user = cell_text(row, c_user);
            let host = cell_text(row, c_host);
            let db_name = cell_text(row, c_db);
            let cmd = cell_text(row, c_cmd);
            let time_str = cell_text(row, c_time);
            let time_num = time_str.parse::<u64>().unwrap_or(0);
            let state = cell_text(row, c_state);
            let info = cell_text(row, c_info);

            let selected = monitor.selected_key.as_deref() == Some(id_str);
            let id_display = if is_self {
                format!("{id_str} *")
            } else {
                id_str.to_owned()
            };
            let cmd_color = if cmd.eq_ignore_ascii_case("Sleep") {
                palette().muted
            } else if cmd.eq_ignore_ascii_case("Query") || cmd.eq_ignore_ascii_case("Execute") {
                palette().accent
            } else {
                palette().ink
            };
            let time_color = if !cmd.eq_ignore_ascii_case("Sleep") && time_num >= 10 {
                palette().error
            } else if !cmd.eq_ignore_ascii_case("Sleep") && time_num >= 3 {
                rgb(0xB45309)
            } else {
                palette().muted
            };
            let one_line_info = info.replace(['\r', '\n', '\t'], " ");

            let cells: [(&str, Color32, bool); 8] = [
                (&id_display, palette().ink, true),
                (user, palette().ink, false),
                (host, palette().muted, true),
                (db_name, palette().ink, false),
                (cmd, cmd_color, false),
                (time_str, time_color, true),
                (state, palette().muted, false),
                (&one_line_info, palette().ink, true),
            ];
            let resp = draw_table_row(ui, row_pos, widths, &cells, selected);
            if resp.clicked() || resp.secondary_clicked() {
                monitor.selected_key = Some(id_str.to_owned());
            }
            if resp.double_clicked() && !info.is_empty() {
                actions.push(Action::Cell(
                    msg!("Session #{id_str} SQL", "会话 #{id_str} SQL"),
                    info.to_owned(),
                ));
            }
            context_menu(&resp, |ui| {
                if let Some(pid) = pid {
                    let can_kill = !read_only && !is_self;
                    if ui
                        .add_enabled(can_kill, Button::new(tr("Kill query (KILL QUERY)")))
                        .clicked()
                    {
                        monitor.pending_kill = Some(PendingKill {
                            pid,
                            user: user.to_owned(),
                            db: db_name.to_owned(),
                            info: info.to_owned(),
                            query_only: true,
                        });
                        ui.close();
                    }
                    if ui
                        .add_enabled(can_kill, Button::new(tr("Kill session (KILL)")))
                        .clicked()
                    {
                        monitor.pending_kill = Some(PendingKill {
                            pid,
                            user: user.to_owned(),
                            db: db_name.to_owned(),
                            info: info.to_owned(),
                            query_only: false,
                        });
                        ui.close();
                    }
                    ui.separator();
                }
                if ui
                    .add_enabled(!info.is_empty(), Button::new(tr("Inspect full SQL")))
                    .clicked()
                {
                    actions.push(Action::Cell(
                        msg!("Session #{id_str} SQL", "会话 #{id_str} SQL"),
                        info.to_owned(),
                    ));
                    ui.close();
                }
                if ui
                    .add_enabled(!info.is_empty(), Button::new(tr("Copy SQL")))
                    .clicked()
                {
                    ui.ctx().copy_text(info.to_owned());
                    ui.close();
                }
                if ui.button(tr("Copy process ID")).clicked() {
                    ui.ctx().copy_text(id_str.to_owned());
                    ui.close();
                }
            });
        },
    );
}

fn show_variables(
    ui: &mut Ui,
    tab_id: u64,
    monitor: &mut Monitor,
    read_only: bool,
    actions: &mut Vec<Action>,
) {
    let grid = match &monitor.data {
        Load::Loading => {
            loading(ui, tr("Loading server variables…"));
            return;
        }
        Load::Error(err) => {
            empty(
                ui,
                Icon::Sliders,
                tr("Could not load server variables"),
                err,
            );
            return;
        }
        Load::Ready(payload) => payload.grid.clone(),
    };

    let needle = monitor.filter.trim().to_ascii_lowercase();
    let mut rows: Vec<usize> = (0..grid.rows.len())
        .filter(|&i| {
            let name = cell_text(&grid.rows[i], 0);
            let value = cell_text(&grid.rows[i], 1);
            if !monitor.category.matches(name) {
                return false;
            }
            if needle.is_empty() {
                return true;
            }
            name.to_ascii_lowercase().contains(&needle)
                || value.to_ascii_lowercase().contains(&needle)
        })
        .collect();

    rows.sort_by(|&a, &b| {
        let col = monitor.sort_col.min(1);
        let ta = cell_text(&grid.rows[a], col).to_ascii_lowercase();
        let tb = cell_text(&grid.rows[b], col).to_ascii_lowercase();
        let ord = ta.cmp(&tb);
        if monitor.sort_asc { ord } else { ord.reverse() }
    });

    // Filter toolbar + inline variable editor.
    frame(palette().surface, 12, 8).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            pill(
                ui,
                &msg!(
                    "{} / {} variables",
                    "显示 {} / {} 项变量",
                    rows.len(),
                    grid.rows.len()
                ),
                palette().canvas,
                palette().ink,
            );
            ui.add(
                TextEdit::singleline(&mut monitor.filter)
                    .hint_text(tr("Search variable name or value…"))
                    .desired_width(250.0),
            );
            if !monitor.filter.is_empty()
                && button(ui, Some(Icon::Close), "", ButtonKind::Ghost).clicked()
            {
                monitor.filter.clear();
            }
            ComboBox::from_id_salt(("var_category", tab_id))
                .width(136.0)
                .selected_text(tr(monitor.category.label()))
                .show_ui(ui, |ui| {
                    for cat in VarCategory::ALL {
                        ui.selectable_value(&mut monitor.category, cat, tr(cat.label()));
                    }
                });

            if monitor.global
                && let Some(sel) = monitor.selected_key.as_deref()
                && let Some(row) = grid.rows.iter().find(|r| cell_text(r, 0) == sel)
            {
                let cur_val = cell_text(row, 1).to_owned();
                if ui
                    .add_enabled_ui(!read_only, |ui| {
                        button(
                            ui,
                            Some(Icon::Sliders),
                            tr("Edit GLOBAL value…"),
                            ButtonKind::Outline,
                        )
                    })
                    .inner
                    .on_hover_text(if read_only {
                        tr("Disabled on read-only connections")
                    } else {
                        tr("Modify this MySQL GLOBAL variable dynamically (SET GLOBAL)")
                    })
                    .clicked()
                {
                    monitor.editing_var = Some(EditingVar {
                        name: sel.to_owned(),
                        value: cur_val,
                        global: true,
                    });
                }
            } else if !monitor.global {
                ui.label(text(
                    tr("SESSION variables are read-only here (use SET SESSION in a query tab)"),
                    11.5,
                    palette().muted,
                ));
            }
        });

        if let Some(mut edit) = monitor.editing_var.clone() {
            edit.global = true;
            ui.add_space(6.0);
            let mut keep = true;
            frame(palette().canvas, 10, 8)
                .corner_radius(6)
                .stroke(Stroke::new(1.0_f32, palette().accent.linear_multiply(0.45)))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(&edit.name)
                                .monospace()
                                .size(12.5)
                                .strong()
                                .color(palette().ink),
                        );
                        pill(ui, "GLOBAL", palette().soft, palette().accent);
                        ui.add(
                            TextEdit::singleline(&mut edit.value)
                                .font(TextStyle::Monospace)
                                .desired_width(240.0),
                        );
                        if button(ui, None, tr("Apply"), ButtonKind::Primary).clicked() {
                            actions.push(Action::SetServerVariable {
                                tab: tab_id,
                                name: edit.name.clone(),
                                value: edit.value.clone(),
                                global: true,
                            });
                            keep = false;
                        }
                        if button(ui, None, tr("Cancel"), ButtonKind::Ghost).clicked() {
                            keep = false;
                        }
                    });
                    if let Ok(preview) =
                        db::format_set_variable_sql(&edit.name, &edit.value, edit.global)
                    {
                        ui.label(
                            RichText::new(format!("{preview};"))
                                .monospace()
                                .size(11.0)
                                .color(palette().muted),
                        );
                    }
                });
            monitor.editing_var = keep.then_some(edit);
        }
    });

    let headers: [(&str, f32); 2] = [("Variable name", 320.0), ("Value", 480.0)];
    render_monitor_table(
        ui,
        ("monitor variables", tab_id),
        &headers,
        &mut monitor.sort_col,
        &mut monitor.sort_asc,
        rows.len(),
        |ui, row_pos, widths| {
            let row = &grid.rows[rows[row_pos]];
            let name = cell_text(row, 0);
            let val = cell_text(row, 1);
            let selected = monitor.selected_key.as_deref() == Some(name);
            let val_color = if val.eq_ignore_ascii_case("ON") {
                palette().success
            } else if val.eq_ignore_ascii_case("OFF") || val.is_empty() {
                palette().muted
            } else {
                palette().ink
            };
            let cells: [(&str, Color32, bool); 2] =
                [(name, palette().ink, true), (val, val_color, true)];
            let resp = draw_table_row(ui, row_pos, widths, &cells, selected);
            if resp.clicked() || resp.secondary_clicked() {
                monitor.selected_key = Some(name.to_owned());
            }
            if resp.double_clicked() {
                if !read_only {
                    monitor.editing_var = Some(EditingVar {
                        name: name.to_owned(),
                        value: val.to_owned(),
                        global: monitor.global,
                    });
                } else {
                    actions.push(Action::Cell(name.to_owned(), val.to_owned()));
                }
            }
            context_menu(&resp, |ui| {
                if ui
                    .add_enabled(!read_only, Button::new(tr("Edit value…")))
                    .clicked()
                {
                    monitor.editing_var = Some(EditingVar {
                        name: name.to_owned(),
                        value: val.to_owned(),
                        global: monitor.global,
                    });
                    ui.close();
                }
                if ui.button(tr("Inspect full value")).clicked() {
                    actions.push(Action::Cell(name.to_owned(), val.to_owned()));
                    ui.close();
                }
                ui.separator();
                if ui.button(tr("Copy variable name")).clicked() {
                    ui.ctx().copy_text(name.to_owned());
                    ui.close();
                }
                if ui.button(tr("Copy value")).clicked() {
                    ui.ctx().copy_text(val.to_owned());
                    ui.close();
                }
                if let Ok(stmt) = db::format_set_variable_sql(name, val, monitor.global)
                    && ui.button(tr("Copy SET statement")).clicked()
                {
                    ui.ctx().copy_text(format!("{stmt};"));
                    ui.close();
                }
            });
        },
    );
}

fn kpi_card(ui: &mut Ui, title: &str, value: &str, subtitle: &str, accent: Color32) {
    frame(palette().canvas, 11, 8)
        .corner_radius(7)
        .stroke(Stroke::new(1.0_f32, palette().border))
        .show(ui, |ui| {
            ui.set_min_width(138.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(text(title, 11.0, palette().muted));
                ui.label(text(value, 16.5, accent).strong());
                ui.label(text(subtitle, 11.0, palette().muted));
            });
        });
}

fn show_status(ui: &mut Ui, tab_id: u64, monitor: &mut Monitor, actions: &mut Vec<Action>) {
    let grid = match &monitor.data {
        Load::Loading => {
            loading(ui, tr("Loading server status…"));
            return;
        }
        Load::Error(err) => {
            empty(ui, Icon::Event, tr("Could not load server status"), err);
            return;
        }
        Load::Ready(payload) => payload.grid.clone(),
    };

    let kv = monitor
        .curr_status
        .as_ref()
        .map(|(_, m)| m)
        .cloned()
        .unwrap_or_else(|| extract_numeric_kv(&grid));

    let uptime = kv.get("Uptime").copied().unwrap_or(0.0);
    let threads_conn = kv.get("Threads_connected").copied().unwrap_or(0.0);
    let threads_run = kv.get("Threads_running").copied().unwrap_or(0.0);
    let questions = kv
        .get("Questions")
        .or_else(|| kv.get("Queries"))
        .copied()
        .unwrap_or(0.0);
    let slow_queries = kv.get("Slow_queries").copied().unwrap_or(0.0);
    let bytes_in = kv.get("Bytes_received").copied().unwrap_or(0.0);
    let bytes_out = kv.get("Bytes_sent").copied().unwrap_or(0.0);
    let bp_reads = kv.get("Innodb_buffer_pool_reads").copied().unwrap_or(0.0);
    let bp_reqs = kv
        .get("Innodb_buffer_pool_read_requests")
        .copied()
        .unwrap_or(0.0);

    let qps_sub = if let Some((dq, dt)) =
        status_delta(monitor, "Questions").or_else(|| status_delta(monitor, "Queries"))
        && dt > 0.05
    {
        format!("{:.1} QPS (live)", (dq / dt).max(0.0))
    } else if uptime > 0.0 {
        format!("{:.1} QPS (avg)", questions / uptime)
    } else {
        "—".into()
    };

    let net_sub = if let (Some((di, dti)), Some((do_, dto))) = (
        status_delta(monitor, "Bytes_received"),
        status_delta(monitor, "Bytes_sent"),
    ) && dti > 0.05
        && dto > 0.05
    {
        format!(
            "↓{}/s  ↑{}/s",
            format_bytes((di / dti).max(0.0)),
            format_bytes((do_ / dto).max(0.0))
        )
    } else {
        format!("↓{}  ↑{}", format_bytes(bytes_in), format_bytes(bytes_out))
    };

    let bp_hit = if bp_reqs > 0.0 {
        format!(
            "{:.2}%",
            ((1.0 - bp_reads / bp_reqs) * 100.0).clamp(0.0, 100.0)
        )
    } else {
        "—".into()
    };

    // KPI Cards + filter strip.
    frame(palette().surface, 12, 8).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            kpi_card(
                ui,
                tr("Uptime"),
                &format_uptime(uptime),
                if monitor.global { "GLOBAL" } else { "SESSION" },
                palette().ink,
            );
            kpi_card(
                ui,
                tr("Connections"),
                &format!("{threads_conn:.0}"),
                &msg!("{threads_run:.0} running", "{threads_run:.0} 活跃执行"),
                palette().accent,
            );
            kpi_card(
                ui,
                tr("Queries"),
                &format_count(questions),
                &qps_sub,
                palette().ink,
            );
            kpi_card(
                ui,
                tr("Slow queries"),
                &format_count(slow_queries),
                if slow_queries > 0.0 {
                    tr("Check slow log")
                } else {
                    tr("Healthy")
                },
                if slow_queries > 0.0 {
                    rgb(0xB45309)
                } else {
                    palette().success
                },
            );
            kpi_card(
                ui,
                tr("Network I/O"),
                &format_bytes(bytes_in + bytes_out),
                &net_sub,
                palette().ink,
            );
            kpi_card(
                ui,
                tr("InnoDB buffer hit"),
                &bp_hit,
                &msg!("{} disk reads", "磁盘读 {}", format_count(bp_reads)),
                palette().accent,
            );
        });

        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            ui.add(
                TextEdit::singleline(&mut monitor.filter)
                    .hint_text(tr("Filter status metric name or value…"))
                    .desired_width(250.0),
            );
            if !monitor.filter.is_empty()
                && button(ui, Some(Icon::Close), "", ButtonKind::Ghost).clicked()
            {
                monitor.filter.clear();
            }
            ui.checkbox(&mut monitor.only_nonzero, tr("Non-zero only"));
            ui.checkbox(&mut monitor.only_changed, tr("Changed only"));
        });
    });

    let needle = monitor.filter.trim().to_ascii_lowercase();
    let mut rows: Vec<(usize, Option<(f64, f64)>)> = (0..grid.rows.len())
        .filter_map(|i| {
            let name = cell_text(&grid.rows[i], 0);
            let val = cell_text(&grid.rows[i], 1);
            if monitor.only_nonzero && (val == "0" || val == "0.000000" || val.is_empty()) {
                return None;
            }
            let delta = status_delta(monitor, name);
            if monitor.only_changed && !delta.is_some_and(|(d, _)| d.abs() >= 1e-9) {
                return None;
            }
            if !needle.is_empty()
                && !name.to_ascii_lowercase().contains(&needle)
                && !val.to_ascii_lowercase().contains(&needle)
            {
                return None;
            }
            Some((i, delta))
        })
        .collect();

    rows.sort_by(|a, b| {
        let ord = match monitor.sort_col {
            0 => cell_text(&grid.rows[a.0], 0)
                .to_ascii_lowercase()
                .cmp(&cell_text(&grid.rows[b.0], 0).to_ascii_lowercase()),
            1 => {
                let va = cell_text(&grid.rows[a.0], 1);
                let vb = cell_text(&grid.rows[b.0], 1);
                match (va.parse::<f64>(), vb.parse::<f64>()) {
                    (Ok(na), Ok(nb)) => na.total_cmp(&nb),
                    _ => va.cmp(vb),
                }
            }
            _ => {
                let da = a.1.map_or(0.0, |(d, _)| d);
                let db = b.1.map_or(0.0, |(d, _)| d);
                da.total_cmp(&db)
            }
        };
        if monitor.sort_asc { ord } else { ord.reverse() }
    });

    let headers: [(&str, f32); 3] = [
        ("Status metric", 320.0),
        ("Value", 220.0),
        ("Delta / rate", 200.0),
    ];
    render_monitor_table(
        ui,
        ("monitor status", tab_id),
        &headers,
        &mut monitor.sort_col,
        &mut monitor.sort_asc,
        rows.len(),
        |ui, row_pos, widths| {
            let (src_idx, delta) = rows[row_pos];
            let row = &grid.rows[src_idx];
            let name = cell_text(row, 0);
            let val = cell_text(row, 1);
            let delta_text = delta.map(|(d, dt)| format_delta(d, dt)).unwrap_or_default();
            let delta_color = match delta {
                Some((d, _)) if d > 0.0 => palette().accent,
                Some((d, _)) if d < 0.0 => rgb(0xB45309),
                _ => palette().muted,
            };
            let selected = monitor.selected_key.as_deref() == Some(name);
            let cells: [(&str, Color32, bool); 3] = [
                (name, palette().ink, true),
                (val, palette().ink, true),
                (&delta_text, delta_color, true),
            ];
            let resp = draw_table_row(ui, row_pos, widths, &cells, selected);
            if resp.clicked() || resp.secondary_clicked() {
                monitor.selected_key = Some(name.to_owned());
            }
            if resp.double_clicked() {
                actions.push(Action::Cell(name.to_owned(), val.to_owned()));
            }
            context_menu(&resp, |ui| {
                if ui.button(tr("Inspect full value")).clicked() {
                    actions.push(Action::Cell(name.to_owned(), val.to_owned()));
                    ui.close();
                }
                if ui.button(tr("Copy metric name")).clicked() {
                    ui.ctx().copy_text(name.to_owned());
                    ui.close();
                }
                if ui.button(tr("Copy value")).clicked() {
                    ui.ctx().copy_text(val.to_owned());
                    ui.close();
                }
            });
        },
    );
}

fn render_notes_bar(ui: &mut Ui, notes: &[String]) {
    if notes.is_empty() {
        return;
    }
    frame(palette().canvas, 12, 5).show(ui, |ui| {
        for note in notes {
            ui.label(text(note, 11.5, palette().muted));
        }
    });
}

fn show_locks(
    ui: &mut Ui,
    tab_id: u64,
    monitor: &mut Monitor,
    read_only: bool,
    my_conn_id: Option<u64>,
    actions: &mut Vec<Action>,
) {
    let payload = match &monitor.data {
        Load::Loading => {
            loading(ui, tr("Loading lock waits & InnoDB status…"));
            return;
        }
        Load::Error(err) => {
            empty(ui, Icon::Shield, tr("Could not load lock diagnostics"), err);
            return;
        }
        Load::Ready(p) => p.clone(),
    };

    let grid = &payload.grid;
    let c_wpid = col_index(grid, "waiting_pid", 1);
    let c_wsec = col_index(grid, "wait_secs", 3);
    let c_wsql = col_index(grid, "waiting_query", 4);
    let c_bpid = col_index(grid, "blocking_pid", 6);
    let c_bsql = col_index(grid, "blocking_query", 8);
    let c_tbl = col_index(grid, "lock_table", 9);
    let c_idx = col_index(grid, "lock_index", 10);
    let c_mode = col_index(grid, "lock_mode", 12);

    // Build blocking chain graph: blocker_pid -> Vec<(waiter_pid, wait_secs, table, mode, blocker_sql)>
    let mut waiters_set: std::collections::HashSet<u64> = std::collections::HashSet::new();
    let mut blockers_map: std::collections::BTreeMap<u64, Vec<(u64, u64, String, String)>> =
        std::collections::BTreeMap::new();
    let mut blocker_sqls: HashMap<u64, String> = HashMap::new();
    let mut max_wait_secs = 0u64;
    for row in &grid.rows {
        let wp = cell_text(row, c_wpid).parse::<u64>().unwrap_or(0);
        let bp = cell_text(row, c_bpid).parse::<u64>().unwrap_or(0);
        let ws = cell_text(row, c_wsec).parse::<u64>().unwrap_or(0);
        max_wait_secs = max_wait_secs.max(ws);
        if wp > 0 {
            waiters_set.insert(wp);
        }
        if bp > 0 {
            blockers_map.entry(bp).or_default().push((
                wp,
                ws,
                cell_text(row, c_tbl).to_owned(),
                cell_text(row, c_mode).to_owned(),
            ));
            let bsql = cell_text(row, c_bsql);
            if !bsql.is_empty() {
                blocker_sqls.entry(bp).or_insert_with(|| bsql.to_owned());
            }
        }
    }
    let root_blockers: Vec<u64> = blockers_map
        .keys()
        .copied()
        .filter(|pid| !waiters_set.contains(pid))
        .collect();

    // KPI strip
    frame(palette().surface, 12, 8).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(10.0, 8.0);
            kpi_card(
                ui,
                tr("Lock waits"),
                &grid.rows.len().to_string(),
                tr("Active blocked requests"),
                if grid.rows.is_empty() {
                    palette().accent
                } else {
                    palette().error
                },
            );
            kpi_card(
                ui,
                tr("Root blockers"),
                &root_blockers.len().to_string(),
                tr("Sessions holding blocking locks"),
                if root_blockers.is_empty() {
                    palette().muted
                } else {
                    palette().warn
                },
            );
            kpi_card(
                ui,
                tr("Max wait time"),
                &format!("{max_wait_secs}s"),
                tr("Longest blocked wait"),
                if max_wait_secs >= 10 {
                    palette().error
                } else {
                    palette().ink
                },
            );
            kpi_card(
                ui,
                tr("Latest deadlock"),
                if payload.detail_text.is_some() {
                    tr("Recorded")
                } else {
                    tr("None")
                },
                tr("From SHOW ENGINE INNODB STATUS"),
                if payload.detail_text.is_some() {
                    palette().warn
                } else {
                    palette().accent
                },
            );
        });
    });

    // Pending kill confirmation bar
    if let Some(pending) = monitor.pending_kill.clone() {
        frame(palette().error_bg, 12, 7).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                pill(ui, tr("CONFIRM"), palette().error, Color32::WHITE);
                ui.label(text(
                    if pending.query_only {
                        msg!(
                            "Run KILL QUERY {}? (cancels statement, keeps connection)",
                            "确认执行 KILL QUERY {}？（仅中断当前语句，保留连接）",
                            pending.pid
                        )
                    } else {
                        msg!(
                            "Run KILL {}? (terminates blocker session & rolls back its transaction)",
                            "确认执行 KILL {}？（断开阻塞会话并回滚其事务）",
                            pending.pid
                        )
                    },
                    12.5,
                    palette().error,
                ));
                if button(ui, None, tr("Confirm"), ButtonKind::Danger).clicked() {
                    actions.push(Action::KillProcess {
                        tab: tab_id,
                        process_id: pending.pid,
                        query_only: pending.query_only,
                    });
                    monitor.pending_kill = None;
                }
                if button(ui, None, tr("Cancel"), ButtonKind::Outline).clicked() {
                    monitor.pending_kill = None;
                }
            });
        });
    }

    // Visual blocking chain cards when lock waits exist
    if !blockers_map.is_empty() {
        frame(palette().canvas, 12, 8).show(ui, |ui| {
            ui.label(text(tr("Blocking chains"), 12.5, palette().ink).strong());
            ui.add_space(4.0);
            let roots = if root_blockers.is_empty() {
                blockers_map.keys().copied().collect::<Vec<_>>()
            } else {
                root_blockers.clone()
            };
            for root in roots {
                let is_self = my_conn_id == Some(root);
                let bsql = blocker_sqls.get(&root).map(String::as_str).unwrap_or("");
                frame(palette().surface, 10, 6)
                    .corner_radius(6)
                    .stroke(Stroke::new(1.0_f32, palette().border))
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            pill(
                                ui,
                                &format!("ROOT BLOCKER #{root}"),
                                palette().error_bg,
                                palette().error,
                            );
                            if let Some(waiters) = blockers_map.get(&root) {
                                for (wp, ws, tbl, mode) in waiters.iter().take(6) {
                                    ui.label(text("──▶", 12.0, palette().muted));
                                    pill(
                                        ui,
                                        &format!("#{wp} ({ws}s · {mode})"),
                                        palette().warn_bg,
                                        palette().warn,
                                    )
                                    .on_hover_text(tbl);
                                }
                                if waiters.len() > 6 {
                                    ui.label(text(
                                        msg!("+{} more", "+{} 个", waiters.len() - 6),
                                        11.5,
                                        palette().muted,
                                    ));
                                }
                            }
                            if !read_only && !is_self {
                                ui.separator();
                                if button(ui, None, tr("KILL QUERY"), ButtonKind::Outline).clicked()
                                {
                                    monitor.pending_kill = Some(PendingKill {
                                        pid: root,
                                        user: String::new(),
                                        db: String::new(),
                                        info: bsql.to_owned(),
                                        query_only: true,
                                    });
                                }
                                if button(ui, None, tr("KILL blocker"), ButtonKind::Danger)
                                    .clicked()
                                {
                                    monitor.pending_kill = Some(PendingKill {
                                        pid: root,
                                        user: String::new(),
                                        db: String::new(),
                                        info: bsql.to_owned(),
                                        query_only: false,
                                    });
                                }
                            }
                        });
                        if !bsql.is_empty() {
                            ui.label(text(bsql, 11.5, palette().muted).monospace());
                        }
                    });
                ui.add_space(4.0);
            }
        });
    }

    render_notes_bar(ui, &payload.notes);

    // Sub-tab switcher: Lock waits | Active data locks | Latest deadlock
    frame(palette().surface, 12, 4).show(ui, |ui| {
        ui.horizontal(|ui| {
            if ui
                .selectable_label(
                    monitor.sub_tab == 0,
                    msg!("Lock waits ({})", "锁等待 ({})", grid.rows.len()),
                )
                .clicked()
            {
                monitor.sub_tab = 0;
            }
            for (idx, (title, sec_grid)) in payload.secondary.iter().enumerate() {
                if ui
                    .selectable_label(
                        monitor.sub_tab == idx + 1,
                        format!("{} ({})", tr(title), sec_grid.rows.len()),
                    )
                    .clicked()
                {
                    monitor.sub_tab = idx + 1;
                }
            }
            let deadlock_tab = payload.secondary.len() + 1;
            if ui
                .selectable_label(monitor.sub_tab == deadlock_tab, tr("Latest deadlock"))
                .clicked()
            {
                monitor.sub_tab = deadlock_tab;
            }
            ui.separator();
            ui.add(
                TextEdit::singleline(&mut monitor.filter)
                    .hint_text(tr("Filter locks…"))
                    .desired_width(180.0),
            );
        });
    });

    let deadlock_tab = payload.secondary.len() + 1;
    if monitor.sub_tab == deadlock_tab {
        if let Some(dl) = &payload.detail_text {
            frame(palette().surface, 12, 8).show(ui, |ui| {
                ui.horizontal(|ui| {
                    if button(ui, Some(Icon::Copy), tr("Copy deadlock log"), ButtonKind::Outline)
                        .clicked()
                    {
                        ui.ctx().copy_text(dl.clone());
                    }
                    if button(
                        ui,
                        Some(Icon::Sparkles),
                        tr("Analyze deadlock with AI"),
                        ButtonKind::Primary,
                    )
                    .clicked()
                    {
                        let snippet: String = dl.chars().take(6000).collect();
                        actions.push(Action::AskAiPrompt {
                            prompt: format!(
                                "Please analyze this MySQL InnoDB LATEST DETECTED DEADLOCK output, explain why the deadlock occurred, and give concrete SQL/index/transaction ordering fixes:\n\n```text\n{snippet}\n```"
                            ),
                        });
                    }
                });
                ui.add_space(6.0);
                ScrollArea::both()
                    .id_salt(("deadlock_log", tab_id))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let mut ro = dl.as_str();
                        ui.add(
                            TextEdit::multiline(&mut ro)
                                .font(TextStyle::Monospace)
                                .desired_width(ui.available_width().max(640.0)),
                        );
                    });
            });
        } else {
            empty(
                ui,
                Icon::Shield,
                tr("No deadlock detected"),
                tr(
                    "SHOW ENGINE INNODB STATUS does not currently contain a LATEST DETECTED DEADLOCK section.",
                ),
            );
        }
        return;
    }

    if monitor.sub_tab > 0
        && let Some((_, sec)) = payload.secondary.get(monitor.sub_tab - 1)
    {
        render_generic_monitor_grid(ui, (tab_id, "locks_sec", monitor.sub_tab), sec, monitor);
        return;
    }

    // Lock waits main table
    let needle = monitor.filter.trim().to_ascii_lowercase();
    let mut rows: Vec<usize> = (0..grid.rows.len())
        .filter(|&i| {
            if needle.is_empty() {
                return true;
            }
            grid.rows[i]
                .iter()
                .any(|c| c.text().to_ascii_lowercase().contains(&needle))
        })
        .collect();
    rows.sort_by(|&a, &b| {
        let ord = match monitor.sort_col {
            0 => cell_text(&grid.rows[a], c_wpid)
                .parse::<u64>()
                .unwrap_or(0)
                .cmp(&cell_text(&grid.rows[b], c_wpid).parse::<u64>().unwrap_or(0)),
            1 => cell_text(&grid.rows[a], c_bpid)
                .parse::<u64>()
                .unwrap_or(0)
                .cmp(&cell_text(&grid.rows[b], c_bpid).parse::<u64>().unwrap_or(0)),
            2 => cell_text(&grid.rows[a], c_wsec)
                .parse::<u64>()
                .unwrap_or(0)
                .cmp(&cell_text(&grid.rows[b], c_wsec).parse::<u64>().unwrap_or(0)),
            3 => cell_text(&grid.rows[a], c_tbl).cmp(cell_text(&grid.rows[b], c_tbl)),
            4 => cell_text(&grid.rows[a], c_mode).cmp(cell_text(&grid.rows[b], c_mode)),
            _ => cell_text(&grid.rows[a], c_wsql).cmp(cell_text(&grid.rows[b], c_wsql)),
        };
        if monitor.sort_asc { ord } else { ord.reverse() }
    });

    let headers = [
        ("Waiting PID", 92.0),
        ("Blocker PID", 92.0),
        ("Wait (s)", 74.0),
        ("Table / Index", 180.0),
        ("Lock mode", 110.0),
        ("Waiting SQL", 240.0),
        ("Blocking SQL", 240.0),
    ];
    render_monitor_table(
        ui,
        ("locks_waits", tab_id),
        &headers,
        &mut monitor.sort_col,
        &mut monitor.sort_asc,
        rows.len(),
        |ui, pos, widths| {
            let r = &grid.rows[rows[pos]];
            let wpid = cell_text(r, c_wpid);
            let bpid = cell_text(r, c_bpid);
            let wsec = cell_text(r, c_wsec);
            let tbl_idx = {
                let t = cell_text(r, c_tbl);
                let i = cell_text(r, c_idx);
                if i.is_empty() {
                    t.to_owned()
                } else {
                    format!("{t} ({i})")
                }
            };
            let mode = cell_text(r, c_mode);
            let wsql = cell_text(r, c_wsql);
            let bsql = cell_text(r, c_bsql);
            let key = format!("{wpid}->{bpid}");
            let selected = monitor.selected_key.as_deref() == Some(key.as_str());
            let resp = draw_table_row(
                ui,
                pos,
                widths,
                &[
                    (wpid, palette().warn, true),
                    (bpid, palette().error, true),
                    (wsec, palette().ink, true),
                    (&tbl_idx, palette().ink, true),
                    (mode, palette().accent, true),
                    (wsql, palette().ink, true),
                    (bsql, palette().muted, true),
                ],
                selected,
            );
            if resp.clicked() {
                monitor.selected_key = Some(key);
            }
            if let Ok(bp_num) = bpid.parse::<u64>()
                && !read_only
                && my_conn_id != Some(bp_num)
            {
                context_menu(&resp, |ui| {
                    if ui.button(tr("KILL blocking query")).clicked() {
                        monitor.pending_kill = Some(PendingKill {
                            pid: bp_num,
                            user: String::new(),
                            db: String::new(),
                            info: bsql.to_owned(),
                            query_only: true,
                        });
                        ui.close();
                    }
                    if ui.button(tr("KILL blocking session")).clicked() {
                        monitor.pending_kill = Some(PendingKill {
                            pid: bp_num,
                            user: String::new(),
                            db: String::new(),
                            info: bsql.to_owned(),
                            query_only: false,
                        });
                        ui.close();
                    }
                });
            }
        },
    );
}

fn show_slow_sql(
    ui: &mut Ui,
    tab_id: u64,
    profile_id: &str,
    monitor: &mut Monitor,
    actions: &mut Vec<Action>,
) {
    let payload = match &monitor.data {
        Load::Loading => {
            loading(ui, tr("Loading Top / Slow SQL digests…"));
            return;
        }
        Load::Error(err) => {
            empty(ui, Icon::Query, tr("Could not load Slow / Top SQL"), err);
            return;
        }
        Load::Ready(p) => p.clone(),
    };

    render_notes_bar(ui, &payload.notes);
    let grid = &payload.grid;
    let c_schema = col_index(grid, "schema_name", 0);
    let c_cnt = col_index(grid, "exec_count", 1);
    let c_total = col_index(grid, "total_ms", 2);
    let c_avg = col_index(grid, "avg_ms", 3);
    let c_max = col_index(grid, "max_ms", 4);
    let c_exam = col_index(grid, "rows_examined", 5);
    let c_sent = col_index(grid, "rows_sent", 6);
    let c_tmp = col_index(grid, "tmp_disk", 7);
    let c_full = col_index(grid, "full_scans", 8);
    let c_sql = col_index(grid, "digest_sql", 9);

    frame(palette().surface, 12, 6).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            icon(ui, Icon::Search, 13.0, palette().muted);
            ui.add(
                TextEdit::singleline(&mut monitor.filter)
                    .hint_text(tr("Filter SQL digest or schema…"))
                    .desired_width(220.0),
            );
            ui.separator();
            ui.label(text(tr("Sort by:"), 12.0, palette().muted));
            for (col, lbl) in [
                (2usize, tr("Total time")),
                (3, tr("Avg time")),
                (1, tr("Exec count")),
                (5, tr("Rows examined")),
                (6, tr("Full scans")),
            ] {
                if ui
                    .selectable_label(monitor.sort_col == col && !monitor.sort_asc, lbl)
                    .clicked()
                {
                    monitor.sort_col = col;
                    monitor.sort_asc = false;
                }
            }
        });
    });

    let needle = monitor.filter.trim().to_ascii_lowercase();
    let mut rows: Vec<usize> = (0..grid.rows.len())
        .filter(|&i| {
            if needle.is_empty() {
                return true;
            }
            cell_text(&grid.rows[i], c_sql)
                .to_ascii_lowercase()
                .contains(&needle)
                || cell_text(&grid.rows[i], c_schema)
                    .to_ascii_lowercase()
                    .contains(&needle)
        })
        .collect();
    let num = |row: &[db::Cell], c: usize| cell_text(row, c).parse::<f64>().unwrap_or(0.0);
    rows.sort_by(|&a, &b| {
        let ra = &grid.rows[a];
        let rb = &grid.rows[b];
        let ord = match monitor.sort_col {
            0 => cell_text(ra, c_schema).cmp(cell_text(rb, c_schema)),
            1 => num(ra, c_cnt).total_cmp(&num(rb, c_cnt)),
            2 => num(ra, c_total).total_cmp(&num(rb, c_total)),
            3 => num(ra, c_avg).total_cmp(&num(rb, c_avg)),
            4 => num(ra, c_max).total_cmp(&num(rb, c_max)),
            5 => num(ra, c_exam).total_cmp(&num(rb, c_exam)),
            6 => num(ra, c_full).total_cmp(&num(rb, c_full)),
            _ => cell_text(ra, c_sql).cmp(cell_text(rb, c_sql)),
        };
        if monitor.sort_asc { ord } else { ord.reverse() }
    });

    // Selected digest detail drawer at bottom
    let selected_idx = monitor
        .selected_key
        .as_deref()
        .and_then(|k| k.parse::<usize>().ok())
        .filter(|&i| i < grid.rows.len());
    if let Some(row_i) = selected_idx {
        let r = &grid.rows[row_i];
        let sql_text = cell_text(r, c_sql);
        let schema = cell_text(r, c_schema);
        let cnt = cell_text(r, c_cnt);
        let tot = cell_text(r, c_total);
        let avg = cell_text(r, c_avg);
        let exam = cell_text(r, c_exam);
        let sent = cell_text(r, c_sent);
        let tmp = cell_text(r, c_tmp);
        let full = cell_text(r, c_full);

        TopBottomPanel::bottom(Id::new(("slow_sql_detail", tab_id)))
            .exact_height(148.0)
            .frame(frame(palette().canvas, 12, 8))
            .show_inside(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    pill(
                        ui,
                        if schema.is_empty() { "(no schema)" } else { schema },
                        palette().soft,
                        palette().accent,
                    );
                    ui.label(text(
                        msg!(
                            "Exec: {cnt} · Total: {tot} ms · Avg: {avg} ms · Examined: {exam} · Sent: {sent} · Tmp disk: {tmp} · Full scans: {full}",
                            "执行 {cnt} 次 · 总耗时 {tot} ms · 平均 {avg} ms · 扫描 {exam} 行 · 返回 {sent} 行 · 临时磁盘表 {tmp} · 全表扫描 {full}"
                        ),
                        11.5,
                        palette().muted,
                    ));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if button(
                            ui,
                            Some(Icon::Sparkles),
                            tr("Optimize with AI"),
                            ButtonKind::Primary,
                        )
                        .clicked()
                        {
                            actions.push(Action::AskAiPrompt {
                                prompt: format!(
                                    "Optimize this MySQL query from events_statements_summary_by_digest (schema={schema}, exec_count={cnt}, total_ms={tot}, avg_ms={avg}, rows_examined={exam}, rows_sent={sent}, tmp_disk={tmp}, full_scans={full}). Suggest index and SQL rewrites:\n\n```sql\n{sql_text}\n```"
                                ),
                            });
                        }
                        if !profile_id.is_empty()
                            && button(ui, Some(Icon::Play), tr("Visual EXPLAIN"), ButtonKind::Outline)
                                .clicked()
                        {
                            actions.push(Action::ExplainQueryInNewTab {
                                profile: profile_id.to_owned(),
                                schema: (!schema.is_empty()).then(|| schema.to_owned()),
                                sql: sql_text.to_owned(),
                            });
                        }
                        if !profile_id.is_empty()
                            && button(ui, Some(Icon::Open), tr("Open in Query"), ButtonKind::Outline)
                                .clicked()
                        {
                            actions.push(Action::QueryWith(
                                profile_id.to_owned(),
                                sql_text.to_owned(),
                            ));
                        }
                        if button(ui, Some(Icon::Copy), "", ButtonKind::Ghost)
                            .on_hover_text(tr("Copy SQL"))
                            .clicked()
                        {
                            ui.ctx().copy_text(sql_text.to_owned());
                        }
                    });
                });
                ui.add_space(4.0);
                ScrollArea::vertical()
                    .id_salt(("slow_sql_text", tab_id))
                    .show(ui, |ui| {
                        let mut ro = sql_text;
                        ui.add(
                            TextEdit::multiline(&mut ro)
                                .font(TextStyle::Monospace)
                                .desired_width(ui.available_width()),
                        );
                    });
            });
    }

    let headers = [
        ("Schema", 110.0),
        ("Execs", 76.0),
        ("Total ms", 88.0),
        ("Avg ms", 82.0),
        ("Max ms", 82.0),
        ("Rows examined", 108.0),
        ("Full scans", 84.0),
        ("Digest SQL", 360.0),
    ];
    render_monitor_table(
        ui,
        ("slow_sql_table", tab_id),
        &headers,
        &mut monitor.sort_col,
        &mut monitor.sort_asc,
        rows.len(),
        |ui, pos, widths| {
            let src_idx = rows[pos];
            let r = &grid.rows[src_idx];
            let full_n = cell_text(r, c_full).parse::<u64>().unwrap_or(0);
            let avg_ms = cell_text(r, c_avg).parse::<f64>().unwrap_or(0.0);
            let key = src_idx.to_string();
            let selected = monitor.selected_key.as_deref() == Some(key.as_str());
            let resp = draw_table_row(
                ui,
                pos,
                widths,
                &[
                    (cell_text(r, c_schema), palette().muted, true),
                    (cell_text(r, c_cnt), palette().ink, true),
                    (cell_text(r, c_total), palette().accent, true),
                    (
                        cell_text(r, c_avg),
                        if avg_ms >= 500.0 {
                            palette().error
                        } else if avg_ms >= 100.0 {
                            palette().warn
                        } else {
                            palette().ink
                        },
                        true,
                    ),
                    (cell_text(r, c_max), palette().muted, true),
                    (cell_text(r, c_exam), palette().ink, true),
                    (
                        cell_text(r, c_full),
                        if full_n > 0 {
                            palette().warn
                        } else {
                            palette().muted
                        },
                        true,
                    ),
                    (cell_text(r, c_sql), palette().ink, true),
                ],
                selected,
            );
            if resp.clicked() {
                monitor.selected_key = Some(key);
            }
        },
    );
}

fn show_table_health(
    ui: &mut Ui,
    tab_id: u64,
    profile_id: &str,
    monitor: &mut Monitor,
    read_only: bool,
    actions: &mut Vec<Action>,
) {
    let payload = match &monitor.data {
        Load::Loading => {
            loading(ui, tr("Analyzing table storage & index health…"));
            return;
        }
        Load::Error(err) => {
            empty(
                ui,
                Icon::Table,
                tr("Could not load table & index health"),
                err,
            );
            return;
        }
        Load::Ready(p) => p.clone(),
    };

    let grid = &payload.grid;
    let c_schema = col_index(grid, "table_schema", 0);
    let c_table = col_index(grid, "table_name", 1);
    let c_engine = col_index(grid, "engine", 2);
    let c_rows = col_index(grid, "est_rows", 3);
    let c_data = col_index(grid, "data_mb", 4);
    let c_idx = col_index(grid, "index_mb", 5);
    let c_tot = col_index(grid, "total_mb", 6);
    let c_free = col_index(grid, "free_mb", 7);
    let c_frag = col_index(grid, "frag_pct", 8);

    let mut total_data_mb = 0.0_f64;
    let mut total_idx_mb = 0.0_f64;
    let mut total_free_mb = 0.0_f64;
    let mut high_frag = 0usize;
    for row in &grid.rows {
        let d = cell_text(row, c_data).parse::<f64>().unwrap_or(0.0);
        let ix = cell_text(row, c_idx).parse::<f64>().unwrap_or(0.0);
        let fr = cell_text(row, c_free).parse::<f64>().unwrap_or(0.0);
        let fp = cell_text(row, c_frag).parse::<f64>().unwrap_or(0.0);
        total_data_mb += d;
        total_idx_mb += ix;
        total_free_mb += fr;
        if fp >= 20.0 && fr >= 10.0 {
            high_frag += 1;
        }
    }
    let idx_issues: usize = payload.secondary.iter().map(|(_, g)| g.rows.len()).sum();

    frame(palette().surface, 12, 8).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(10.0, 8.0);
            kpi_card(
                ui,
                tr("Total storage"),
                &format!("{:.1} MB", total_data_mb + total_idx_mb),
                &msg!(
                    "Data {:.1} MB · Index {:.1} MB",
                    "数据 {:.1} MB · 索引 {:.1} MB",
                    total_data_mb,
                    total_idx_mb
                ),
                palette().accent,
            );
            kpi_card(
                ui,
                tr("Reclaimable space"),
                &format!("{total_free_mb:.1} MB"),
                &msg!("{high_frag} fragmented tables", "{high_frag} 张高碎片表"),
                if high_frag > 0 {
                    palette().warn
                } else {
                    palette().ink
                },
            );
            kpi_card(
                ui,
                tr("Index findings"),
                &idx_issues.to_string(),
                tr("Unused & redundant indexes"),
                if idx_issues > 0 {
                    palette().warn
                } else {
                    palette().accent
                },
            );
        });
    });

    render_notes_bar(ui, &payload.notes);

    frame(palette().surface, 12, 4).show(ui, |ui| {
        ui.horizontal(|ui| {
            if ui
                .selectable_label(
                    monitor.sub_tab == 0,
                    msg!("Tables ({})", "表空间 ({})", grid.rows.len()),
                )
                .clicked()
            {
                monitor.sub_tab = 0;
                monitor.selected_key = None;
            }
            for (idx, (title, sec)) in payload.secondary.iter().enumerate() {
                if ui
                    .selectable_label(
                        monitor.sub_tab == idx + 1,
                        format!("{} ({})", tr(title), sec.rows.len()),
                    )
                    .clicked()
                {
                    monitor.sub_tab = idx + 1;
                    monitor.selected_key = None;
                }
            }
            ui.separator();
            ui.add(
                TextEdit::singleline(&mut monitor.filter)
                    .hint_text(tr("Filter table or index…"))
                    .desired_width(180.0),
            );
        });
    });

    if monitor.sub_tab > 0
        && let Some((_, sec)) = payload.secondary.get(monitor.sub_tab - 1)
    {
        if let Some(sel_idx) = monitor
            .selected_key
            .as_deref()
            .and_then(|s| s.parse::<usize>().ok())
            .filter(|&i| i < sec.rows.len())
            && let Some(sql_col) = sec
                .columns
                .iter()
                .position(|c| c.eq_ignore_ascii_case("sql_drop_index"))
        {
            let drop_sql = cell_text(&sec.rows[sel_idx], sql_col).to_owned();
            if !drop_sql.is_empty() {
                TopBottomPanel::bottom(Id::new(("idx_advice_bar", tab_id)))
                    .exact_height(44.0)
                    .frame(frame(palette().canvas, 12, 6))
                    .show_inside(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(text(&drop_sql, 12.0, palette().ink).monospace());
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if !profile_id.is_empty()
                                    && button(
                                        ui,
                                        Some(Icon::Open),
                                        tr("Open SQL in Query"),
                                        ButtonKind::Outline,
                                    )
                                    .clicked()
                                {
                                    actions.push(Action::QueryWith(
                                        profile_id.to_owned(),
                                        drop_sql.clone(),
                                    ));
                                }
                                if button(ui, Some(Icon::Copy), tr("Copy SQL"), ButtonKind::Ghost)
                                    .clicked()
                                {
                                    ui.ctx().copy_text(drop_sql.clone());
                                }
                            });
                        });
                    });
            }
        }
        render_generic_monitor_grid(ui, (tab_id, "health_sec", monitor.sub_tab), sec, monitor);
        return;
    }

    // Action bar for selected table (Maintenance: ANALYZE / CHECK / OPTIMIZE / REPAIR)
    if let Some(sel_idx) = monitor
        .selected_key
        .as_deref()
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|&i| i < grid.rows.len())
        && !profile_id.is_empty()
    {
        let r = &grid.rows[sel_idx];
        let sc = cell_text(r, c_schema).to_owned();
        let tb = cell_text(r, c_table).to_owned();
        TopBottomPanel::bottom(Id::new(("table_health_actions", tab_id)))
            .exact_height(42.0)
            .frame(frame(palette().canvas, 12, 6))
            .show_inside(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        text(format!("{sc}.{tb}"), 12.5, palette().ink)
                            .strong()
                            .monospace(),
                    );
                    ui.separator();
                    for op in db::TableMaintenanceOp::ALL {
                        let enabled = !read_only || !op.is_mutating();
                        if ui
                            .add_enabled_ui(enabled, |ui| {
                                button(ui, None, tr(op.label()), ButtonKind::Outline)
                            })
                            .inner
                            .clicked()
                        {
                            actions.push(Action::RunTableMaintenance {
                                profile: profile_id.to_owned(),
                                schema: sc.clone(),
                                table: tb.clone(),
                                op,
                            });
                        }
                    }
                    if button(ui, Some(Icon::Table), tr("Inspect"), ButtonKind::Ghost).clicked() {
                        actions.push(Action::OpenObject(
                            profile_id.to_owned(),
                            db::SchemaObject {
                                schema: sc.clone(),
                                name: tb.clone(),
                                kind: db::ObjectKind::Table,
                            },
                        ));
                    }
                });
            });
    }

    let needle = monitor.filter.trim().to_ascii_lowercase();
    let mut rows: Vec<usize> = (0..grid.rows.len())
        .filter(|&i| {
            if needle.is_empty() {
                return true;
            }
            cell_text(&grid.rows[i], c_schema)
                .to_ascii_lowercase()
                .contains(&needle)
                || cell_text(&grid.rows[i], c_table)
                    .to_ascii_lowercase()
                    .contains(&needle)
        })
        .collect();
    let num = |row: &[db::Cell], c: usize| cell_text(row, c).parse::<f64>().unwrap_or(0.0);
    rows.sort_by(|&a, &b| {
        let ra = &grid.rows[a];
        let rb = &grid.rows[b];
        let ord = match monitor.sort_col {
            0 => cell_text(ra, c_schema).cmp(cell_text(rb, c_schema)),
            1 => cell_text(ra, c_table).cmp(cell_text(rb, c_table)),
            2 => cell_text(ra, c_engine).cmp(cell_text(rb, c_engine)),
            3 => num(ra, c_rows).total_cmp(&num(rb, c_rows)),
            4 => num(ra, c_data).total_cmp(&num(rb, c_data)),
            5 => num(ra, c_idx).total_cmp(&num(rb, c_idx)),
            6 => num(ra, c_tot).total_cmp(&num(rb, c_tot)),
            7 => num(ra, c_free).total_cmp(&num(rb, c_free)),
            _ => num(ra, c_frag).total_cmp(&num(rb, c_frag)),
        };
        if monitor.sort_asc { ord } else { ord.reverse() }
    });

    let headers = [
        ("Schema", 120.0),
        ("Table", 180.0),
        ("Engine", 76.0),
        ("Est. rows", 95.0),
        ("Data MB", 82.0),
        ("Index MB", 82.0),
        ("Total MB", 86.0),
        ("Free MB", 82.0),
        ("Frag %", 76.0),
    ];
    render_monitor_table(
        ui,
        ("table_health", tab_id),
        &headers,
        &mut monitor.sort_col,
        &mut monitor.sort_asc,
        rows.len(),
        |ui, pos, widths| {
            let src_idx = rows[pos];
            let r = &grid.rows[src_idx];
            let frag = cell_text(r, c_frag).parse::<f64>().unwrap_or(0.0);
            let key = src_idx.to_string();
            let selected = monitor.selected_key.as_deref() == Some(key.as_str());
            let frag_s = format!("{}%", cell_text(r, c_frag));
            let resp = draw_table_row(
                ui,
                pos,
                widths,
                &[
                    (cell_text(r, c_schema), palette().muted, true),
                    (cell_text(r, c_table), palette().ink, true),
                    (cell_text(r, c_engine), palette().muted, false),
                    (cell_text(r, c_rows), palette().ink, true),
                    (cell_text(r, c_data), palette().ink, true),
                    (cell_text(r, c_idx), palette().ink, true),
                    (cell_text(r, c_tot), palette().accent, true),
                    (cell_text(r, c_free), palette().muted, true),
                    (
                        &frag_s,
                        if frag >= 30.0 {
                            palette().error
                        } else if frag >= 15.0 {
                            palette().warn
                        } else {
                            palette().muted
                        },
                        true,
                    ),
                ],
                selected,
            );
            if resp.clicked() {
                monitor.selected_key = Some(key);
            }
        },
    );
}

fn show_replication(ui: &mut Ui, tab_id: u64, monitor: &mut Monitor) {
    let payload = match &monitor.data {
        Load::Loading => {
            loading(ui, tr("Loading replication & binary log status…"));
            return;
        }
        Load::Error(err) => {
            empty(ui, Icon::Link, tr("Could not load replication status"), err);
            return;
        }
        Load::Ready(p) => p.clone(),
    };

    let replica = &payload.grid;
    let first_field = |names: &[&str]| -> String {
        let Some(row) = replica.rows.first() else {
            return String::new();
        };
        for name in names {
            if let Some(idx) = replica
                .columns
                .iter()
                .position(|c| c.eq_ignore_ascii_case(name))
            {
                return cell_text(row, idx).to_owned();
            }
        }
        String::new()
    };

    let io_running = first_field(&["Replica_IO_Running", "Slave_IO_Running"]);
    let sql_running = first_field(&["Replica_SQL_Running", "Slave_SQL_Running"]);
    let lag = first_field(&["Seconds_Behind_Source", "Seconds_Behind_Master"]);
    let source_host = first_field(&["Source_Host", "Master_Host"]);
    let binlogs_grid = payload
        .secondary
        .iter()
        .find(|(t, _)| t == "Binary logs")
        .map(|(_, g)| g);
    let binlog_count = binlogs_grid.map_or(0, |g| g.rows.len());
    let binlog_bytes: f64 = binlogs_grid
        .map(|g| {
            let sz_col = col_index(g, "File_size", 1);
            g.rows
                .iter()
                .map(|r| cell_text(r, sz_col).parse::<f64>().unwrap_or(0.0))
                .sum()
        })
        .unwrap_or(0.0);

    frame(palette().surface, 12, 8).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(10.0, 8.0);
            let role_val = if replica.rows.is_empty() {
                tr("Standalone / Primary")
            } else {
                tr("Replica")
            };
            kpi_card(
                ui,
                tr("Replication role"),
                role_val,
                if source_host.is_empty() {
                    tr("No upstream source")
                } else {
                    source_host.as_str()
                },
                palette().accent,
            );
            if !replica.rows.is_empty() {
                let threads_ok = io_running.eq_ignore_ascii_case("Yes")
                    && sql_running.eq_ignore_ascii_case("Yes");
                kpi_card(
                    ui,
                    tr("IO / SQL threads"),
                    &format!("{io_running} / {sql_running}"),
                    tr("Replication worker state"),
                    if threads_ok {
                        palette().accent
                    } else {
                        palette().error
                    },
                );
                let lag_num = lag.parse::<u64>().ok();
                kpi_card(
                    ui,
                    tr("Replication lag"),
                    if lag.is_empty() { "NULL" } else { lag.as_str() },
                    tr("Seconds behind source"),
                    match lag_num {
                        Some(0) => palette().accent,
                        Some(1..=30) => palette().warn,
                        _ => palette().error,
                    },
                );
            }
            kpi_card(
                ui,
                tr("Binary logs"),
                &msg!("{binlog_count} files", "{binlog_count} 个文件"),
                &format_bytes(binlog_bytes),
                palette().ink,
            );
        });
    });

    render_notes_bar(ui, &payload.notes);

    frame(palette().surface, 12, 4).show(ui, |ui| {
        ui.horizontal(|ui| {
            if ui
                .selectable_label(
                    monitor.sub_tab == 0,
                    msg!("Replica status ({})", "复制状态 ({})", replica.rows.len()),
                )
                .clicked()
            {
                monitor.sub_tab = 0;
            }
            for (idx, (title, sec)) in payload.secondary.iter().enumerate() {
                if ui
                    .selectable_label(
                        monitor.sub_tab == idx + 1,
                        format!("{} ({})", tr(title), sec.rows.len()),
                    )
                    .clicked()
                {
                    monitor.sub_tab = idx + 1;
                }
            }
            ui.separator();
            ui.add(
                TextEdit::singleline(&mut monitor.filter)
                    .hint_text(tr("Filter fields or log files…"))
                    .desired_width(180.0),
            );
        });
    });

    if monitor.sub_tab > 0
        && let Some((_, sec)) = payload.secondary.get(monitor.sub_tab - 1)
    {
        render_generic_monitor_grid(ui, (tab_id, "repl_sec", monitor.sub_tab), sec, monitor);
        return;
    }

    if replica.rows.is_empty() {
        empty(
            ui,
            Icon::Link,
            tr("No replica channels configured"),
            tr(
                "Switch to Binary logs or Primary binlog status tabs above to inspect binary logging on this server.",
            ),
        );
        return;
    }

    // Render replica status as vertical Property / Value list for clean readability across channels.
    let needle = monitor.filter.trim().to_ascii_lowercase();
    let mut kv_rows: Vec<(String, String)> = Vec::new();
    for (ch_idx, row) in replica.rows.iter().enumerate() {
        let prefix = if replica.rows.len() > 1 {
            format!("[ch {}] ", ch_idx + 1)
        } else {
            String::new()
        };
        for (col_idx, col_name) in replica.columns.iter().enumerate() {
            let val = cell_text(row, col_idx);
            if !needle.is_empty()
                && !col_name.to_ascii_lowercase().contains(&needle)
                && !val.to_ascii_lowercase().contains(&needle)
            {
                continue;
            }
            kv_rows.push((format!("{prefix}{col_name}"), val.to_owned()));
        }
    }
    let headers = [("Property", 280.0), ("Value", 520.0)];
    render_monitor_table(
        ui,
        ("repl_kv", tab_id),
        &headers,
        &mut monitor.sort_col,
        &mut monitor.sort_asc,
        kv_rows.len(),
        |ui, pos, widths| {
            let (k, v) = &kv_rows[pos];
            let val_color = if k.contains("Last_Error")
                || k.contains("Last_IO_Error")
                || k.contains("Last_SQL_Error")
            {
                if v.is_empty() {
                    palette().muted
                } else {
                    palette().error
                }
            } else {
                palette().ink
            };
            let _ = draw_table_row(
                ui,
                pos,
                widths,
                &[(k, palette().muted, true), (v, val_color, true)],
                false,
            );
        },
    );
}

fn render_generic_monitor_grid(
    ui: &mut Ui,
    id: impl std::hash::Hash,
    grid: &db::Grid,
    monitor: &mut Monitor,
) {
    if grid.columns.is_empty() {
        empty(ui, Icon::Table, tr("No data"), "");
        return;
    }
    let needle = monitor.filter.trim().to_ascii_lowercase();
    let rows: Vec<usize> = (0..grid.rows.len())
        .filter(|&i| {
            if needle.is_empty() {
                return true;
            }
            grid.rows[i]
                .iter()
                .any(|c| c.text().to_ascii_lowercase().contains(&needle))
        })
        .collect();
    let headers: Vec<(&str, f32)> = grid
        .columns
        .iter()
        .map(|c| (c.as_str(), 150.0_f32))
        .collect();
    render_monitor_table(
        ui,
        id,
        &headers,
        &mut monitor.sort_col,
        &mut monitor.sort_asc,
        rows.len(),
        |ui, pos, widths| {
            let src_idx = rows[pos];
            let r = &grid.rows[src_idx];
            let cells: Vec<(&str, Color32, bool)> = (0..grid.columns.len())
                .map(|c| (cell_text(r, c), palette().ink, true))
                .collect();
            let key = src_idx.to_string();
            let selected = monitor.selected_key.as_deref() == Some(key.as_str());
            let resp = draw_table_row(ui, pos, widths, &cells, selected);
            if resp.clicked() {
                monitor.selected_key = Some(key);
            }
        },
    );
}

fn render_monitor_table(
    ui: &mut Ui,
    id: impl std::hash::Hash,
    headers: &[(&str, f32)],
    sort_col: &mut usize,
    sort_asc: &mut bool,
    row_count: usize,
    mut draw_row: impl FnMut(&mut Ui, usize, &[f32]),
) {
    let available = ui.available_width().max(420.0);
    let base_sum: f32 = headers.iter().map(|(_, w)| *w).sum();
    let mut widths: Vec<f32> = headers.iter().map(|(_, w)| *w).collect();
    if let Some(last) = widths.last_mut()
        && available > base_sum
    {
        *last += available - base_sum - 16.0;
    }
    let total_w: f32 = widths.iter().sum::<f32>().max(available);
    let row_h = 27.0;

    ScrollArea::horizontal()
        .id_salt((&id, "hscroll"))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_min_width(total_w);
            ui.spacing_mut().item_spacing.y = 0.0;

            // Sticky column headers (horizontally synced with rows).
            let (hdr_rect, _) = ui.allocate_exact_size(vec2(total_w, 28.0), Sense::hover());
            let painter = ui.painter_at(hdr_rect);
            painter.rect_filled(hdr_rect, 0, palette().canvas);
            painter.hline(
                hdr_rect.x_range(),
                hdr_rect.top() + 0.5,
                Stroke::new(1.0_f32, palette().border),
            );
            painter.hline(
                hdr_rect.x_range(),
                hdr_rect.bottom() - 0.5,
                Stroke::new(1.0_f32, palette().border),
            );

            let mut x = hdr_rect.left();
            for (col_idx, ((label, _), &w)) in headers.iter().zip(&widths).enumerate() {
                let cell_rect =
                    Rect::from_min_size(pos2(x, hdr_rect.top()), vec2(w, hdr_rect.height()));
                let resp = ui.interact(
                    cell_rect.intersect(hdr_rect),
                    ui.id().with(("mon_hdr", col_idx)),
                    Sense::click(),
                );
                if resp.hovered() {
                    painter.rect_filled(cell_rect.intersect(hdr_rect), 0, palette().soft);
                }
                if resp.clicked() {
                    if *sort_col == col_idx {
                        *sort_asc = !*sort_asc;
                    } else {
                        *sort_col = col_idx;
                        *sort_asc = true;
                    }
                }
                let title = if *sort_col == col_idx {
                    format!("{} {}", tr(label), if *sort_asc { "▲" } else { "▼" })
                } else {
                    tr(label).to_owned()
                };
                let clip = cell_rect.shrink2(vec2(8.0, 0.0)).intersect(hdr_rect);
                painter.with_clip_rect(clip).text(
                    pos2(cell_rect.left() + 8.0, cell_rect.center().y),
                    Align2::LEFT_CENTER,
                    title,
                    FontId::proportional(12.0),
                    if *sort_col == col_idx {
                        palette().accent
                    } else {
                        palette().muted
                    },
                );
                if col_idx + 1 < headers.len() {
                    painter.vline(
                        cell_rect.right() - 0.5,
                        hdr_rect.y_range(),
                        Stroke::new(1.0_f32, palette().border),
                    );
                }
                x += w;
            }

            if row_count == 0 {
                empty(
                    ui,
                    Icon::Search,
                    tr("No matching rows"),
                    tr("Try clearing the search filter or changing the active toggle."),
                );
                return;
            }

            ScrollArea::vertical()
                .id_salt((&id, "vscroll"))
                .auto_shrink([false, false])
                .show_rows(ui, row_h, row_count, |ui, range| {
                    ui.set_min_width(total_w);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for idx in range {
                        draw_row(ui, idx, &widths);
                    }
                });
        });
}

fn draw_table_row(
    ui: &mut Ui,
    row_pos: usize,
    widths: &[f32],
    cells: &[(&str, Color32, bool)],
    selected: bool,
) -> Response {
    let total_w: f32 = widths.iter().sum();
    let (rect, resp) = ui.allocate_exact_size(vec2(total_w, 27.0), Sense::click());
    let fill = if selected {
        palette().selection
    } else if resp.hovered() {
        palette().soft
    } else if row_pos % 2 == 1 {
        palette().stripe
    } else {
        palette().surface
    };
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0, fill);
    painter.hline(
        rect.x_range(),
        rect.bottom() - 0.5,
        Stroke::new(1.0_f32, palette().border.linear_multiply(0.5)),
    );

    let mut x = rect.left();
    for (&w, &(val, color, mono)) in widths.iter().zip(cells) {
        let cell_rect = Rect::from_min_size(pos2(x, rect.top()), vec2(w, rect.height()));
        let clip = cell_rect.shrink2(vec2(8.0, 0.0)).intersect(rect);
        let font = if mono {
            FontId::monospace(12.0)
        } else {
            FontId::proportional(12.0)
        };
        painter.with_clip_rect(clip).text(
            pos2(cell_rect.left() + 8.0, cell_rect.center().y),
            Align2::LEFT_CENTER,
            val,
            font,
            color,
        );
        x += w;
    }
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_uptime_bytes_and_deltas_cleanly() {
        assert_eq!(format_uptime(45.0), "45s");
        assert_eq!(format_uptime(3665.0), "1h 1m 5s");
        assert_eq!(format_uptime(90_060.0), "1d 1h 1m");
        assert_eq!(format_bytes(512.0), "512 B");
        assert_eq!(format_bytes(2048.0), "2.0 KB");
        assert_eq!(format_bytes(1_572_864.0), "1.50 MB");
        assert_eq!(format_delta(100.0, 5.0), "+100 (+20.0/s)");
        assert_eq!(format_delta(0.0, 5.0), "");
    }

    #[test]
    fn categorizes_mysql_system_variables() {
        assert!(VarCategory::InnoDb.matches("innodb_buffer_pool_size"));
        assert!(!VarCategory::InnoDb.matches("max_connections"));
        assert!(VarCategory::Connections.matches("max_connections"));
        assert!(VarCategory::Charset.matches("character_set_server"));
        assert!(VarCategory::Timeouts.matches("wait_timeout"));
        assert!(VarCategory::SqlMode.matches("sql_mode"));
        assert!(VarCategory::Logs.matches("slow_query_log"));
    }

    #[test]
    fn format_set_variable_sql_handles_types_and_rejects_injection() {
        assert_eq!(
            db::format_set_variable_sql("max_connections", "500", true).unwrap(),
            "SET GLOBAL `max_connections` = 500"
        );
        assert_eq!(
            db::format_set_variable_sql("slow_query_log", "ON", true).unwrap(),
            "SET GLOBAL `slow_query_log` = ON"
        );
        assert_eq!(
            db::format_set_variable_sql("sql_mode", "STRICT_TRANS_TABLES", false).unwrap(),
            "SET SESSION `sql_mode` = 'STRICT_TRANS_TABLES'"
        );
        assert!(db::format_set_variable_sql("foo; DROP TABLE x", "1", true).is_err());
    }
}
