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
    pub data: Load<db::Grid>,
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
    pub sort_col: usize,
    pub sort_asc: bool,
    pub selected_key: Option<String>,
    pub pending_kill: Option<PendingKill>,
    pub editing_var: Option<EditingVar>,
}

impl Monitor {
    pub(super) fn new(kind: db::MonitorKind) -> Self {
        let (sort_col, sort_asc) = match kind {
            db::MonitorKind::Processes => (5, false), // Time DESC by default
            db::MonitorKind::Variables | db::MonitorKind::Status => (0, true),
        };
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
            auto_refresh_secs: if kind == db::MonitorKind::Processes {
                5
            } else {
                0
            },
            filter: String::new(),
            hide_sleep: false,
            only_nonzero: false,
            only_changed: false,
            category: VarCategory::All,
            sort_col,
            sort_asc,
            selected_key: None,
            pending_kill: None,
            editing_var: None,
        }
    }

    pub(super) fn apply_data(
        &mut self,
        kind: db::MonitorKind,
        global: bool,
        result: Result<db::Grid, db::Failure>,
    ) {
        if kind != self.kind || global != self.global {
            return;
        }
        self.loading = false;
        let now = Instant::now();
        self.last_attempt = Some(now);
        if let Ok(grid) = &result {
            self.last_updated = Some(now);
            self.consecutive_errors = 0;
            if kind == db::MonitorKind::Status {
                let map = extract_numeric_kv(grid);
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
        if kind == db::MonitorKind::Processes {
            self.sort_col = 5;
            self.sort_asc = false;
        } else {
            self.sort_col = 0;
            self.sort_asc = true;
        }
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
            Load::Ready(grid) => Some(grid),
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
    if online && monitor.auto_refresh_secs > 0 && monitor.kind != db::MonitorKind::Variables {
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
    let header_rect = ui.allocate_space(vec2(ui.available_width(), 40.0)).1;
    let painter = ui.painter_at(header_rect);
    painter.rect_filled(header_rect, 0, palette().canvas);
    painter.hline(
        header_rect.x_range(),
        header_rect.bottom() - 0.5,
        Stroke::new(1.0_f32, palette().border),
    );
    let mut header_ui = ui.new_child(
        UiBuilder::new()
            .id_salt(("monitor header", tab_id))
            .max_rect(header_rect.shrink2(vec2(12.0, 4.0)))
            .layout(Layout::left_to_right(Align::Center)),
    );
    header_ui.spacing_mut().item_spacing.x = 6.0;

    for kind in db::MonitorKind::ALL {
        let active = monitor.kind == kind;
        let icon = match kind {
            db::MonitorKind::Processes => Icon::Server,
            db::MonitorKind::Variables => Icon::Sliders,
            db::MonitorKind::Status => Icon::Event,
        };
        let resp = button(
            &mut header_ui,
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
        header_ui.separator();
        let env_col = env_color(profile.environment).unwrap_or(palette().accent);
        dot(
            &mut header_ui,
            if online { env_col } else { palette().muted },
        );
        header_ui.label(text(&profile.name, 12.5, palette().ink));
        if profile.read_only {
            pill(
                &mut header_ui,
                tr("Read-only"),
                palette().soft,
                palette().muted,
            );
        }
    }

    header_ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if button(ui, Some(Icon::Export), tr("Export"), ButtonKind::Outline)
            .on_hover_text(tr("Export table to CSV / Excel / JSON"))
            .clicked()
        {
            actions.push(Action::Export);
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

        if monitor.kind != db::MonitorKind::Variables {
            ComboBox::from_id_salt(("monitor_refresh", tab_id))
                .width(96.0)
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
            ui.label(text(tr("Auto-refresh"), 12.0, palette().muted));
        }

        if monitor.kind != db::MonitorKind::Processes {
            let scope_changed = ui
                .horizontal(|ui| {
                    let mut changed = false;
                    if ui.selectable_label(!monitor.global, "SESSION").clicked() && monitor.global {
                        monitor.switch_scope(false);
                        changed = true;
                    }
                    if ui.selectable_label(monitor.global, "GLOBAL").clicked() && !monitor.global {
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

    if !online {
        empty(
            ui,
            Icon::Server,
            tr("Connection is offline"),
            tr("Reconnect to this server in the sidebar to inspect live diagnostics."),
        );
        return;
    }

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
        Load::Ready(grid) => grid.clone(),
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
        Load::Ready(grid) => grid.clone(),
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
        Load::Ready(grid) => grid.clone(),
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
