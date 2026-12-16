use super::locale::{msg, tr};
use super::{
    Action, App, Content, EditorPane, EditorSplit, History, HistoryStatusFilter, Inspector, Load,
    PinnedResult, Query, ResultViewMode, Session, editor, grid, record_view, style::*,
};
use crate::{
    db,
    preferences::{MaskingSettings, Preferences, Results},
    profiles::{Environment, Profile},
};
use eframe::egui::*;
use std::{
    collections::{HashMap, VecDeque},
    time::Duration,
};

pub fn footer(ctx: &Context, app: &mut App, actions: &mut Vec<Action>) {
    TopBottomPanel::bottom("app status")
        .exact_height(26.0)
        .frame(frame(palette().canvas, 12, 0))
        .show(ctx, |ui| {
            let panel_rect = ui.max_rect();
            ui.painter().hline(
                panel_rect.x_range(),
                panel_rect.top() + 0.5,
                Stroke::new(1.0_f32, palette().border),
            );
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let active_id = app.active;
                let active_tab = app.active_tab();
                let active_profile_id = active_tab.and_then(|tab| tab.profile.clone());
                let profile_env = active_profile_id
                    .as_deref()
                    .and_then(|id| app.get_profile(id))
                    .map(|p| p.environment);
                let session = active_profile_id
                    .as_deref()
                    .and_then(|id| app.sessions.get(id));
                let info = session.and_then(|session| session.info.as_ref());
                let default_schema = active_tab
                    .and_then(|tab| match &tab.content {
                        Content::Query(q) => q.schema.as_deref(),
                        _ => None,
                    })
                    .or_else(|| session.and_then(|s| s.default_schema.as_deref()));
                let dot_color = if info.is_some() {
                    profile_env.and_then(env_color).unwrap_or(palette().accent)
                } else {
                    palette().muted
                };
                dot(ui, dot_color);
                let state = if let Some(info) = info {
                    if let Some(schema) = default_schema {
                        msg!(
                            "MySQL {} · #{} · {}",
                            "MySQL {} · #{} · {}",
                            info.version,
                            info.id,
                            schema
                        )
                    } else {
                        msg!("MySQL {} · #{}", "MySQL {} · #{}", info.version, info.id)
                    }
                } else if session.is_some() {
                    tr("Connecting…").into()
                } else {
                    tr("No active session").into()
                };
                ui.label(text(state, 11.5, palette().muted));

                if let Some(release) = &app.available_update {
                    ui.separator();
                    let label = msg!(
                        "Update {}",
                        "有新版本 {}",
                        release.tag
                    );
                    if pill(ui, &label, palette().soft, palette().accent)
                        .on_hover_text(tr("Click to download and install the update"))
                        .clicked()
                    {
                        actions.push(Action::CheckUpdates);
                    }
                }

                if let Some(job) = &app.lookup
                    && job.tab == active_id
                    && active_profile_id.as_deref() == Some(job.profile.as_str())
                {
                    ui.separator();
                    ui.add(
                        Label::new(text(
                            msg!("Looking up {}…", "正在查找 {}…", job.name),
                            11.5,
                            palette().muted,
                        ))
                        .truncate(),
                    );
                } else if let Some((message, is_error)) = &app.notice {
                    ui.separator();
                    let notice_max = (ui.available_width() * 0.45).max(120.0);
                    ui.allocate_ui(vec2(notice_max, 18.0), |ui| {
                        ui.add(
                            Label::new(text(
                                message.as_str(),
                                11.5,
                                if *is_error {
                                    palette().error
                                } else {
                                    palette().muted
                                },
                            ))
                            .truncate(),
                        )
                        .on_hover_text(message);
                    });
                }

                let syntax_check = app.settings.editor.syntax_check;
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some(tab) = app.tabs.iter_mut().find(|t| t.id == active_id) {
                        match &mut tab.content {
                            Content::Query(query) => {
                                let (line, column) =
                                    editor::with_active_pane(active_id, query, |ed_tab, q| {
                                        editor::cursor_cached(ctx, ed_tab, q)
                                    });
                                ui.label(text(
                                    msg!("Ln {line}, Col {column}", "行 {line}, 列 {column}"),
                                    11.5,
                                    palette().muted,
                                ));
                                ui.separator();
                                if query.dirty {
                                    let tip = query.path.as_ref().map_or_else(
                                        || tr("Scratch query (not saved to disk) · Ctrl+S to save").to_owned(),
                                        |p| msg!("Unsaved changes · {}", "有未保存更改 · {}", p.display()),
                                    );
                                    ui.label(text(tr("Unsaved"), 11.5, palette().warn))
                                        .on_hover_text(tip);
                                } else if let Some(path) = &query.path {
                                    ui.label(text(tr("Saved"), 11.5, palette().accent))
                                        .on_hover_text(path.display().to_string());
                                } else {
                                    ui.label(text(tr("Unsaved draft"), 11.5, palette().muted))
                                        .on_hover_text(tr(
                                            "Scratch query (not saved to disk) · Ctrl+S to save",
                                        ));
                                }
                                let sel_count = query
                                    .selections
                                    .get(&query.selected_output)
                                    .map_or(0, grid::Selection::count);
                                if sel_count > 0 {
                                    let stats = query
                                        .report
                                        .as_ref()
                                        .and_then(|r| r.outputs.get(query.selected_output))
                                        .and_then(|o| match o {
                                            db::Output::Grid(g) => query
                                                .selections
                                                .get(&query.selected_output)
                                                .and_then(|s| s.numeric_stats(g)),
                                            _ => None,
                                        });
                                    ui.separator();
                                    let summary = if let Some(st) = stats {
                                        msg!(
                                            "{sel_count} sel ({} num) · Sum {:.4} · Avg {:.4} · Min {:.4} · Max {:.4}",
                                            "已选 {sel_count} 格 ({} 数值) · 和 {:.4} · 均 {:.4} · 最小 {:.4} · 最大 {:.4}",
                                            st.count,
                                            st.sum,
                                            st.avg,
                                            st.min,
                                            st.max
                                        )
                                        .replace(".0000", "")
                                    } else {
                                        msg!(
                                            "{sel_count} selected · Ctrl+C",
                                            "已选 {sel_count} 格 · Ctrl+C"
                                        )
                                    };
                                    ui.label(text(summary, 11.5, palette().accent));
                                }
                                ui.separator();
                                editor::status(ui, active_id, query, syntax_check);
                            }
                            Content::Object(inspector) => {
                                let sel_count = inspector
                                    .selections
                                    .get(&inspector.kind)
                                    .map_or(0, grid::Selection::count);
                                if sel_count > 0 {
                                    ui.label(text(
                                        msg!(
                                            "{sel_count} selected · Ctrl+C",
                                            "已选 {sel_count} 格 · Ctrl+C"
                                        ),
                                        11.5,
                                        palette().accent,
                                    ));
                                }
                                if let Some(Load::Ready(g)) = inspector.results.get(&inspector.kind)
                                    && inspector.kind != db::Inspection::Definition
                                {
                                    if sel_count > 0 {
                                        ui.separator();
                                    }
                                    ui.label(text(grid::row_summary(g), 11.5, palette().muted));
                                }
                            }
                            Content::Console(console) => {
                                ui.label(text(
                                    msg!(
                                        "CLI · {} commands in history",
                                        "命令行 · 已记录 {} 条历史命令",
                                        console.history.len()
                                    ),
                                    11.5,
                                    palette().muted,
                                ));
                            }
                            Content::Monitor(monitor) => {
                                let count = monitor
                                    .active_grid()
                                    .map_or(0, |grid| grid.rows.len());
                                let label = msg!(
                                    "{} · {count} rows",
                                    "{} · {count} 项",
                                    tr(monitor.kind.label())
                                );
                                ui.label(text(label, 11.5, palette().muted));
                            }
                            Content::Users(users) => {
                                let count = match &users.data {
                                    Load::Ready(s) => s.accounts.len(),
                                    _ => 0,
                                };
                                ui.label(text(
                                    msg!("Users & roles · {count}", "用户与角色 · {count} 项"),
                                    11.5,
                                    palette().muted,
                                ));
                            }
                            Content::SchemaDiff(_) => {
                                ui.label(text(tr("Schema Diff"), 11.5, palette().muted));
                            }
                            Content::ErDiagram(er) => {
                                ui.label(text(
                                    msg!("ER Diagram · {}", "ER 关系图 · {}", er.schema),
                                    11.5,
                                    palette().muted,
                                ));
                            }
                            Content::GlobalSearch(_) => {
                                ui.label(text(tr("Global search"), 11.5, palette().muted));
                            }
                            Content::DataTransfer(_) => {
                                ui.label(text(tr("Data transfer"), 11.5, palette().muted));
                            }
                            Content::DataCompare(_) => {
                                ui.label(text(tr("Data compare"), 11.5, palette().muted));
                            }
                            Content::DataDictionary(_) => {
                                ui.label(text(tr("Data dictionary"), 11.5, palette().muted));
                            }
                            Content::Codegen(_) => {
                                ui.label(text(tr("Code generator"), 11.5, palette().muted));
                            }
                            Content::MockData(_) => {
                                ui.label(text(tr("Mock data"), 11.5, palette().muted));
                            }
                            Content::QueryBuilder(qb) => {
                                ui.label(text(
                                    msg!("Query Builder · {}", "查询构建器 · {}", qb.schema),
                                    11.5,
                                    palette().muted,
                                ));
                            }
                            Content::Scheduler(_) => {
                                ui.label(text(tr("Scheduled tasks"), 11.5, palette().muted));
                            }
                        }
                    }
                });
            });
        });
}

fn masking_applies(settings: &MaskingSettings, profile: Option<&Profile>) -> bool {
    if !settings.enabled || settings.patterns.is_empty() {
        return false;
    }
    if !settings.prod_and_readonly_only {
        return true;
    }
    profile.is_some_and(|p| p.read_only || p.environment == Environment::Production)
}

pub fn show(ctx: &Context, app: &mut App, actions: &mut Vec<Action>) {
    CentralPanel::default()
        .frame(frame(palette().surface, 0, 0))
        .show(ctx, |ui| {
            tabs(ui, app, actions);
            let Some(tab) = app.tabs.iter_mut().find(|tab| tab.id == app.active) else {
                empty(
                    ui,
                    Icon::Query,
                    tr("No open query tabs"),
                    tr("Open a SQL file or create a new query."),
                );
                return;
            };
            let session = tab.profile.as_deref().and_then(|id| app.sessions.get(id));
            let profile = tab
                .profile
                .as_deref()
                .and_then(|id| app.profiles.iter().find(|p| p.id == id));
            let mask_eligible = masking_applies(&app.settings.masking, profile);
            let mask_revealed = app.masking_revealed.contains(&tab.id);
            match &mut tab.content {
                Content::Query(query) => {
                    let focus = app.focus_editor == Some(tab.id);
                    if focus {
                        app.focus_editor = None;
                    }
                    let connections = Connections {
                        profiles: &app.profiles,
                        sessions: &app.sessions,
                        active: tab.profile.as_deref(),
                        settings: &app.settings,
                        snippets: &app.snippets,
                        has_diff_baseline: app.diff_baseline.is_some(),
                        mask_eligible,
                        mask_revealed,
                    };
                    query_view(
                        ui,
                        tab.id,
                        &tab.name,
                        query,
                        connections,
                        &app.history,
                        &mut app.history_filter,
                        &mut app.history_conn_filter,
                        &mut app.history_status_filter,
                        focus,
                        actions,
                    );
                }
                Content::Object(inspector) => {
                    let read_only = profile.is_some_and(|p| p.read_only);
                    inspector_view(
                        ui,
                        tab.id,
                        tab.profile.as_deref(),
                        inspector,
                        session,
                        read_only,
                        mask_eligible,
                        mask_revealed,
                        actions,
                        &app.settings,
                    )
                }
                Content::Console(console) => {
                    super::console::show(
                        ui,
                        tab.id,
                        console,
                        profile,
                        session,
                        actions,
                        &app.settings,
                    );
                }
                Content::Monitor(monitor) => {
                    super::monitor::show(ui, tab.id, monitor, profile, session, actions);
                }
                Content::Users(users) => {
                    super::users::show(ui, tab.id, users, profile, session, actions);
                }
                Content::SchemaDiff(diff) => {
                    super::schema_diff_dialog::show(
                        ui,
                        tab.id,
                        &app.profiles,
                        &app.sessions,
                        diff,
                        actions,
                    );
                }
                Content::ErDiagram(er) => {
                    super::er_diagram::show(ui, tab.id, tab.profile.as_deref(), er, actions);
                }
                Content::GlobalSearch(view) => {
                    super::data_tools_ui::show_global_search(
                        ui,
                        tab.id,
                        &app.profiles,
                        &app.sessions,
                        view,
                        actions,
                    );
                }
                Content::DataTransfer(view) => {
                    super::data_tools_ui::show_data_transfer(
                        ui,
                        tab.id,
                        &app.profiles,
                        &app.sessions,
                        view,
                    );
                }
                Content::DataCompare(view) => {
                    super::data_tools_ui::show_data_compare(
                        ui,
                        tab.id,
                        &app.profiles,
                        &app.sessions,
                        view,
                        actions,
                    );
                }
                Content::DataDictionary(view) => {
                    super::dev_tools_ui::show_data_dictionary(
                        ui,
                        tab.id,
                        &app.profiles,
                        &app.sessions,
                        view,
                    );
                }
                Content::Codegen(view) => {
                    super::dev_tools_ui::show_codegen(
                        ui,
                        tab.id,
                        &app.profiles,
                        &app.sessions,
                        view,
                        actions,
                    );
                }
                Content::MockData(view) => {
                    super::dev_tools_ui::show_mock_data(
                        ui,
                        tab.id,
                        &app.profiles,
                        &app.sessions,
                        view,
                        actions,
                    );
                }
                Content::QueryBuilder(view) => {
                    super::query_builder::show(ui, tab.id, view, actions);
                }
                Content::Scheduler(view) => {
                    let running_ids: std::collections::HashSet<String> =
                        app.running_scheduled_tasks.keys().cloned().collect();
                    super::scheduler_ui::show(
                        ui,
                        tab.id,
                        &app.profiles,
                        &app.sessions,
                        &mut app.scheduled_tasks,
                        &running_ids,
                        view,
                        actions,
                    );
                }
            }
        });
}

#[derive(Clone, Copy, Default)]
struct WorkTabStripState {
    offset_x: f32,
    viewport_w: f32,
    last_active: Option<u64>,
    pending_center_tab: Option<u64>,
    initialized: bool,
}

fn paint_horizontal_fade(
    painter: &Painter,
    x_start: f32,
    width: f32,
    y_range: Rangef,
    left_edge: bool,
) {
    let base = palette().canvas;
    let opaque = Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), 220);
    let clear = Color32::TRANSPARENT;
    let (left_col, right_col) = if left_edge {
        (opaque, clear)
    } else {
        (clear, opaque)
    };
    let mut mesh = epaint::Mesh::default();
    let x0 = x_start;
    let x1 = x_start + width;
    let y0 = y_range.min;
    let y1 = y_range.max;
    mesh.vertices.push(epaint::Vertex {
        pos: pos2(x0, y0),
        uv: epaint::WHITE_UV,
        color: left_col,
    });
    mesh.vertices.push(epaint::Vertex {
        pos: pos2(x1, y0),
        uv: epaint::WHITE_UV,
        color: right_col,
    });
    mesh.vertices.push(epaint::Vertex {
        pos: pos2(x1, y1),
        uv: epaint::WHITE_UV,
        color: right_col,
    });
    mesh.vertices.push(epaint::Vertex {
        pos: pos2(x0, y1),
        uv: epaint::WHITE_UV,
        color: left_col,
    });
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(Shape::mesh(mesh));
}

fn tabs(ui: &mut Ui, app: &App, actions: &mut Vec<Action>) {
    let tab_bar_height = 31.0;
    let (bar_rect, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), tab_bar_height), Sense::hover());
    let painter = ui.painter_at(bar_rect);
    painter.rect_filled(bar_rect, 0, palette().canvas);
    painter.hline(
        bar_rect.x_range(),
        bar_rect.bottom() - 0.5,
        Stroke::new(1.0_f32, palette().border),
    );

    let mut bar_ui = ui.new_child(
        UiBuilder::new()
            .id_salt("tab strip")
            .max_rect(bar_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    bar_ui.set_clip_rect(bar_ui.clip_rect().intersect(bar_rect));
    bar_ui.spacing_mut().item_spacing.x = 0.0;

    struct PreparedTab {
        selected: bool,
        dirty: bool,
        symbol: Icon,
        accent_bar: Color32,
        status_dot_color: Option<Color32>,
        icon_x_off: f32,
        text_x_off: f32,
        galley: std::sync::Arc<Galley>,
        tab_w: f32,
        tooltip: String,
    }

    let prepared: Vec<PreparedTab> = app
        .tabs
        .iter()
        .map(|tab| {
            let selected = tab.id == app.active;
            let (dirty, saved_path) = match &tab.content {
                Content::Query(query) => (query.dirty, query.path.as_deref()),
                _ => (false, None),
            };
            let symbol = match &tab.content {
                Content::Query(_) if saved_path.is_some() => Icon::Save,
                Content::Query(_) => Icon::Query,
                Content::Object(inspector) => object_icon(inspector.object.kind),
                Content::Console(_) => Icon::Terminal,
                Content::Monitor(m) => match m.kind {
                    db::MonitorKind::Processes => Icon::Server,
                    db::MonitorKind::Variables => Icon::Sliders,
                    db::MonitorKind::Status => Icon::Event,
                    db::MonitorKind::Locks => Icon::Shield,
                    db::MonitorKind::SlowSql => Icon::Query,
                    db::MonitorKind::TableHealth => Icon::Table,
                    db::MonitorKind::Replication => Icon::Link,
                },
                Content::Users(_) => Icon::Users,
                Content::SchemaDiff(_) => Icon::Sliders,
                Content::ErDiagram(_) => Icon::Database,
                Content::GlobalSearch(_) => Icon::Search,
                Content::DataTransfer(_) => Icon::Export,
                Content::DataCompare(_) => Icon::Table,
                Content::DataDictionary(_) => Icon::Export,
                Content::Codegen(_) => Icon::Query,
                Content::MockData(_) => Icon::Sparkles,
                Content::QueryBuilder(_) => Icon::Database,
                Content::Scheduler(_) => Icon::Event,
            };
            let profile = tab.profile.as_deref().and_then(|id| app.get_profile(id));
            let online = tab
                .profile
                .as_deref()
                .and_then(|id| app.sessions.get(id))
                .is_some_and(|s| s.info.is_some());
            let env_badge = profile.and_then(|p| env_color(p.environment));
            let accent_bar = env_badge.unwrap_or(palette().accent);
            // Show a left status dot only when meaningful (Prod/Staging/Dev env, offline, or active tx)
            // so default online tabs stay clean without repetitive green dots.
            let has_tx = match &tab.content {
                Content::Query(q) if q.dedicated.is_some() => {
                    q.dedicated.as_ref().is_some_and(|d| d.in_transaction)
                }
                _ => tab
                    .profile
                    .as_deref()
                    .and_then(|id| app.sessions.get(id))
                    .is_some_and(|s| s.in_transaction),
            };
            let status_dot_color: Option<Color32> = if tab.profile.is_some() && !online {
                Some(palette().border)
            } else if has_tx {
                Some(palette().warn)
            } else {
                env_badge
            };
            let has_dot = status_dot_color.is_some();

            let title = &tab.name;
            let display: String = title.chars().take(28).collect();
            let display = if display.len() < title.len() {
                format!("{display}…")
            } else {
                display
            };
            let galley = bar_ui.painter().layout_no_wrap(
                display,
                FontId::proportional(12.5),
                if selected {
                    palette().ink
                } else {
                    palette().muted
                },
            );
            let icon_x_off = if has_dot { 22.0 } else { 15.0 };
            let text_x_off = if has_dot { 33.0 } else { 26.0 };
            let extra_w = text_x_off + 28.0;
            let tab_w = (galley.size().x + extra_w).clamp(92.0, 240.0);

            let save_hint = match (&tab.content, dirty, saved_path) {
                (Content::Query(_), true, Some(p)) => {
                    Some(msg!("Unsaved · {}", "未保存 · {}", p.display()))
                }
                (Content::Query(_), true, None) => Some(tr("Unsaved").to_owned()),
                (Content::Query(_), false, Some(p)) => {
                    Some(msg!("Saved · {}", "已保存 · {}", p.display()))
                }
                (Content::Query(_), false, None) => Some(tr("Unsaved draft").to_owned()),
                _ => None,
            };
            let mut tooltip = match profile {
                Some(p) => {
                    let conn_state = if !online {
                        tr("Offline")
                    } else if has_tx {
                        tr("In transaction")
                    } else {
                        tr("Online")
                    };
                    let env_tag = p.environment.label();
                    if env_tag.is_empty() {
                        format!("{} · {} ({})", tab.name, p.name, conn_state)
                    } else {
                        format!(
                            "{} · {} ({} · {})",
                            tab.name,
                            p.name,
                            tr(env_tag),
                            conn_state
                        )
                    }
                }
                None => tab.name.clone(),
            };
            if let Some(hint) = save_hint {
                tooltip.push('\n');
                tooltip.push_str(&hint);
            }

            PreparedTab {
                selected,
                dirty,
                symbol,
                accent_bar,
                status_dot_color,
                icon_x_off,
                text_x_off,
                galley,
                tab_w,
                tooltip,
            }
        })
        .collect();

    let total_tabs_w: f32 = prepared.iter().map(|t| t.tab_w).sum();
    let plus_w = 30.0;
    let ai_w = 52.0;
    let fixed_right_w = plus_w + ai_w;
    let base_scroll_w = (bar_rect.width() - fixed_right_w).max(80.0);
    let overflows = total_tabs_w > base_scroll_w + 1.0;

    let active_pos = app.tabs.iter().position(|t| t.id == app.active);
    let picker_label = match active_pos {
        Some(i) => format!("{}/{}", i + 1, app.tabs.len()),
        None => format!("{}", app.tabs.len()),
    };
    let picker_w = (measure_text_width(&bar_ui, &picker_label, 11.5) + 22.0).max(40.0);
    let raw_overflow_w = 57.0 + picker_w;
    let show_overflow_controls =
        overflows && (bar_rect.width() - fixed_right_w - raw_overflow_w) >= 80.0;
    let overflow_controls_w = if show_overflow_controls {
        raw_overflow_w
    } else {
        0.0
    };
    let scroll_w = (bar_rect.width() - fixed_right_w - overflow_controls_w).max(80.0);

    let scroll_rect = Rect::from_min_size(bar_rect.min, vec2(scroll_w, tab_bar_height));
    let controls_rect = Rect::from_min_size(
        pos2(scroll_rect.right(), bar_rect.top()),
        vec2(overflow_controls_w, tab_bar_height),
    );
    let right_rect = Rect::from_min_max(pos2(controls_rect.right(), bar_rect.top()), bar_rect.max);

    let state_id = Id::new("work_tab_strip_state");
    let strip_state = ui
        .ctx()
        .data(|d| d.get_temp::<WorkTabStripState>(state_id))
        .unwrap_or_default();

    let viewport_w = if strip_state.viewport_w > 0.0 {
        strip_state.viewport_w
    } else {
        scroll_w
    };
    let max_offset = (total_tabs_w - viewport_w).max(0.0);
    let can_left = overflows && strip_state.offset_x > 1.0;
    let can_right = overflows && strip_state.offset_x < max_offset - 1.0;

    let mut nudge_x = 0.0_f32;
    let mut next_pending_center = strip_state
        .pending_center_tab
        .filter(|id| app.tabs.iter().any(|t| t.id == *id));

    if show_overflow_controls {
        let ctrl_painter = ui.painter_at(controls_rect);
        let div_y = bar_rect.top()..=(bar_rect.bottom() - 1.0);
        ctrl_painter.vline(
            controls_rect.left() + 0.5,
            div_y.clone(),
            Stroke::new(1.0_f32, palette().border),
        );
        ctrl_painter.vline(
            controls_rect.right() - 0.5,
            div_y,
            Stroke::new(1.0_f32, palette().border),
        );

        let mut controls_ui = bar_ui.new_child(
            UiBuilder::new()
                .id_salt("work tab controls")
                .max_rect(controls_rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        controls_ui.set_clip_rect(controls_ui.clip_rect().intersect(controls_rect));
        controls_ui.spacing_mut().item_spacing.x = 0.0;
        controls_ui.add_space(4.0);
        if result_strip_nav_button(&mut controls_ui, true, can_left, tr("Scroll tabs left"))
            .clicked()
        {
            nudge_x += (scroll_w * 0.6).clamp(140.0, 320.0);
        }
        controls_ui.add_space(2.0);
        if result_strip_nav_button(&mut controls_ui, false, can_right, tr("Scroll tabs right"))
            .clicked()
        {
            nudge_x -= (scroll_w * 0.6).clamp(140.0, 320.0);
        }
        controls_ui.add_space(3.0);
        let picker_resp = strip_picker_button(
            &mut controls_ui,
            &picker_label,
            palette().surface,
            tr("All open tabs"),
        );
        popup_menu(&picker_resp, |ui| {
            ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for (tab, prep) in app.tabs.iter().zip(prepared.iter()) {
                    let row_w = ui.available_width().max(180.0);
                    let (row_rect, row_resp) =
                        ui.allocate_exact_size(vec2(row_w, 26.0), Sense::click());
                    let close_rect = Rect::from_center_size(
                        pos2(row_rect.right() - 12.0, row_rect.center().y),
                        vec2(18.0, 18.0),
                    );
                    let pointer = ui.input(|i| i.pointer.hover_pos());
                    let close_hovered =
                        pointer.is_some_and(|p| close_rect.contains(p)) && row_resp.hovered();
                    if ui.is_rect_visible(row_rect) {
                        let p = ui.painter_at(row_rect);
                        if prep.selected {
                            p.rect_filled(row_rect, 4, palette().soft);
                        } else if row_resp.hovered() {
                            p.rect_filled(row_rect, 4, palette().nav_panel);
                        }
                        prep.symbol.paint(
                            &p,
                            pos2(row_rect.left() + 12.0, row_rect.center().y),
                            12.0,
                            if prep.dirty {
                                palette().warn
                            } else if prep.selected {
                                palette().accent
                            } else {
                                palette().muted
                            },
                        );
                        let row_galley = p.layout_no_wrap(
                            tab.name.clone(),
                            FontId::proportional(12.0),
                            if prep.selected || row_resp.hovered() {
                                palette().ink
                            } else {
                                palette().muted
                            },
                        );
                        let text_clip = Rect::from_min_max(
                            pos2(row_rect.left() + 24.0, row_rect.top()),
                            pos2(close_rect.left() - 4.0, row_rect.bottom()),
                        );
                        p.with_clip_rect(text_clip.intersect(ui.clip_rect()))
                            .galley(
                                pos2(
                                    row_rect.left() + 24.0,
                                    row_rect.center().y - row_galley.size().y * 0.5,
                                ),
                                row_galley,
                                if prep.selected || row_resp.hovered() {
                                    palette().ink
                                } else {
                                    palette().muted
                                },
                            );
                        if prep.dirty && !close_hovered {
                            p.circle_filled(close_rect.center(), 3.8, palette().warn);
                        } else if prep.selected || row_resp.hovered() {
                            if close_hovered {
                                p.rect_filled(close_rect, 4, palette().canvas);
                            }
                            Icon::Close.paint(
                                &p,
                                close_rect.center(),
                                9.0,
                                if close_hovered {
                                    palette().ink
                                } else {
                                    palette().muted
                                },
                            );
                        }
                    }
                    let row_resp = row_resp
                        .on_hover_text(prep.tooltip.as_str())
                        .on_hover_cursor(CursorIcon::PointingHand);
                    if row_resp.middle_clicked()
                        || (row_resp.clicked()
                            && row_resp
                                .interact_pointer_pos()
                                .is_some_and(|p| close_rect.contains(p)))
                    {
                        actions.push(Action::Close(tab.id));
                    } else if row_resp.clicked() {
                        actions.push(Action::Activate(tab.id));
                        next_pending_center = Some(tab.id);
                        ui.close();
                    }
                }
            });
        });
    }

    let current_active = active_pos.map(|_| app.active);
    let active_changed = current_active.is_some()
        && (!strip_state.initialized || strip_state.last_active != current_active);

    let wheel_rect = if show_overflow_controls {
        Rect::from_min_max(
            scroll_rect.min,
            pos2(controls_rect.right(), scroll_rect.max.y),
        )
    } else {
        scroll_rect
    };
    let pointer_in_scroll = bar_ui.rect_contains_pointer(scroll_rect);
    let pointer_in_strip =
        overflows && ui.ctx().dragged_id().is_none() && bar_ui.rect_contains_pointer(wheel_rect);

    let mut scroll_ui = bar_ui.new_child(
        UiBuilder::new()
            .id_salt("work tab scroll box")
            .max_rect(scroll_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    scroll_ui.set_clip_rect(scroll_ui.clip_rect().intersect(scroll_rect));

    let mut centered_now = false;
    let scroll_out = ScrollArea::horizontal()
        .id_salt("work tabs")
        .scroll_bar_visibility(scroll_area::ScrollBarVisibility::AlwaysHidden)
        .auto_shrink([false, false])
        .animated(false)
        .show(&mut scroll_ui, |ui| {
            if pointer_in_strip {
                let wheel = ui.input(|i| i.smooth_scroll_delta);
                let delta_x = if wheel.y != 0.0 && wheel.y.abs() > wheel.x.abs() {
                    wheel.y
                } else if wheel.x != 0.0 && !pointer_in_scroll {
                    wheel.x
                } else {
                    0.0
                };
                if delta_x != 0.0 {
                    ui.ctx().input_mut(|i| {
                        i.smooth_scroll_delta.x = 0.0;
                        i.smooth_scroll_delta.y = 0.0;
                    });
                    ui.scroll_with_delta_animation(
                        vec2(delta_x, 0.0),
                        eframe::egui::style::ScrollAnimation::none(),
                    );
                }
            }
            if nudge_x != 0.0 {
                ui.scroll_with_delta_animation(
                    vec2(nudge_x, 0.0),
                    eframe::egui::style::ScrollAnimation::none(),
                );
            }
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for (idx, (tab, prep)) in app.tabs.iter().zip(prepared).enumerate() {
                    ui.push_id(tab.id, |ui| {
                        let (rect, resp) = ui
                            .allocate_exact_size(vec2(prep.tab_w, tab_bar_height), Sense::click());
                        let close_rect = Rect::from_center_size(
                            pos2(rect.right() - 14.0, rect.center().y),
                            vec2(18.0, 18.0),
                        );
                        let pointer = ui.input(|i| i.pointer.hover_pos());
                        let close_hovered =
                            pointer.is_some_and(|p| close_rect.contains(p)) && resp.hovered();

                        if ui.is_rect_visible(rect) {
                            let p = ui.painter_at(rect);
                            if prep.selected {
                                p.rect_filled(rect, 0, palette().surface);
                                p.rect_filled(
                                    Rect::from_min_size(rect.min, vec2(rect.width(), 2.0)),
                                    0,
                                    prep.accent_bar,
                                );
                            } else if resp.hovered() {
                                p.rect_filled(rect.shrink2(vec2(0.0, 1.0)), 0, palette().nav_panel);
                            }
                            p.vline(
                                rect.right() - 0.5,
                                rect.y_range(),
                                Stroke::new(1.0_f32, palette().border),
                            );
                            if !prep.selected {
                                p.hline(
                                    rect.x_range(),
                                    rect.bottom() - 0.5,
                                    Stroke::new(1.0_f32, palette().border),
                                );
                            }
                            if let Some(dot_col) = prep.status_dot_color {
                                p.circle_filled(
                                    pos2(rect.left() + 10.0, rect.center().y),
                                    2.8,
                                    dot_col,
                                );
                            }
                            prep.symbol.paint(
                                &p,
                                pos2(rect.left() + prep.icon_x_off, rect.center().y),
                                12.5,
                                if prep.dirty {
                                    palette().warn
                                } else if prep.selected {
                                    palette().accent
                                } else {
                                    palette().muted
                                },
                            );
                            let text_clip = Rect::from_min_max(
                                pos2(rect.left() + prep.text_x_off, rect.top()),
                                pos2(close_rect.left() - 2.0, rect.bottom()),
                            );
                            p.with_clip_rect(text_clip.intersect(ui.clip_rect()))
                                .galley(
                                    pos2(
                                        rect.left() + prep.text_x_off,
                                        rect.center().y - prep.galley.size().y * 0.5,
                                    ),
                                    prep.galley,
                                    if prep.selected {
                                        palette().ink
                                    } else {
                                        palette().muted
                                    },
                                );
                            if prep.dirty && !close_hovered {
                                p.circle_filled(close_rect.center(), 4.0, palette().warn);
                            } else if prep.selected || resp.hovered() {
                                if close_hovered {
                                    p.rect_filled(close_rect, 4, palette().soft);
                                }
                                Icon::Close.paint(
                                    &p,
                                    close_rect.center(),
                                    9.5,
                                    if close_hovered {
                                        palette().ink
                                    } else {
                                        palette().muted
                                    },
                                );
                            }
                        }

                        let resp = resp
                            .on_hover_text(prep.tooltip)
                            .on_hover_cursor(CursorIcon::PointingHand);
                        let close_clicked = resp.middle_clicked()
                            || (resp.clicked()
                                && resp
                                    .interact_pointer_pos()
                                    .is_some_and(|p| close_rect.contains(p)));
                        if close_clicked {
                            actions.push(Action::Close(tab.id));
                        } else if resp.clicked() {
                            actions.push(Action::Activate(tab.id));
                            ui.scroll_to_rect_animation(
                                rect,
                                None,
                                eframe::egui::style::ScrollAnimation::none(),
                            );
                        } else if next_pending_center == Some(tab.id) {
                            ui.scroll_to_rect_animation(
                                rect,
                                Some(Align::Center),
                                eframe::egui::style::ScrollAnimation::none(),
                            );
                            centered_now = true;
                        } else if prep.selected && active_changed {
                            ui.scroll_to_rect_animation(
                                rect,
                                None,
                                eframe::egui::style::ScrollAnimation::none(),
                            );
                        }
                        let is_query = matches!(tab.content, Content::Query(_));
                        let has_others = app.tabs.len() > 1;
                        let has_right = idx + 1 < app.tabs.len();
                        context_menu(&resp, |ui| {
                            if ui.button(tr("New query")).clicked() {
                                actions.push(Action::NewQuery);
                                ui.close();
                            }
                            if is_query && ui.button(tr("Duplicate tab")).clicked() {
                                actions.push(Action::DuplicateTab(tab.id));
                                ui.close();
                            }
                            ui.separator();
                            if ui.button(tr("Close tab")).clicked() {
                                actions.push(Action::Close(tab.id));
                                ui.close();
                            }
                            if ui
                                .add_enabled(has_others, Button::new(tr("Close other tabs")))
                                .clicked()
                            {
                                actions.push(Action::CloseOtherTabs(tab.id));
                                ui.close();
                            }
                            if ui
                                .add_enabled(has_right, Button::new(tr("Close tabs to the right")))
                                .clicked()
                            {
                                actions.push(Action::CloseTabsRight(tab.id));
                                ui.close();
                            }
                            if ui.button(tr("Close all tabs")).clicked() {
                                actions.push(Action::CloseAllTabs);
                                ui.close();
                            }
                        });
                    });
                }
            });
        });

    let actual_offset_x = scroll_out.state.offset.x;
    let actual_viewport_w = scroll_out.inner_rect.width();
    let actual_max_offset = (total_tabs_w - actual_viewport_w).max(0.0);
    let actual_can_left = overflows && actual_offset_x > 1.0;
    let actual_can_right = overflows && actual_offset_x < actual_max_offset - 1.0;
    if actual_can_left || actual_can_right {
        let fade_painter = ui.painter_at(scroll_rect);
        let fade_y = Rangef::new(scroll_rect.top(), scroll_rect.bottom() - 1.0);
        let fade_w = 14.0_f32;
        if actual_can_left {
            paint_horizontal_fade(&fade_painter, scroll_rect.left(), fade_w, fade_y, true);
        }
        if actual_can_right {
            paint_horizontal_fade(
                &fade_painter,
                scroll_rect.right() - fade_w,
                fade_w,
                fade_y,
                false,
            );
        }
    }
    if actual_can_left != can_left || actual_can_right != can_right {
        ui.ctx().request_repaint();
    }
    ui.ctx().data_mut(|d| {
        d.insert_temp(
            state_id,
            WorkTabStripState {
                offset_x: actual_offset_x,
                viewport_w: actual_viewport_w,
                last_active: current_active,
                pending_center_tab: if centered_now {
                    None
                } else {
                    next_pending_center
                },
                initialized: true,
            },
        );
    });

    let mut right_ui = bar_ui.new_child(
        UiBuilder::new()
            .id_salt("tab strip right")
            .max_rect(right_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    right_ui.set_clip_rect(right_ui.clip_rect().intersect(right_rect));
    right_ui.spacing_mut().item_spacing.x = 0.0;

    let (plus_rect, plus_resp) =
        right_ui.allocate_exact_size(vec2(plus_w, tab_bar_height), Sense::click());
    if right_ui.is_rect_visible(plus_rect) {
        let p = right_ui.painter_at(plus_rect);
        if plus_resp.hovered() {
            p.rect_filled(plus_rect.shrink(3.0), 4, palette().soft);
        }
        Icon::Plus.paint(
            &p,
            plus_rect.center(),
            12.0,
            if plus_resp.hovered() {
                palette().accent
            } else {
                palette().muted
            },
        );
    }
    if plus_resp
        .on_hover_text(tr("New query (Ctrl+T)"))
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
    {
        actions.push(Action::NewQuery);
    }

    let (ai_rect, ai_resp) =
        right_ui.allocate_exact_size(vec2(ai_w, tab_bar_height), Sense::click());
    if right_ui.is_rect_visible(ai_rect) {
        let p = right_ui.painter_at(ai_rect);
        let active = app.settings.ai_panel;
        if active {
            p.rect_filled(ai_rect.shrink(3.0), 4, palette().soft);
        } else if ai_resp.hovered() {
            p.rect_filled(ai_rect.shrink(3.0), 4, palette().nav_panel);
        }
        let fg = if active || ai_resp.hovered() {
            palette().accent
        } else {
            palette().muted
        };
        Icon::Sparkles.paint(
            &p,
            pos2(ai_rect.left() + 15.0, ai_rect.center().y),
            12.5,
            fg,
        );
        p.text(
            pos2(ai_rect.left() + 26.0, ai_rect.center().y),
            Align2::LEFT_CENTER,
            "AI",
            FontId::proportional(11.5),
            fg,
        );
    }
    if ai_resp
        .on_hover_text(if app.settings.ai_panel {
            tr("Hide AI assistant (Ctrl+Shift+A)")
        } else {
            tr("Show AI assistant (Ctrl+Shift+A)")
        })
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
    {
        actions.push(Action::View(super::menu::View::AiPanel));
    }
}

struct Connections<'a> {
    profiles: &'a [Profile],
    sessions: &'a HashMap<String, Session>,
    active: Option<&'a str>,
    settings: &'a Preferences,
    snippets: &'a [crate::snippets::SavedSnippet],
    has_diff_baseline: bool,
    mask_eligible: bool,
    mask_revealed: bool,
}

#[allow(clippy::too_many_arguments)]
fn query_view(
    ui: &mut Ui,
    tab: u64,
    tab_name: &str,
    query: &mut Query,
    connections: Connections<'_>,
    history: &VecDeque<History>,
    history_filter: &mut String,
    history_conn_filter: &mut String,
    history_status_filter: &mut HistoryStatusFilter,
    focus: bool,
    actions: &mut Vec<Action>,
) {
    query.explain.poll();
    let session = connections
        .active
        .and_then(|id| connections.sessions.get(id));
    let shared_info = session.and_then(|session| session.info.as_ref());
    let dedicated_active = query.dedicated.is_some();
    let info = if let Some(ded) = &query.dedicated {
        ded.info.clone()
    } else {
        shared_info.cloned()
    };
    let running = if let Some(ded) = &query.dedicated {
        ded.running.then_some(tab)
    } else {
        session.and_then(|s| s.running)
    };
    let cancelling = if dedicated_active {
        false
    } else {
        session.is_some_and(|s| s.cancelling)
    };
    let in_tx = if let Some(ded) = &query.dedicated {
        ded.in_transaction
    } else {
        session.is_some_and(|s| s.in_transaction)
    };
    let ctx = ui.ctx().clone();
    if connections.settings.editor.syntax_check {
        query.assist.poll(&ctx, &query.sql);
        if query.split_mode != EditorSplit::None
            && let Some(sec_assist) = &mut query.secondary_assist
        {
            sec_assist.poll(&ctx, &query.secondary_sql);
        }
    }
    let (active_sql_non_empty, active_is_large_readonly) =
        if query.split_mode != EditorSplit::None && query.active_pane == EditorPane::Secondary {
            (
                query.secondary_sql.chars().any(|c| !c.is_whitespace()),
                query
                    .secondary_assist
                    .as_deref()
                    .is_some_and(editor::Assist::is_large_readonly),
            )
        } else {
            (
                query.sql.chars().any(|c| !c.is_whitespace()),
                query.assist.is_large_readonly(),
            )
        };
    let connecting = !dedicated_active && session.is_some() && shared_info.is_none();
    let has_saved_profile = connections
        .active
        .is_some_and(|id| connections.profiles.iter().any(|p| p.id == id));
    let can_auto_connect = !dedicated_active && session.is_none() && has_saved_profile;
    let possible = (info.is_some() || can_auto_connect)
        && running.is_none()
        && !cancelling
        && !connecting
        && active_sql_non_empty;

    let toolbar_resp = frame(palette().surface, 10, 4).show(ui, |ui| {
        ui.horizontal(|ui| {
            let run = ui
                .add_enabled_ui(possible, |ui| {
                    button(ui, Some(Icon::Play), tr("Run"), ButtonKind::Primary)
                })
                .inner;
            if run
                .on_hover_text(if can_auto_connect {
                    tr("Ctrl+Enter · Connect and run selection or statement at cursor")
                } else {
                    tr("Ctrl+Enter · Run selection or statement at cursor")
                })
                .clicked()
            {
                actions.push(Action::Run);
            }
            if ui
                .add_enabled_ui(possible, |ui| {
                    button(ui, None, tr("Run all"), ButtonKind::Outline)
                })
                .inner
                .on_hover_text(if can_auto_connect {
                    tr("Ctrl+Shift+Enter · Connect and run entire tab")
                } else {
                    tr("Ctrl+Shift+Enter · Run entire tab")
                })
                .clicked()
            {
                actions.push(Action::RunAll);
            }
            if ui
                .add_enabled_ui(possible, |ui| {
                    button(ui, None, tr("Plan"), ButtonKind::Ghost)
                })
                .inner
                .on_hover_text(if can_auto_connect {
                    tr("Connect and run Visual EXPLAIN (FORMAT=JSON & ANALYZE)")
                } else {
                    tr("Visual EXPLAIN (FORMAT=JSON & ANALYZE) with AI optimization")
                })
                .clicked()
            {
                actions.push(Action::VisualExplain {
                    tab,
                    analyze: false,
                });
            }
            if connecting {
                ui.spinner();
                ui.label(text(tr("Connecting…"), 12.0, palette().muted));
            }
            if (running.is_some() || cancelling)
                && !dedicated_active
                && let Some(id) = connections.active
            {
                let stop = ui
                    .add_enabled_ui(
                        !cancelling && info.as_ref().is_some_and(db::SessionInfo::can_cancel),
                        |ui| {
                            button(
                                ui,
                                Some(Icon::Stop),
                                if cancelling {
                                    tr("Cancelling…")
                                } else {
                                    tr("Cancel query")
                                },
                                ButtonKind::Outline,
                            )
                        },
                    )
                    .inner;
                if stop
                    .on_hover_text(if info.as_ref().is_some_and(db::SessionInfo::can_cancel) {
                        tr("Cancel the running SQL statement")
                    } else {
                        tr("This server does not expose session attributes to this account")
                    })
                    .clicked()
                {
                    actions.push(Action::Cancel(id.into()));
                }
            }
            if let Some(id) = connections.active
                && in_tx
            {
                ui.separator();
                pill(ui, "TX", palette().warn_bg, palette().warn)
                    .on_hover_text(tr("Uncommitted transaction open on this session"));
                if ui
                    .add_enabled_ui(running.is_none() && !cancelling, |ui| {
                        button(ui, None, tr("Commit"), ButtonKind::Outline)
                    })
                    .inner
                    .clicked()
                {
                    actions.push(Action::Commit(id.into()));
                }
                if ui
                    .add_enabled_ui(running.is_none() && !cancelling, |ui| {
                        button(ui, None, tr("Rollback"), ButtonKind::Ghost)
                    })
                    .inner
                    .clicked()
                {
                    actions.push(Action::Rollback(id.into()));
                }
            }
            ui.separator();
            let edit_enabled = !active_is_large_readonly;
            if ui
                .add_enabled_ui(edit_enabled, |ui| {
                    button(ui, Some(Icon::Format), tr("Format"), ButtonKind::Ghost)
                })
                .inner
                .on_hover_text(if edit_enabled {
                    tr("Ctrl+Shift+F · Format selection or entire tab")
                } else {
                    tr("Read-only large script viewer: switch to edit mode first.")
                })
                .clicked()
            {
                editor::with_active_pane(tab, query, |ed_tab, q| {
                    editor::format(&ctx, ed_tab, q, &connections.settings.editor);
                });
            }
            if ui
                .add_enabled_ui(edit_enabled, |ui| {
                    button(ui, Some(Icon::Uppercase), "", ButtonKind::Ghost)
                })
                .inner
                .on_hover_text(if edit_enabled {
                    tr("Ctrl+Shift+U · Convert selection or word to UPPERCASE")
                } else {
                    tr("Read-only large script viewer: switch to edit mode first.")
                })
                .clicked()
            {
                editor::with_active_pane(tab, query, |ed_tab, q| {
                    editor::transform_case(&ctx, ed_tab, q, true);
                });
            }
            if ui
                .add_enabled_ui(edit_enabled, |ui| {
                    button(ui, Some(Icon::Lowercase), "", ButtonKind::Ghost)
                })
                .inner
                .on_hover_text(if edit_enabled {
                    tr("Ctrl+Shift+L · Convert selection or word to lowercase")
                } else {
                    tr("Read-only large script viewer: switch to edit mode first.")
                })
                .clicked()
            {
                editor::with_active_pane(tab, query, |ed_tab, q| {
                    editor::transform_case(&ctx, ed_tab, q, false);
                });
            }
            let save_kind = if query.dirty {
                ButtonKind::Outline
            } else {
                ButtonKind::Ghost
            };
            let save_tip = if query.dirty {
                query.path.as_ref().map_or_else(
                    || tr("Unsaved changes · Ctrl+S to save").to_owned(),
                    |p| {
                        msg!(
                            "Unsaved changes · Ctrl+S to save ({})",
                            "有未保存更改 · Ctrl+S 保存 ({})",
                            p.display()
                        )
                    },
                )
            } else if let Some(path) = &query.path {
                msg!(
                    "Saved · Ctrl+S ({})",
                    "已保存 · Ctrl+S ({})",
                    path.display()
                )
            } else {
                tr("Scratch query (not saved to disk) · Ctrl+S to save").to_owned()
            };
            if button(ui, Some(Icon::Save), tr("Save SQL"), save_kind)
                .on_hover_text(&save_tip)
                .clicked()
            {
                actions.push(Action::SaveFile(false));
            }
            if query.dirty {
                if pill(ui, tr("Unsaved"), palette().warn_bg, palette().warn)
                    .on_hover_text(&save_tip)
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    actions.push(Action::SaveFile(false));
                }
            } else if query.path.is_some() {
                pill(ui, tr("Saved"), palette().soft, palette().accent).on_hover_text(&save_tip);
            } else if pill(ui, tr("Draft"), palette().canvas, palette().muted)
                .on_hover_text(&save_tip)
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                actions.push(Action::SaveFile(false));
            }
            if button(ui, Some(Icon::Search), "", ButtonKind::Ghost)
                .on_hover_text(tr("Find & replace (Ctrl+F / Ctrl+H)"))
                .clicked()
            {
                actions.push(Action::Find);
            }
            if ui
                .add_enabled_ui(edit_enabled, |ui| {
                    button(
                        ui,
                        Some(Icon::Sparkles),
                        "AI",
                        if query.assist.ai.open {
                            ButtonKind::Outline
                        } else {
                            ButtonKind::Ghost
                        },
                    )
                })
                .inner
                .on_hover_text(if edit_enabled {
                    tr("Ctrl+K · Generate SQL with AI in editor")
                } else {
                    tr("Read-only large script viewer: switch to edit mode first.")
                })
                .clicked()
            {
                editor::open_inline_ai(query);
            }
            let split_label = match query.split_mode {
                EditorSplit::None => tr("Split"),
                EditorSplit::Vertical => tr("Split ◫"),
                EditorSplit::Horizontal => tr("Split ⬓"),
            };
            ui.menu_button(
                text(
                    split_label,
                    12.0,
                    if query.split_mode == EditorSplit::None {
                        palette().muted
                    } else {
                        palette().accent
                    },
                ),
                |ui| {
                    if ui
                        .selectable_label(
                            query.split_mode == EditorSplit::None,
                            tr("Single editor"),
                        )
                        .clicked()
                    {
                        actions.push(Action::SetEditorSplit(tab, EditorSplit::None));
                        ui.close();
                    }
                    if ui
                        .selectable_label(
                            query.split_mode == EditorSplit::Vertical,
                            tr("Split side by side"),
                        )
                        .clicked()
                    {
                        actions.push(Action::SetEditorSplit(tab, EditorSplit::Vertical));
                        ui.close();
                    }
                    if ui
                        .selectable_label(
                            query.split_mode == EditorSplit::Horizontal,
                            tr("Split top and bottom"),
                        )
                        .clicked()
                    {
                        actions.push(Action::SetEditorSplit(tab, EditorSplit::Horizontal));
                        ui.close();
                    }
                },
            );

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                // Active Connection selector
                let profile = connections
                    .profiles
                    .iter()
                    .find(|profile| Some(profile.id.as_str()) == connections.active);
                let name = profile.map_or(tr("Select connection"), |p| p.name.as_str());
                let name: String = name.chars().take(24).collect();
                ui.add_enabled_ui(running != Some(tab), |ui| {
                    ComboBox::from_id_salt(("query connection", tab))
                        .width(150.0)
                        .selected_text(text(name, 12.5, palette().ink))
                        .show_ui(ui, |ui| {
                            if connections.profiles.is_empty()
                                && ui.button(tr("Add MySQL connection…")).clicked()
                            {
                                actions.push(Action::ConnectionForm);
                                ui.close();
                            }
                            for profile in connections.profiles {
                                let online = connections
                                    .sessions
                                    .get(&profile.id)
                                    .is_some_and(|s| s.info.is_some());
                                let label = if online {
                                    profile.name.clone()
                                } else {
                                    msg!("{} (offline)", "{}（离线）", profile.name)
                                };
                                if ui
                                    .selectable_label(
                                        connections.active == Some(profile.id.as_str()),
                                        label,
                                    )
                                    .clicked()
                                {
                                    actions.push(Action::Bind(profile.id.clone()));
                                    ui.close();
                                }
                            }
                        });
                });
                dot(
                    ui,
                    if info.is_some() {
                        profile
                            .and_then(|p| env_color(p.environment))
                            .unwrap_or(palette().accent)
                    } else {
                        palette().muted
                    },
                );

                // Active Schema selector
                if let (Some(profile_id), Some(session)) = (connections.active, session)
                    && info.is_some()
                {
                    let schemas = match &session.schemas {
                        Load::Ready(list) => list.as_slice(),
                        _ => &[],
                    };
                    let effective_schema = query
                        .schema
                        .as_deref()
                        .or(session.default_schema.as_deref());
                    let current_schema = effective_schema.unwrap_or(tr("No schema"));
                    let schema_display: String = current_schema.chars().take(20).collect();
                    ui.add_enabled_ui(
                        running.is_none() && !cancelling && !schemas.is_empty(),
                        |ui| {
                            ComboBox::from_id_salt(("query schema", tab))
                                .width(132.0)
                                .selected_text(text(schema_display, 12.5, palette().ink))
                                .show_ui(ui, |ui| {
                                    for schema in schemas {
                                        if !connections.settings.system_schemas
                                            && matches!(
                                                schema.as_str(),
                                                "information_schema"
                                                    | "mysql"
                                                    | "performance_schema"
                                                    | "sys"
                                            )
                                        {
                                            continue;
                                        }
                                        if ui
                                            .selectable_label(
                                                effective_schema == Some(schema.as_str()),
                                                schema,
                                            )
                                            .clicked()
                                        {
                                            actions.push(Action::UseTabSchema(
                                                tab,
                                                profile_id.to_owned(),
                                                schema.clone(),
                                            ));
                                            ui.close();
                                        }
                                    }
                                });
                        },
                    );
                    icon(ui, Icon::Database, 13.0, palette().muted);
                }

                // Dedicated independent session toggle pill
                if shared_info.is_some() {
                    let ded_label = if let Some(d) = &query.dedicated {
                        if let Some(di) = &d.info {
                            msg!("Dedicated #{}", "独立会话 #{}", di.id)
                        } else {
                            tr("Dedicated…").to_owned()
                        }
                    } else {
                        tr("Shared").to_owned()
                    };
                    if pill(
                        ui,
                        &ded_label,
                        if dedicated_active {
                            palette().soft
                        } else {
                            palette().canvas
                        },
                        if dedicated_active {
                            palette().accent
                        } else {
                            palette().muted
                        },
                    )
                    .on_hover_text(if dedicated_active {
                        tr("This tab has its own independent MySQL connection & transaction state. Click to return to shared session.")
                    } else {
                        tr("Click to open an independent dedicated MySQL connection for this tab so queries/transactions do not block other tabs.")
                    })
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                    {
                        actions.push(Action::ToggleDedicatedSession(tab));
                    }
                }

                // Per-tab max_execution_time selector
                let effective_default_secs = connections
                    .profiles
                    .iter()
                    .find(|p| Some(p.id.as_str()) == connections.active)
                    .and_then(|p| p.query_timeout_secs)
                    .unwrap_or(connections.settings.query_timeout_secs);
                let timeout_label = match query.timeout_override_secs {
                    None => {
                        if effective_default_secs == 0 {
                            tr("No timeout").to_owned()
                        } else {
                            format!("{effective_default_secs}s")
                        }
                    }
                    Some(0) => tr("No timeout*").to_owned(),
                    Some(s) => format!("{s}s*"),
                };
                ui.menu_button(
                    text(
                        timeout_label,
                        11.5,
                        if query.timeout_override_secs.is_some() {
                            palette().accent
                        } else {
                            palette().muted
                        },
                    ),
                    |ui| {
                        ui.label(text(tr("Query timeout (max_execution_time)"), 11.5, palette().muted));
                        ui.separator();
                        let def_lbl = if effective_default_secs == 0 {
                            tr("Default (No limit)").to_owned()
                        } else {
                            msg!("Default ({}s)", "默认 ({}s)", effective_default_secs)
                        };
                        if ui
                            .selectable_label(query.timeout_override_secs.is_none(), def_lbl)
                            .clicked()
                        {
                            actions.push(Action::SetTabTimeout(tab, None));
                            ui.close();
                        }
                        for secs in [10u16, 30, 60, 180, 300] {
                            if ui
                                .selectable_label(
                                    query.timeout_override_secs == Some(secs),
                                    format!("{secs}s"),
                                )
                                .clicked()
                            {
                                actions.push(Action::SetTabTimeout(tab, Some(secs)));
                                ui.close();
                            }
                        }
                        if ui
                            .selectable_label(
                                query.timeout_override_secs == Some(0),
                                tr("No limit (0)"),
                            )
                            .clicked()
                        {
                            actions.push(Action::SetTabTimeout(tab, Some(0)));
                            ui.close();
                        }
                    },
                )
                .response
                .on_hover_text(tr("Per-tab server query timeout (SET SESSION max_execution_time)"));

                // Auto-limit indicator pill
                let limit_label = if connections.settings.results.auto_limit {
                    msg!(
                        "Limit {}",
                        "上限 {}",
                        connections.settings.results.query_rows
                    )
                } else {
                    tr("No limit").to_owned()
                };
                if pill(
                    ui,
                    &limit_label,
                    if connections.settings.results.auto_limit {
                        palette().soft
                    } else {
                        palette().canvas
                    },
                    if connections.settings.results.auto_limit {
                        palette().accent
                    } else {
                        palette().muted
                    },
                )
                .on_hover_text(tr("Toggle server-side row limit for SELECT queries"))
                .clicked()
                {
                    actions.push(Action::ToggleAutoLimit);
                }
            });
        });
    });
    ui.painter().hline(
        toolbar_resp.response.rect.x_range(),
        toolbar_resp.response.rect.bottom() - 0.5,
        Stroke::new(1.0_f32, palette().border),
    );

    let (editor_rect, result_rect) = query_split(
        ui,
        tab,
        &mut query.result_fraction,
        connections.settings.results.default_height,
    );

    let mut results = clipped_pane(ui, (tab, "results"), result_rect);
    CentralPanel::default()
        .frame(frame(palette().surface, 0, 0))
        .show_inside(&mut results, |ui| {
            let mut close_pin_id: Option<u64> = None;
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                result_primary_header(
                    ui,
                    tab,
                    tab_name,
                    query,
                    &connections,
                    running,
                    actions,
                );
                result_tabs_strip(ui, tab, query, &mut close_pin_id);
            });
            if let Some(pin_id) = close_pin_id {
                actions.push(Action::ClosePinnedResult(tab, pin_id));
            }
            let mask_active = connections.mask_eligible && !connections.mask_revealed;
            if query.history {
                history_view(
                    ui,
                    history,
                    history_filter,
                    history_conn_filter,
                    history_status_filter,
                    connections.profiles,
                    actions,
                );
            } else if let Some(pin_id) = query.active_pinned {
                if let Some(pinned) = query.pinned_results.iter_mut().find(|p| p.id == pin_id) {
                    match pinned.view_mode {
                        ResultViewMode::Chart => {
                            frame(palette().surface, 12, 8).show(ui, |ui| {
                                super::chart::show(
                                    ui,
                                    (tab, pin_id as usize + 10_000),
                                    &pinned.grid,
                                    &mut pinned.chart,
                                );
                            });
                        }
                        ResultViewMode::Form => {
                            record_view::show(
                                ui,
                                record_view::RecordViewParams {
                                    id_salt: tab.wrapping_mul(31).wrapping_add(pin_id),
                                    grid: &pinned.grid,
                                    selection: &mut pinned.selection,
                                    field_filter: &mut pinned.form_filter,
                                    edits: None,
                                    editable: false,
                                    table_name: None,
                                    masking: Some((&connections.settings.masking, mask_active)),
                                    no_backslash_escapes: false,
                                },
                                actions,
                            );
                        }
                        _ => {
                            let extras = grid::GridExtras {
                                masking: Some((&connections.settings.masking, mask_active)),
                                ..Default::default()
                            };
                            grid::show_full(
                                ui,
                                (tab, "pinned", pin_id),
                                &pinned.grid,
                                &mut pinned.selection,
                                grid::GridPaging::default(),
                                None,
                                false,
                                &extras,
                                actions,
                                &connections.settings.results,
                            );
                        }
                    }
                }
            } else if query.result_view_mode == ResultViewMode::Explain {
                frame(palette().surface, 12, 8).show(ui, |ui| {
                    super::explain_view::show(
                        ui,
                        tab,
                        &mut query.explain,
                        info.is_some(),
                        actions,
                    );
                });
            } else if running == Some(tab) {
                ui.add_space(15.0);
                ui.horizontal(|ui| {
                    ui.add_space(15.0);
                    ui.spinner();
                    ui.label(tr("Waiting for MySQL…"));
                });
            } else if query.result_view_mode == ResultViewMode::Form {
                let no_bs = query
                    .report
                    .as_ref()
                    .is_some_and(|r| r.no_backslash_escapes);
                let grid_opt = query
                    .report
                    .as_ref()
                    .and_then(|r| r.outputs.get(query.selected_output))
                    .and_then(|o| match o {
                        db::Output::Grid(g) => Some(g),
                        _ => None,
                    });
                if let Some(g) = grid_opt {
                    let sel = query.selections.entry(query.selected_output).or_default();
                    record_view::show(
                        ui,
                        record_view::RecordViewParams {
                            id_salt: tab.wrapping_mul(17).wrapping_add(query.selected_output as u64),
                            grid: g,
                            selection: sel,
                            field_filter: &mut query.form_filter,
                            edits: None,
                            editable: false,
                            table_name: None,
                            masking: Some((&connections.settings.masking, mask_active)),
                            no_backslash_escapes: no_bs,
                        },
                        actions,
                    );
                } else {
                    empty(
                        ui,
                        Icon::Table,
                        tr("No tabular result for form view"),
                        tr("Run a SELECT query to inspect rows one record at a time."),
                    );
                }
            } else if query.result_view_mode == ResultViewMode::Chart {
                let grid_opt = query
                    .report
                    .as_ref()
                    .and_then(|r| r.outputs.get(query.selected_output))
                    .and_then(|o| match o {
                        db::Output::Grid(g) => Some(g),
                        _ => None,
                    });
                if let Some(g) = grid_opt {
                    frame(palette().surface, 12, 8).show(ui, |ui| {
                        super::chart::show(ui, (tab, query.selected_output), g, &mut query.chart);
                    });
                } else {
                    empty(
                        ui,
                        Icon::Table,
                        tr("No tabular result to chart"),
                        tr("Run a SELECT query with numeric columns to visualize Bar, Line, or Pie charts."),
                    );
                }
            } else if query.report.is_some() {
                let busy = running.is_some() || cancelling;
                output_view(
                    ui,
                    tab,
                    query,
                    info.is_some() && !busy,
                    Some((&connections.settings.masking, mask_active)),
                    actions,
                    &connections.settings.results,
                );
            } else {
                empty(
                    ui,
                    Icon::Table,
                    tr("No results yet"),
                    if info.is_some() {
                        tr("Run a query to see rows and execution details here.")
                    } else {
                        tr("Connect to MySQL and run a query to see results here.")
                    },
                );
            }
        });

    let mut editor_pane = clipped_pane(ui, (tab, "editor"), editor_rect);
    if query.split_mode == EditorSplit::None {
        CentralPanel::default()
            .frame(frame(palette().surface, 0, 0))
            .show_inside(&mut editor_pane, |ui| {
                editor::show(
                    ui,
                    tab,
                    query,
                    focus,
                    connections.active.zip(session),
                    connections.snippets,
                    actions,
                    &connections.settings.editor,
                );
            });
    } else {
        let (primary_rect, secondary_rect) = editor_split_rects(
            &mut editor_pane,
            tab,
            query.split_mode,
            &mut query.split_ratio,
        );
        let sec_tab = editor::pane_editor_id(tab, EditorPane::Secondary);
        if editor::has_focus(&ctx, sec_tab) {
            query.active_pane = EditorPane::Secondary;
        } else if editor::has_focus(&ctx, tab) {
            query.active_pane = EditorPane::Primary;
        }
        let primary_active = query.active_pane == EditorPane::Primary;
        let can_run_pane =
            (info.is_some() || can_auto_connect) && running.is_none() && !cancelling && !connecting;

        let mut primary_ui = clipped_pane(&mut editor_pane, (tab, "editor-primary"), primary_rect);
        CentralPanel::default()
            .frame(frame(palette().surface, 0, 0))
            .show_inside(&mut primary_ui, |ui| {
                let prev_spacing_y = ui.spacing().item_spacing.y;
                ui.spacing_mut().item_spacing.y = 0.0;
                split_pane_header(ui, tr("Primary SQL"), primary_active, |ui| {
                    if ui
                        .add_enabled_ui(can_run_pane && !query.sql.trim().is_empty(), |ui| {
                            button(ui, Some(Icon::Play), tr("Run"), ButtonKind::Ghost)
                        })
                        .inner
                        .clicked()
                    {
                        query.active_pane = EditorPane::Primary;
                        actions.push(Action::Run);
                    }
                });
                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing.y = prev_spacing_y;
                    editor::show(
                        ui,
                        tab,
                        query,
                        focus && primary_active,
                        connections.active.zip(session),
                        connections.snippets,
                        actions,
                        &connections.settings.editor,
                    );
                });
            });

        let mut secondary_ui =
            clipped_pane(&mut editor_pane, (tab, "editor-secondary"), secondary_rect);
        CentralPanel::default()
            .frame(frame(palette().surface, 0, 0))
            .show_inside(&mut secondary_ui, |ui| {
                let sec_active = query.active_pane == EditorPane::Secondary;
                let prev_spacing_y = ui.spacing().item_spacing.y;
                ui.spacing_mut().item_spacing.y = 0.0;
                split_pane_header(ui, tr("Split SQL"), sec_active, |ui| {
                    if button(ui, Some(Icon::Close), "", ButtonKind::Ghost)
                        .on_hover_text(tr("Close split editor"))
                        .clicked()
                    {
                        actions.push(Action::SetEditorSplit(tab, EditorSplit::None));
                    }
                    if button(ui, None, tr("Swap"), ButtonKind::Ghost)
                        .on_hover_text(tr("Swap primary and split SQL"))
                        .clicked()
                    {
                        std::mem::swap(&mut query.sql, &mut query.secondary_sql);
                        query.dirty = true;
                        query.assist.changed();
                        if let Some(sa) = &mut query.secondary_assist {
                            sa.changed();
                        }
                    }
                    if button(ui, None, tr("Copy main"), ButtonKind::Ghost)
                        .on_hover_text(tr("Copy SQL from primary editor into split pane"))
                        .clicked()
                    {
                        query.secondary_sql = query.sql.clone();
                        if let Some(sa) = &mut query.secondary_assist {
                            sa.changed();
                        }
                    }
                    if ui
                        .add_enabled_ui(
                            can_run_pane && !query.secondary_sql.trim().is_empty(),
                            |ui| button(ui, Some(Icon::Play), tr("Run"), ButtonKind::Ghost),
                        )
                        .inner
                        .clicked()
                    {
                        query.active_pane = EditorPane::Secondary;
                        actions.push(Action::Run);
                    }
                });
                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing.y = prev_spacing_y;
                    editor::with_secondary_pane(query, |q| {
                        editor::show(
                            ui,
                            sec_tab,
                            q,
                            focus && sec_active,
                            connections.active.zip(session),
                            connections.snippets,
                            actions,
                            &connections.settings.editor,
                        );
                    });
                });
            });
    }
}

const SPLIT_HEADER_HEIGHT: f32 = 26.0;

fn split_pane_header(ui: &mut Ui, title: &str, active: bool, right_controls: impl FnOnce(&mut Ui)) {
    let bar = frame(palette().canvas, 8, 0).show(ui, |ui| {
        ui.allocate_ui_with_layout(
            vec2(ui.available_width(), SPLIT_HEADER_HEIGHT),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.label(
                    text(
                        title,
                        11.5,
                        if active {
                            palette().accent
                        } else {
                            palette().muted
                        },
                    )
                    .strong(),
                );
                if active {
                    pill(ui, tr("Active pane"), palette().soft, palette().accent);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), right_controls);
            },
        );
    });
    ui.painter().hline(
        bar.response.rect.x_range(),
        bar.response.rect.bottom() - 0.5,
        Stroke::new(1.0_f32, palette().border),
    );
    if active {
        ui.painter().hline(
            bar.response.rect.x_range(),
            bar.response.rect.top() + 1.0,
            Stroke::new(2.0_f32, palette().accent),
        );
    }
}

fn editor_split_rects(ui: &mut Ui, tab: u64, mode: EditorSplit, ratio: &mut f32) -> (Rect, Rect) {
    let bounds = ui.max_rect();
    let gap = 5.0_f32;
    *ratio = ratio.clamp(0.2, 0.8);
    match mode {
        EditorSplit::Vertical | EditorSplit::None => {
            let usable = (bounds.width() - gap).max(1.0);
            let mut left_w = (*ratio * usable).clamp(
                120.0_f32.min(usable * 0.5),
                usable - 120.0_f32.min(usable * 0.5),
            );
            let handle = Rect::from_min_size(
                pos2(bounds.left() + left_w, bounds.top()),
                vec2(gap, bounds.height()),
            );
            let resp = ui
                .interact(handle, ui.id().with(("editor-split-v", tab)), Sense::drag())
                .on_hover_cursor(CursorIcon::ResizeHorizontal)
                .on_hover_text(tr("Drag to resize split editors"));
            if resp.dragged_by(PointerButton::Primary) && !resp.drag_started() {
                let dx = resp.drag_delta().x;
                if dx != 0.0 {
                    left_w = (left_w + dx).clamp(
                        120.0_f32.min(usable * 0.5),
                        usable - 120.0_f32.min(usable * 0.5),
                    );
                    *ratio = (left_w / usable).clamp(0.2, 0.8);
                }
            }
            let p = ui.painter();
            p.rect_filled(handle, 0, palette().canvas);
            p.vline(
                handle.center().x,
                bounds.y_range(),
                Stroke::new(
                    1.0_f32,
                    if resp.hovered() || resp.dragged() {
                        palette().accent
                    } else {
                        palette().border
                    },
                ),
            );
            (
                Rect::from_min_max(bounds.min, pos2(bounds.left() + left_w, bounds.bottom())),
                Rect::from_min_max(pos2(bounds.left() + left_w + gap, bounds.top()), bounds.max),
            )
        }
        EditorSplit::Horizontal => {
            let usable = (bounds.height() - gap).max(1.0);
            let mut top_h = (*ratio * usable).clamp(
                80.0_f32.min(usable * 0.5),
                usable - 80.0_f32.min(usable * 0.5),
            );
            let handle = Rect::from_min_size(
                pos2(bounds.left(), bounds.top() + top_h),
                vec2(bounds.width(), gap),
            );
            let resp = ui
                .interact(handle, ui.id().with(("editor-split-h", tab)), Sense::drag())
                .on_hover_cursor(CursorIcon::ResizeVertical)
                .on_hover_text(tr("Drag to resize split editors"));
            if resp.dragged_by(PointerButton::Primary) && !resp.drag_started() {
                let dy = resp.drag_delta().y;
                if dy != 0.0 {
                    top_h = (top_h + dy).clamp(
                        80.0_f32.min(usable * 0.5),
                        usable - 80.0_f32.min(usable * 0.5),
                    );
                    *ratio = (top_h / usable).clamp(0.2, 0.8);
                }
            }
            let p = ui.painter();
            p.rect_filled(handle, 0, palette().canvas);
            p.hline(
                bounds.x_range(),
                handle.center().y,
                Stroke::new(
                    1.0_f32,
                    if resp.hovered() || resp.dragged() {
                        palette().accent
                    } else {
                        palette().border
                    },
                ),
            );
            (
                Rect::from_min_max(bounds.min, pos2(bounds.right(), bounds.top() + top_h)),
                Rect::from_min_max(pos2(bounds.left(), bounds.top() + top_h + gap), bounds.max),
            )
        }
    }
}

fn query_split(ui: &mut Ui, tab: u64, saved: &mut Option<f32>, default: u8) -> (Rect, Rect) {
    let (bounds, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
    let gap = 6.0_f32.min(bounds.height());
    let usable = (bounds.height() - gap).max(1.0);
    let min = 110.0_f32.min(usable * 0.5);
    let max = usable - min;
    let mut height = (saved.unwrap_or(f32::from(default) / 100.0) * usable).clamp(min, max);
    let handle = Rect::from_min_size(
        pos2(bounds.left(), bounds.bottom() - height - gap),
        vec2(bounds.width(), gap),
    );
    let response = ui
        .interact(handle, ui.id().with(("result divider", tab)), Sense::drag())
        .on_hover_cursor(CursorIcon::ResizeVertical)
        .on_hover_text(tr("Drag to resize query results"));
    if response.dragged_by(PointerButton::Primary) && !response.drag_started() {
        let delta = response.drag_delta().y;
        if delta != 0.0 {
            height = (height - delta).clamp(min, max);
            *saved = Some(height / usable);
        }
    }
    let result_top = bounds.bottom() - height;
    let editor_bottom = result_top - gap;
    let mid_y = editor_bottom + gap * 0.5;
    let painter = ui.painter();
    painter.rect_filled(handle, 0, palette().canvas);
    painter.hline(
        bounds.x_range(),
        editor_bottom + 0.5,
        Stroke::new(1.0_f32, palette().border),
    );
    painter.hline(
        bounds.x_range(),
        result_top - 0.5,
        Stroke::new(1.0_f32, palette().border),
    );
    painter.hline(
        Rangef::new(bounds.center().x - 15.0, bounds.center().x + 15.0),
        mid_y,
        Stroke::new(
            2.0_f32,
            if response.hovered() || response.dragged() {
                palette().accent
            } else {
                palette().muted
            },
        ),
    );
    (
        Rect::from_min_max(bounds.min, pos2(bounds.right(), editor_bottom)),
        Rect::from_min_max(pos2(bounds.left(), result_top), bounds.max),
    )
}

fn clipped_pane(ui: &mut Ui, id: impl std::hash::Hash, rect: Rect) -> Ui {
    let mut pane = ui.new_child(UiBuilder::new().id_salt(id).max_rect(rect));
    pane.set_clip_rect(pane.clip_rect().intersect(rect));
    pane
}

const RESULT_TAB_STRIP_HEIGHT: f32 = 30.0;

#[derive(Clone, Copy, Default)]
struct ResultStripState {
    sig: (usize, usize, usize, usize),
    content_w: f32,
    offset_x: f32,
    viewport_w: f32,
    last_selected: (Option<u64>, usize),
    initialized: bool,
}

fn inline_sep(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(7.0, 16.0), Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter().vline(
            rect.center().x,
            rect.top() + 1.0..=rect.bottom() - 1.0,
            Stroke::new(1.0_f32, palette().border),
        );
    }
}

fn measure_text_width(ui: &Ui, value: &str, size: f32) -> f32 {
    ui.painter()
        .layout_no_wrap(value.to_owned(), FontId::proportional(size), palette().ink)
        .size()
        .x
}

fn measure_button_width(ui: &Ui, has_icon: bool, label: &str) -> f32 {
    if label.is_empty() {
        ICON_BUTTON_WIDTH
    } else {
        18.0 + measure_text_width(ui, label, 12.5) + if has_icon { 19.0 } else { 0.0 }
    }
}

fn measure_pill_width(ui: &Ui, label: &str) -> f32 {
    measure_text_width(ui, label, 11.5) + 12.0
}

fn measure_pane_tab_width(ui: &Ui, label: &str) -> f32 {
    (measure_text_width(ui, label, 12.5) + ui.spacing().button_padding.x * 2.0 + 4.0)
        .max(ui.spacing().interact_size.x)
}

fn measure_filter_box_width(filter: &str, desired_width: f32, item_spacing_x: f32) -> f32 {
    desired_width
        + 16.0
        + if filter.is_empty() {
            0.0
        } else {
            14.0 + item_spacing_x
        }
}

fn result_filter_input(ui: &mut Ui, filter: &mut String, desired_width: f32) {
    frame(palette().surface, 6, 1)
        .corner_radius(4)
        .stroke(Stroke::new(1.0_f32, palette().border))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                if !filter.is_empty()
                    && ui
                        .add(
                            Button::new(text("×", 12.0, palette().muted))
                                .frame(false)
                                .min_size(vec2(14.0, 14.0)),
                        )
                        .clicked()
                {
                    filter.clear();
                }
                ui.add(
                    TextEdit::singleline(filter)
                        .frame(false)
                        .hint_text(text(tr("Filter rows…"), 11.5, palette().muted))
                        .desired_width(desired_width),
                );
            });
        });
}

fn measure_pinned_controls_width(ui: &Ui, pinned: &PinnedResult, has_diff_baseline: bool) -> f32 {
    let sp = ui.spacing().item_spacing.x;
    let mut w = 0.0_f32;
    let mut count = 0usize;
    let mut push = |item_w: f32| {
        if count > 0 {
            w += sp;
        }
        w += item_w;
        count += 1;
    };
    push(measure_filter_box_width(
        &pinned.selection.filter,
        110.0,
        sp,
    ));
    push(measure_text_width(
        ui,
        &grid::row_summary(&pinned.grid),
        11.5,
    ));
    push(measure_text_width(ui, &elapsed(pinned.elapsed), 11.5));
    push(7.0);
    push(measure_pane_tab_width(ui, tr("Grid")));
    push(measure_pane_tab_width(ui, tr("Form")));
    push(measure_pane_tab_width(ui, tr("Chart")));
    push(7.0);
    push(measure_button_width(ui, true, ""));
    if has_diff_baseline {
        push(measure_button_width(ui, false, tr("Diff")));
    }
    push(measure_button_width(ui, true, tr("Export…")));
    w + 12.0
}

fn render_pinned_controls(
    ui: &mut Ui,
    pinned: &mut PinnedResult,
    has_diff_baseline: bool,
    rtl: bool,
    actions: &mut Vec<Action>,
) {
    let elapsed_text = elapsed(pinned.elapsed);
    let summary_text = grid::row_summary(&pinned.grid);
    if rtl {
        if button(ui, Some(Icon::Export), tr("Export…"), ButtonKind::Outline).clicked() {
            actions.push(Action::Export);
        }
        if has_diff_baseline
            && button(ui, None, tr("Diff"), ButtonKind::Ghost)
                .on_hover_text(tr("Compare this result grid against the pinned baseline"))
                .clicked()
        {
            actions.push(Action::CompareWithBaseline(
                pinned.title.clone(),
                pinned.grid.clone(),
            ));
        }
        if button(ui, Some(Icon::Pin), "", ButtonKind::Ghost)
            .on_hover_text(tr("Pin this result grid as diff baseline"))
            .clicked()
        {
            actions.push(Action::PinDiffBaseline(
                pinned.title.clone(),
                pinned.grid.clone(),
            ));
        }
        inline_sep(ui);
        if pane_tab(ui, tr("Chart"), pinned.view_mode == ResultViewMode::Chart).clicked() {
            pinned.view_mode = ResultViewMode::Chart;
        }
        if pane_tab(ui, tr("Form"), pinned.view_mode == ResultViewMode::Form).clicked() {
            pinned.selection.sync_form_row_from_cursor();
            pinned.view_mode = ResultViewMode::Form;
        }
        if pane_tab(ui, tr("Grid"), pinned.view_mode == ResultViewMode::Grid).clicked() {
            pinned.view_mode = ResultViewMode::Grid;
        }
        inline_sep(ui);
        ui.label(text(elapsed_text, 11.5, palette().muted));
        ui.label(text(summary_text, 11.5, palette().muted));
        result_filter_input(ui, &mut pinned.selection.filter, 110.0);
    } else {
        result_filter_input(ui, &mut pinned.selection.filter, 110.0);
        ui.label(text(summary_text, 11.5, palette().muted));
        ui.label(text(elapsed_text, 11.5, palette().muted));
        inline_sep(ui);
        if pane_tab(ui, tr("Grid"), pinned.view_mode == ResultViewMode::Grid).clicked() {
            pinned.view_mode = ResultViewMode::Grid;
        }
        if pane_tab(ui, tr("Form"), pinned.view_mode == ResultViewMode::Form).clicked() {
            pinned.selection.sync_form_row_from_cursor();
            pinned.view_mode = ResultViewMode::Form;
        }
        if pane_tab(ui, tr("Chart"), pinned.view_mode == ResultViewMode::Chart).clicked() {
            pinned.view_mode = ResultViewMode::Chart;
        }
        inline_sep(ui);
        if button(ui, Some(Icon::Pin), "", ButtonKind::Ghost)
            .on_hover_text(tr("Pin this result grid as diff baseline"))
            .clicked()
        {
            actions.push(Action::PinDiffBaseline(
                pinned.title.clone(),
                pinned.grid.clone(),
            ));
        }
        if has_diff_baseline
            && button(ui, None, tr("Diff"), ButtonKind::Ghost)
                .on_hover_text(tr("Compare this result grid against the pinned baseline"))
                .clicked()
        {
            actions.push(Action::CompareWithBaseline(
                pinned.title.clone(),
                pinned.grid.clone(),
            ));
        }
        if button(ui, Some(Icon::Export), tr("Export…"), ButtonKind::Outline).clicked() {
            actions.push(Action::Export);
        }
    }
}

fn measure_normal_controls_width(
    ui: &Ui,
    query: &Query,
    connections: &Connections<'_>,
    is_running: bool,
) -> f32 {
    if is_running {
        return 0.0;
    }
    let Some(report) = &query.report else {
        return 0.0;
    };
    let active_grid = report
        .outputs
        .get(query.selected_output)
        .and_then(|output| match output {
            db::Output::Grid(g) => Some(g),
            _ => None,
        });
    let sp = ui.spacing().item_spacing.x;
    let mut w = 0.0_f32;
    let mut count = 0usize;
    let mut push = |item_w: f32| {
        if count > 0 {
            w += sp;
        }
        w += item_w;
        count += 1;
    };
    if let Some(g) = active_grid {
        let sel = query.selections.get(&query.selected_output);
        let filter = sel.map_or("", |s| s.filter.as_str());
        let summary = if !filter.trim().is_empty() {
            let visible = sel.map_or(g.rows.len(), |s| s.visible_rows(g.rows.len()));
            msg!("{} / {} rows", "{} / {} 行", visible, g.rows.len())
        } else {
            grid::row_summary(g)
        };
        push(measure_filter_box_width(filter, 115.0, sp));
        push(7.0);
        push(measure_text_width(ui, &summary, 11.5));
        push(7.0);
    }
    push(measure_text_width(ui, &elapsed(report.elapsed), 11.5));
    if active_grid.is_some() {
        if connections.mask_eligible {
            let mask_label = if connections.mask_revealed {
                tr("Unmasked")
            } else {
                tr("Masked")
            };
            push(measure_pill_width(ui, mask_label));
        }
        push(measure_button_width(ui, false, tr("Baseline")));
        if connections.has_diff_baseline {
            push(measure_button_width(ui, false, tr("Diff")));
        }
        push(measure_button_width(ui, true, tr("Pin tab")));
        push(measure_button_width(ui, true, tr("Export…")));
    }
    w + 12.0
}

#[allow(clippy::too_many_arguments)]
fn render_normal_controls(
    ui: &mut Ui,
    tab: u64,
    tab_name: &str,
    query: &mut Query,
    connections: &Connections<'_>,
    is_running: bool,
    rtl: bool,
    actions: &mut Vec<Action>,
) {
    if is_running {
        return;
    }
    let Some(report) = &query.report else {
        return;
    };
    let active_grid = report
        .outputs
        .get(query.selected_output)
        .and_then(|output| match output {
            db::Output::Grid(g) => Some(g),
            _ => None,
        });
    let elapsed_text = elapsed(report.elapsed);

    let show_mask_pill = |ui: &mut Ui, actions: &mut Vec<Action>| {
        if connections.mask_eligible {
            let mask_label = if connections.mask_revealed {
                tr("Unmasked")
            } else {
                tr("Masked")
            };
            if pill(
                ui,
                mask_label,
                if connections.mask_revealed {
                    palette().error_bg
                } else {
                    palette().warn_bg
                },
                if connections.mask_revealed {
                    palette().error
                } else {
                    palette().warn
                },
            )
            .on_hover_text(tr(
                "Sensitive column masking active on this connection. Click to toggle temporary reveal for this tab.",
            ))
            .on_hover_cursor(CursorIcon::PointingHand)
            .clicked()
            {
                actions.push(Action::ToggleMaskReveal(tab));
            }
        }
    };

    if rtl {
        if let Some(g) = active_grid {
            if button(ui, Some(Icon::Export), tr("Export…"), ButtonKind::Outline).clicked() {
                actions.push(Action::Export);
            }
            if button(ui, Some(Icon::Pin), tr("Pin tab"), ButtonKind::Ghost)
                .on_hover_text(tr(
                    "Keep this result in an independent tab so future queries will not overwrite it",
                ))
                .clicked()
            {
                actions.push(Action::PinResultTab(tab));
            }
            if connections.has_diff_baseline
                && button(ui, None, tr("Diff"), ButtonKind::Ghost)
                    .on_hover_text(tr("Compare this result grid against the pinned baseline"))
                    .clicked()
            {
                actions.push(Action::CompareWithBaseline(tab_name.to_owned(), g.clone()));
            }
            if button(ui, None, tr("Baseline"), ButtonKind::Ghost)
                .on_hover_text(tr("Pin this result grid as diff baseline"))
                .clicked()
            {
                actions.push(Action::PinDiffBaseline(tab_name.to_owned(), g.clone()));
            }
            show_mask_pill(ui, actions);
        }
        ui.label(text(elapsed_text, 11.5, palette().muted));
        if let Some(g) = active_grid {
            inline_sep(ui);
            let sel = query.selections.entry(query.selected_output).or_default();
            let visible = sel.visible_rows(g.rows.len());
            let summary = if !sel.filter.trim().is_empty() {
                msg!("{} / {} rows", "{} / {} 行", visible, g.rows.len())
            } else {
                grid::row_summary(g)
            };
            ui.label(text(summary, 11.5, palette().muted));
            inline_sep(ui);
            result_filter_input(ui, &mut sel.filter, 115.0);
        }
    } else {
        if let Some(g) = active_grid {
            let sel = query.selections.entry(query.selected_output).or_default();
            let visible = sel.visible_rows(g.rows.len());
            let summary = if !sel.filter.trim().is_empty() {
                msg!("{} / {} rows", "{} / {} 行", visible, g.rows.len())
            } else {
                grid::row_summary(g)
            };
            result_filter_input(ui, &mut sel.filter, 115.0);
            inline_sep(ui);
            ui.label(text(summary, 11.5, palette().muted));
            inline_sep(ui);
        }
        ui.label(text(elapsed_text, 11.5, palette().muted));
        if let Some(g) = active_grid {
            show_mask_pill(ui, actions);
            if button(ui, None, tr("Baseline"), ButtonKind::Ghost)
                .on_hover_text(tr("Pin this result grid as diff baseline"))
                .clicked()
            {
                actions.push(Action::PinDiffBaseline(tab_name.to_owned(), g.clone()));
            }
            if connections.has_diff_baseline
                && button(ui, None, tr("Diff"), ButtonKind::Ghost)
                    .on_hover_text(tr("Compare this result grid against the pinned baseline"))
                    .clicked()
            {
                actions.push(Action::CompareWithBaseline(tab_name.to_owned(), g.clone()));
            }
            if button(ui, Some(Icon::Pin), tr("Pin tab"), ButtonKind::Ghost)
                .on_hover_text(tr(
                    "Keep this result in an independent tab so future queries will not overwrite it",
                ))
                .clicked()
            {
                actions.push(Action::PinResultTab(tab));
            }
            if button(ui, Some(Icon::Export), tr("Export…"), ButtonKind::Outline).clicked() {
                actions.push(Action::Export);
            }
        }
    }
}

fn result_primary_header(
    ui: &mut Ui,
    tab: u64,
    tab_name: &str,
    query: &mut Query,
    connections: &Connections<'_>,
    running: Option<u64>,
    actions: &mut Vec<Action>,
) {
    let is_running = running == Some(tab);
    let header_resp = frame(palette().canvas, 10, 3).show(ui, |ui| {
        let mut wrap_right = false;
        ui.horizontal(|ui| {
            let viewing_pinned = query.active_pinned.is_some();
            if pane_tab(
                ui,
                tr("Results"),
                !query.history && !viewing_pinned && query.result_view_mode == ResultViewMode::Grid,
            )
            .clicked()
            {
                query.history = false;
                query.active_pinned = None;
                query.result_view_mode = ResultViewMode::Grid;
            }
            if pane_tab(
                ui,
                tr("Form"),
                !query.history && !viewing_pinned && query.result_view_mode == ResultViewMode::Form,
            )
            .on_hover_text(tr("Single-record vertical form view"))
            .clicked()
            {
                query.history = false;
                query.active_pinned = None;
                if let Some(sel) = query.selections.get_mut(&query.selected_output) {
                    sel.sync_form_row_from_cursor();
                }
                query.result_view_mode = ResultViewMode::Form;
            }
            if pane_tab(
                ui,
                tr("Chart"),
                !query.history
                    && !viewing_pinned
                    && query.result_view_mode == ResultViewMode::Chart,
            )
            .clicked()
            {
                query.history = false;
                query.active_pinned = None;
                query.result_view_mode = ResultViewMode::Chart;
            }
            if pane_tab(
                ui,
                tr("EXPLAIN"),
                !query.history
                    && !viewing_pinned
                    && query.result_view_mode == ResultViewMode::Explain,
            )
            .clicked()
            {
                query.history = false;
                query.active_pinned = None;
                query.result_view_mode = ResultViewMode::Explain;
            }
            if pane_tab(ui, tr("History"), query.history).clicked() {
                query.history = true;
                query.active_pinned = None;
            }

            let remaining = ui.available_width();
            if let Some(pin_id) = query.active_pinned
                && !query.history
            {
                if let Some(pinned) = query.pinned_results.iter_mut().find(|p| p.id == pin_id) {
                    let needed =
                        measure_pinned_controls_width(ui, pinned, connections.has_diff_baseline);
                    if remaining >= needed {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            render_pinned_controls(
                                ui,
                                pinned,
                                connections.has_diff_baseline,
                                true,
                                actions,
                            );
                        });
                    } else {
                        wrap_right = true;
                    }
                }
            } else if !query.history && query.result_view_mode != ResultViewMode::Explain {
                let needed = measure_normal_controls_width(ui, query, connections, is_running);
                if needed > 0.0 {
                    if remaining >= needed {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            render_normal_controls(
                                ui,
                                tab,
                                tab_name,
                                query,
                                connections,
                                is_running,
                                true,
                                actions,
                            );
                        });
                    } else {
                        wrap_right = true;
                    }
                }
            }
        });

        if wrap_right {
            ui.add_space(3.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                if let Some(pin_id) = query.active_pinned
                    && !query.history
                {
                    if let Some(pinned) = query.pinned_results.iter_mut().find(|p| p.id == pin_id) {
                        render_pinned_controls(
                            ui,
                            pinned,
                            connections.has_diff_baseline,
                            false,
                            actions,
                        );
                    }
                } else if !query.history && query.result_view_mode != ResultViewMode::Explain {
                    render_normal_controls(
                        ui,
                        tab,
                        tab_name,
                        query,
                        connections,
                        is_running,
                        false,
                        actions,
                    );
                }
            });
        }
    });
    ui.painter().hline(
        header_resp.response.rect.x_range(),
        header_resp.response.rect.bottom() - 0.5,
        Stroke::new(1.0_f32, palette().border),
    );
}

fn output_tab_title(index: usize, output: &db::Output) -> String {
    format!(
        "{} {}",
        if matches!(output, db::Output::Grid(_)) {
            tr("Result")
        } else {
            tr("Status")
        },
        index + 1
    )
}

fn output_tab_tooltip(output: &db::Output) -> String {
    match output {
        db::Output::Grid(g) => msg!(
            "{} · {} cols",
            "{} · {} 列",
            grid::row_summary(g),
            g.columns.len()
        ),
        db::Output::Status {
            affected, warnings, ..
        } => {
            if *warnings > 0 {
                msg!(
                    "{} affected · {} warnings",
                    "影响 {} 行 · {} 条警告",
                    affected,
                    warnings
                )
            } else {
                msg!("{} affected", "影响 {} 行", affected)
            }
        }
    }
}

fn estimate_result_strip_width(ui: &Ui, query: &Query, has_multi_outputs: bool) -> f32 {
    let sp = ui.spacing().item_spacing.x;
    let mut w = 0.0_f32;
    let mut count = 0usize;
    let mut push = |item_w: f32| {
        if count > 0 {
            w += sp;
        }
        w += item_w;
        count += 1;
    };
    for pinned in &query.pinned_results {
        push(measure_pane_tab_width(ui, &pinned.title) + 16.0);
    }
    if !query.pinned_results.is_empty() && has_multi_outputs {
        push(7.0);
    }
    if has_multi_outputs && let Some(report) = &query.report {
        for (index, output) in report.outputs.iter().enumerate() {
            let title = output_tab_title(index, output);
            push(measure_pane_tab_width(ui, &title));
        }
        if report.omitted_sets > 0 {
            let omitted = msg!("+{} omitted", "+{} 已省略", report.omitted_sets);
            push(measure_text_width(ui, &omitted, 11.5));
        }
    }
    w
}

fn result_strip_nav_button(ui: &mut Ui, left: bool, enabled: bool, tooltip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(
        vec2(22.0, 22.0),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        if enabled && resp.hovered() {
            p.rect_filled(rect, 4, palette().soft);
        }
        let fg = if !enabled {
            palette().border
        } else if resp.hovered() {
            palette().accent
        } else {
            palette().muted
        };
        let c = rect.center();
        let s = 11.0 / 16.0;
        let pts = if left {
            vec![
                c + vec2(2.0, -4.0) * s,
                c + vec2(-2.0, 0.0) * s,
                c + vec2(2.0, 4.0) * s,
            ]
        } else {
            vec![
                c + vec2(-2.0, -4.0) * s,
                c + vec2(2.0, 0.0) * s,
                c + vec2(-2.0, 4.0) * s,
            ]
        };
        p.add(Shape::line(pts, Stroke::new(1.4_f32, fg)));
    }
    let resp = if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    };
    resp.on_hover_text(tooltip)
}

fn strip_picker_button(
    ui: &mut Ui,
    label: &str,
    inactive_fill: Color32,
    tooltip: &str,
) -> Response {
    let galley = ui.painter().layout_no_wrap(
        label.to_owned(),
        FontId::proportional(11.5),
        palette().muted,
    );
    let w = (galley.size().x + 22.0).max(40.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 22.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let hot = resp.hovered() || resp.has_focus();
        let fill = if hot { palette().soft } else { inactive_fill };
        let stroke = if hot {
            palette().accent
        } else {
            palette().border
        };
        let fg = if hot {
            palette().accent
        } else {
            palette().muted
        };
        p.rect(
            rect,
            4,
            fill,
            Stroke::new(1.0_f32, stroke),
            StrokeKind::Inside,
        );
        p.galley_with_override_text_color(
            pos2(rect.left() + 6.0, rect.center().y - galley.size().y * 0.5),
            galley,
            fg,
        );
        Icon::Down.paint(p, pos2(rect.right() - 8.5, rect.center().y + 0.5), 9.0, fg);
    }
    resp.on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(tooltip)
}

fn result_strip_picker_button(ui: &mut Ui, label: &str) -> Response {
    strip_picker_button(ui, label, palette().canvas, tr("All result tabs"))
}

fn result_tabs_strip(ui: &mut Ui, tab: u64, query: &mut Query, close_pin_id: &mut Option<u64>) {
    let has_pinned = !query.pinned_results.is_empty();
    let has_multi_outputs = !query.history
        && query.result_view_mode != ResultViewMode::Explain
        && query
            .report
            .as_ref()
            .is_some_and(|report| report.outputs.len() > 1 || report.omitted_sets != 0);
    if !has_pinned && !has_multi_outputs {
        return;
    }

    let (bar_rect, _) = ui.allocate_exact_size(
        vec2(ui.available_width(), RESULT_TAB_STRIP_HEIGHT),
        Sense::hover(),
    );
    let painter = ui.painter_at(bar_rect);
    painter.rect_filled(bar_rect, 0, palette().surface);
    painter.hline(
        bar_rect.x_range(),
        bar_rect.bottom() - 0.5,
        Stroke::new(1.0_f32, palette().border),
    );

    let inner_rect = Rect::from_min_max(
        pos2(bar_rect.left() + 10.0, bar_rect.top()),
        pos2(
            (bar_rect.right() - 10.0).max(bar_rect.left() + 10.0),
            bar_rect.bottom() - 1.0,
        ),
    );
    let avail_w = inner_rect.width().max(0.0);

    let output_count = if has_multi_outputs {
        query.report.as_ref().map_or(0, |r| r.outputs.len())
    } else {
        0
    };
    let omitted_sets = if has_multi_outputs {
        query.report.as_ref().map_or(0, |r| r.omitted_sets)
    } else {
        0
    };
    let total_tabs = query.pinned_results.len() + output_count;
    let picker_label = if has_multi_outputs && query.active_pinned.is_none() && output_count > 0 {
        let current = (query.selected_output + 1).min(output_count);
        if omitted_sets > 0 {
            format!("{current}/{output_count}+")
        } else {
            format!("{current}/{output_count}")
        }
    } else {
        format!("{total_tabs}")
    };
    let picker_w = (measure_text_width(ui, &picker_label, 11.5) + 22.0).max(40.0);

    let pinned_chars: usize = query.pinned_results.iter().map(|p| p.title.len()).sum();
    let sig = (
        query.pinned_results.len(),
        pinned_chars,
        output_count,
        omitted_sets,
    );
    let state_id = Id::new((tab, "result_strip_state"));
    let strip_state = ui
        .ctx()
        .data(|d| d.get_temp::<ResultStripState>(state_id))
        .unwrap_or_default();

    let content_w = if strip_state.sig == sig && strip_state.content_w > 0.0 {
        strip_state.content_w
    } else {
        estimate_result_strip_width(ui, query, has_multi_outputs)
    };

    let show_picker = total_tabs >= 8 || content_w > avail_w + 1.0;
    let picker_only_w = if show_picker { picker_w + 13.0 } else { 0.0 };
    let overflows = content_w > (avail_w - picker_only_w) + 1.0;
    let raw_controls_w = if overflows {
        63.0 + picker_w
    } else if show_picker {
        13.0 + picker_w
    } else {
        0.0
    };
    let controls_w = raw_controls_w.min((avail_w * 0.65).max(0.0));
    let scroll_w = (avail_w - controls_w).max(0.0);

    let scroll_rect = Rect::from_min_size(inner_rect.min, vec2(scroll_w, inner_rect.height()));
    let controls_rect =
        Rect::from_min_max(pos2(scroll_rect.right(), inner_rect.top()), inner_rect.max);

    let mut nudge_x = 0.0_f32;
    let mut scroll_to_selected_center = false;
    if controls_w > 0.0 {
        let mut controls_ui = ui.new_child(
            UiBuilder::new()
                .id_salt(("result tab controls", tab))
                .max_rect(controls_rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        controls_ui.set_clip_rect(controls_ui.clip_rect().intersect(controls_rect));
        controls_ui.spacing_mut().item_spacing.x = 2.0;

        inline_sep(&mut controls_ui);
        controls_ui.add_space(2.0);
        if overflows {
            let max_offset = (content_w - strip_state.viewport_w.max(scroll_w)).max(0.0);
            let can_left = strip_state.offset_x > 1.0;
            let can_right = strip_state.offset_x < max_offset - 1.0;
            if result_strip_nav_button(
                &mut controls_ui,
                true,
                can_left,
                tr("Scroll result tabs left"),
            )
            .clicked()
            {
                nudge_x += (scroll_w * 0.6).clamp(120.0, 260.0);
            }
            if result_strip_nav_button(
                &mut controls_ui,
                false,
                can_right,
                tr("Scroll result tabs right"),
            )
            .clicked()
            {
                nudge_x -= (scroll_w * 0.6).clamp(120.0, 260.0);
            }
            controls_ui.add_space(2.0);
        }
        let picker_resp = result_strip_picker_button(&mut controls_ui, &picker_label);
        popup_menu(&picker_resp, |ui| {
            ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                if has_pinned {
                    ui.label(text(tr("Pinned results"), 11.0, palette().muted).strong());
                    for pinned in &query.pinned_results {
                        let is_sel = !query.history && query.active_pinned == Some(pinned.id);
                        let label =
                            format!("{} · {}", pinned.title, grid::row_summary(&pinned.grid));
                        if ui.selectable_label(is_sel, label).clicked() {
                            query.history = false;
                            query.active_pinned = Some(pinned.id);
                            scroll_to_selected_center = true;
                            ui.close();
                        }
                    }
                    if has_multi_outputs {
                        ui.separator();
                    }
                }
                if has_multi_outputs && let Some(report) = &query.report {
                    for (index, output) in report.outputs.iter().enumerate() {
                        let is_sel = !query.history
                            && query.active_pinned.is_none()
                            && query.selected_output == index;
                        let title = output_tab_title(index, output);
                        let summary = match output {
                            db::Output::Grid(g) => grid::row_summary(g),
                            db::Output::Status { affected, .. } => {
                                msg!("{} affected", "影响 {} 行", affected)
                            }
                        };
                        if ui
                            .selectable_label(is_sel, format!("{title} · {summary}"))
                            .clicked()
                        {
                            query.history = false;
                            query.active_pinned = None;
                            query.selected_output = index;
                            scroll_to_selected_center = true;
                            ui.close();
                        }
                    }
                    if report.omitted_sets > 0 {
                        ui.separator();
                        ui.label(text(
                            msg!("+{} omitted", "+{} 已省略", report.omitted_sets),
                            11.5,
                            palette().muted,
                        ));
                    }
                }
            });
        });
    }

    let current_selected = (query.active_pinned, query.selected_output);
    let selection_changed =
        strip_state.initialized && strip_state.last_selected != current_selected;

    let mut scroll_ui = ui.new_child(
        UiBuilder::new()
            .id_salt(("result tab scroll box", tab))
            .max_rect(scroll_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    scroll_ui.set_clip_rect(scroll_ui.clip_rect().intersect(scroll_rect));
    let scroll_out = ScrollArea::horizontal()
        .id_salt(("result tabs scroll", tab))
        .scroll_bar_visibility(scroll_area::ScrollBarVisibility::AlwaysHidden)
        .auto_shrink([false, false])
        .animated(false)
        .show(&mut scroll_ui, |ui| {
            if overflows && ui.rect_contains_pointer(scroll_rect) {
                let wheel = ui.input(|i| i.smooth_scroll_delta);
                if wheel.y != 0.0 && wheel.x == 0.0 {
                    ui.ctx().input_mut(|i| i.smooth_scroll_delta.y = 0.0);
                    ui.scroll_with_delta_animation(
                        vec2(wheel.y, 0.0),
                        eframe::egui::style::ScrollAnimation::none(),
                    );
                }
            }
            if nudge_x != 0.0 {
                ui.scroll_with_delta_animation(
                    vec2(nudge_x, 0.0),
                    eframe::egui::style::ScrollAnimation::none(),
                );
            }
            ui.horizontal_centered(|ui| {
                if has_pinned {
                    for pinned in &query.pinned_results {
                        let is_sel = !query.history && query.active_pinned == Some(pinned.id);
                        let pin_id = pinned.id;
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            let tab_resp = pane_tab(ui, &pinned.title, is_sel)
                                .on_hover_text(&pinned.sql_preview);
                            if tab_resp.clicked() {
                                query.history = false;
                                query.active_pinned = Some(pin_id);
                                ui.scroll_to_rect_animation(
                                    tab_resp.rect,
                                    None,
                                    eframe::egui::style::ScrollAnimation::none(),
                                );
                            } else if is_sel && scroll_to_selected_center {
                                ui.scroll_to_rect_animation(
                                    tab_resp.rect,
                                    Some(Align::Center),
                                    eframe::egui::style::ScrollAnimation::none(),
                                );
                            } else if is_sel && selection_changed {
                                ui.scroll_to_rect_animation(
                                    tab_resp.rect,
                                    None,
                                    eframe::egui::style::ScrollAnimation::none(),
                                );
                            }
                            if ui
                                .add(
                                    Button::new(text("×", 11.5, palette().muted))
                                        .frame(false)
                                        .min_size(vec2(14.0, 18.0)),
                                )
                                .on_hover_text(tr("Close pinned result tab"))
                                .clicked()
                            {
                                *close_pin_id = Some(pin_id);
                            }
                        });
                    }
                    if has_multi_outputs {
                        inline_sep(ui);
                    }
                }
                if has_multi_outputs && let Some(report) = &query.report {
                    for (index, output) in report.outputs.iter().enumerate() {
                        let title = output_tab_title(index, output);
                        let is_sel = !query.history
                            && query.active_pinned.is_none()
                            && query.selected_output == index;
                        let tab_resp =
                            pane_tab(ui, &title, is_sel).on_hover_text(output_tab_tooltip(output));
                        if tab_resp.clicked() {
                            query.history = false;
                            query.active_pinned = None;
                            query.selected_output = index;
                            ui.scroll_to_rect_animation(
                                tab_resp.rect,
                                None,
                                eframe::egui::style::ScrollAnimation::none(),
                            );
                        } else if is_sel && scroll_to_selected_center {
                            ui.scroll_to_rect_animation(
                                tab_resp.rect,
                                Some(Align::Center),
                                eframe::egui::style::ScrollAnimation::none(),
                            );
                        } else if is_sel && selection_changed {
                            ui.scroll_to_rect_animation(
                                tab_resp.rect,
                                None,
                                eframe::egui::style::ScrollAnimation::none(),
                            );
                        }
                    }
                    if report.omitted_sets > 0 {
                        ui.label(text(
                            msg!("+{} omitted", "+{} 已省略", report.omitted_sets),
                            11.5,
                            palette().muted,
                        ));
                    }
                }
            })
            .response
            .rect
            .width()
        });

    let actual_content_w = scroll_out.inner;
    let actual_show_picker = total_tabs >= 8 || actual_content_w > avail_w + 1.0;
    let actual_picker_reserve = if actual_show_picker {
        picker_w + 13.0
    } else {
        0.0
    };
    let actual_overflows = actual_content_w > (avail_w - actual_picker_reserve) + 1.0;
    if actual_overflows != overflows || actual_show_picker != show_picker {
        ui.ctx().request_repaint();
    }
    ui.ctx().data_mut(|d| {
        d.insert_temp(
            state_id,
            ResultStripState {
                sig,
                content_w: actual_content_w,
                offset_x: scroll_out.state.offset.x,
                viewport_w: scroll_out.inner_rect.width(),
                last_selected: (query.active_pinned, query.selected_output),
                initialized: true,
            },
        );
    });
}

fn pane_tab(ui: &mut Ui, name: &str, selected: bool) -> Response {
    let label = text(
        name,
        12.5,
        if selected {
            palette().accent
        } else {
            palette().muted
        },
    );
    ui.add(
        Button::new(if selected { label.strong() } else { label })
            .fill(if selected {
                palette().soft
            } else {
                Color32::TRANSPARENT
            })
            .stroke(Stroke::NONE)
            .corner_radius(4),
    )
}

fn format_history_age(ts: u64) -> String {
    if ts == 0 {
        return String::new();
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let diff = now.saturating_sub(ts);
    if diff < 60 {
        return msg!("{diff}s ago", "{diff}秒前");
    }
    if diff < 3600 {
        let mins = diff / 60;
        return msg!("{mins}m ago", "{mins}分钟前");
    }
    if diff < 86_400 {
        let hrs = diff / 3600;
        return msg!("{hrs}h ago", "{hrs}小时前");
    }
    let days = diff / 86_400;
    msg!("{days}d ago", "{days}天前")
}

#[allow(clippy::too_many_arguments)]
fn history_view(
    ui: &mut Ui,
    history: &VecDeque<History>,
    history_filter: &mut String,
    history_conn_filter: &mut String,
    history_status_filter: &mut HistoryStatusFilter,
    profiles: &[Profile],
    actions: &mut Vec<Action>,
) {
    if history.is_empty() {
        empty(
            ui,
            Icon::Query,
            tr("No queries in history"),
            tr("Queries executed in this workspace appear here."),
        );
        return;
    }
    let mut distinct_conns: Vec<String> = Vec::new();
    for h in history {
        if !h.connection.is_empty() && !distinct_conns.contains(&h.connection) {
            distinct_conns.push(h.connection.clone());
        }
    }
    let bar = frame(palette().canvas, 10, 4).show(ui, |ui| {
        ui.horizontal(|ui| {
            icon(ui, Icon::Search, 13.0, palette().muted);
            ui.add(
                TextEdit::singleline(history_filter)
                    .hint_text(tr("Filter SQL, connection, or schema…"))
                    .desired_width(220.0),
            );
            if !history_filter.is_empty()
                && button(ui, Some(Icon::Close), "", ButtonKind::Ghost)
                    .on_hover_text(tr("Clear filter"))
                    .clicked()
            {
                history_filter.clear();
            }
            ui.separator();
            ComboBox::from_id_salt("history_conn_filter")
                .width(130.0)
                .selected_text(if history_conn_filter.is_empty() {
                    tr("All connections").to_owned()
                } else {
                    history_conn_filter.clone()
                })
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(history_conn_filter.is_empty(), tr("All connections"))
                        .clicked()
                    {
                        history_conn_filter.clear();
                    }
                    for conn in &distinct_conns {
                        if ui
                            .selectable_label(history_conn_filter == conn, conn)
                            .clicked()
                        {
                            *history_conn_filter = conn.clone();
                        }
                    }
                });
            ui.separator();
            for (st, lbl) in [
                (HistoryStatusFilter::All, tr("All")),
                (HistoryStatusFilter::Success, tr("Succeeded")),
                (HistoryStatusFilter::Error, tr("Errors")),
            ] {
                if ui
                    .selectable_label(*history_status_filter == st, lbl)
                    .clicked()
                {
                    *history_status_filter = st;
                }
            }
        });
    });
    ui.painter().hline(
        bar.response.rect.x_range(),
        bar.response.rect.bottom() - 0.5,
        Stroke::new(1.0_f32, palette().border),
    );
    let needle = history_filter.trim().to_lowercase();
    let matches_text = |hay: &str| {
        if needle.is_empty() {
            return true;
        }
        if hay.is_ascii() && needle.is_ascii() {
            let nb = needle.as_bytes();
            return hay
                .as_bytes()
                .windows(nb.len())
                .any(|w| w.eq_ignore_ascii_case(nb));
        }
        hay.to_lowercase().contains(&needle)
    };
    let filtered: Vec<usize> = history
        .iter()
        .enumerate()
        .filter(|(_, row)| {
            if !history_conn_filter.is_empty() && row.connection != *history_conn_filter {
                return false;
            }
            match *history_status_filter {
                HistoryStatusFilter::All => {}
                HistoryStatusFilter::Success if row.error => return false,
                HistoryStatusFilter::Error if !row.error => return false,
                _ => {}
            }
            needle.is_empty()
                || matches_text(&row.sql)
                || matches_text(&row.connection)
                || row.schema.as_deref().is_some_and(matches_text)
        })
        .map(|(idx, _)| idx)
        .collect();
    if filtered.is_empty() {
        empty(
            ui,
            Icon::Search,
            tr("No matching history"),
            tr("Try a different search keyword."),
        );
        return;
    }
    let row_height = 30.0;
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show_rows(ui, row_height, filtered.len(), |ui, range| {
            for visible_pos in range {
                let index = filtered[visible_pos];
                let row = &history[index];
                let bg = if visible_pos.is_multiple_of(2) {
                    palette().surface
                } else {
                    palette().stripe
                };
                ui.push_id(index, |ui| {
                    frame(bg, 12, 4).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            dot(
                                ui,
                                if row.error {
                                    palette().error
                                } else {
                                    palette().accent
                                },
                            );
                            let label = row
                                .sql
                                .lines()
                                .find(|line| !line.trim().is_empty())
                                .unwrap_or(tr("SQL query"));
                            let conn_label = match &row.schema {
                                Some(sc) if !sc.is_empty() => format!("{}/{sc}", row.connection),
                                _ => row.connection.clone(),
                            };
                            let rows_badge = if row.error {
                                Some((tr("Error").to_owned(), palette().error_bg, palette().error))
                            } else if let Some(n) = row.returned_rows {
                                Some((msg!("{n} rows", "{n} 行"), palette().soft, palette().accent))
                            } else {
                                row.affected_rows.map(|n| {
                                    (
                                        msg!("{n} affected", "影响 {n} 行"),
                                        palette().warn_bg,
                                        palette().warn,
                                    )
                                })
                            };
                            let age = format_history_age(row.timestamp);
                            let width = (ui.available_width() - 470.0).max(110.0);
                            let hover = format!(
                                "{}\n\n{} · {} · {}",
                                row.sql,
                                conn_label,
                                elapsed(row.elapsed),
                                age
                            );
                            ui.add_sized(
                                [width, 22.0],
                                Label::new(text(label, 12.5, palette().ink).monospace()).truncate(),
                            )
                            .on_hover_text(hover);
                            ui.add_sized(
                                [135.0, 22.0],
                                Label::new(text(&conn_label, 11.5, palette().muted)).truncate(),
                            )
                            .on_hover_text(&conn_label);
                            if let Some((badge, bg_c, fg_c)) = rows_badge {
                                pill(ui, &badge, bg_c, fg_c);
                            }
                            ui.add_sized(
                                [54.0, 22.0],
                                Label::new(text(elapsed(row.elapsed), 11.5, palette().muted)),
                            );
                            if !age.is_empty() {
                                ui.add_sized(
                                    [56.0, 22.0],
                                    Label::new(text(age, 11.0, palette().muted)),
                                );
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if row.reopen
                                    && profiles.iter().any(|p| p.id == row.profile_id)
                                    && button(ui, Some(Icon::Open), tr("Open"), ButtonKind::Ghost)
                                        .on_hover_text(tr("Open in a new tab"))
                                        .clicked()
                                {
                                    actions.push(Action::QueryWith(
                                        row.profile_id.clone(),
                                        row.sql.clone(),
                                    ));
                                }
                                if row.reopen
                                    && button(ui, None, tr("Insert"), ButtonKind::Ghost)
                                        .on_hover_text(tr("Load into current tab"))
                                        .clicked()
                                {
                                    actions.push(Action::InsertSql(row.sql.clone()));
                                }
                                if button(ui, Some(Icon::Copy), "", ButtonKind::Ghost)
                                    .on_hover_text(tr("Copy"))
                                    .clicked()
                                {
                                    ui.ctx().copy_text(row.sql.clone());
                                }
                            });
                        });
                    });
                });
            }
        });
}

#[allow(clippy::too_many_arguments)]
fn output_view(
    ui: &mut Ui,
    tab: u64,
    query: &mut Query,
    can_query: bool,
    masking: Option<(&MaskingSettings, bool)>,
    actions: &mut Vec<Action>,
    settings: &Results,
) {
    let Some(report) = &query.report else {
        return;
    };
    let selected = query.selected_output;
    if let Some(error) = &report.failure {
        let diag = error.diagnosis();
        let copy_text = error.display_text();
        let resp = frame(palette().error_bg, 14, 10).show(ui, |ui| {
            ui.horizontal_top(|ui| {
                let text_width = (ui.available_width() - 40.0).max(140.0);
                ui.allocate_ui_with_layout(
                    vec2(text_width, 0.0),
                    Layout::top_down(Align::LEFT),
                    |ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            let code_badge = match error.code {
                                Some(code) => format!("ERROR {code}"),
                                None => tr("SQL ERROR").to_owned(),
                            };
                            pill(
                                ui,
                                &code_badge,
                                palette().error.linear_multiply(0.18),
                                palette().error,
                            );
                            if let Some(state) = &error.sql_state {
                                pill(
                                    ui,
                                    &format!("SQLSTATE {state}"),
                                    palette().surface,
                                    palette().muted,
                                );
                            }
                            if let Some((title, _)) = diag {
                                ui.label(text(tr(title), 13.5, palette().error).strong());
                            }
                        });
                        ui.add(
                            Label::new(
                                RichText::new(&error.message)
                                    .font(results_font_id(ui.ctx(), 12.5))
                                    .color(palette().ink),
                            )
                            .wrap()
                            .selectable(true),
                        );
                        if let Some((_, hint)) = diag {
                            ui.add(
                                Label::new(text(
                                    msg!("Hint: {}", "建议：{}", tr(hint)),
                                    12.0,
                                    palette().muted,
                                ))
                                .wrap()
                                .selectable(true),
                            );
                        }
                    },
                );
                ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
                    if button(ui, Some(Icon::Copy), "", ButtonKind::Ghost)
                        .on_hover_text(tr("Copy error"))
                        .clicked()
                    {
                        ui.ctx().copy_text(copy_text);
                    }
                });
            });
        });
        ui.painter().hline(
            resp.response.rect.x_range(),
            resp.response.rect.bottom() - 0.5,
            Stroke::new(1.0_f32, palette().error.linear_multiply(0.35)),
        );
    }
    match report.outputs.get(selected) {
        Some(db::Output::Grid(grid)) => {
            let selection = query.selections.entry(selected).or_default();
            selection.ensure_view(grid);
            let server_paging = report
                .server_page
                .filter(|_| selected == 0 && query.last_executed_sql.is_some());
            let paging = match server_paging {
                Some((page, page_size)) => grid::GridPaging {
                    row_offset: page.saturating_mul(page_size),
                    server_paged: true,
                },
                None => grid::GridPaging::default(),
            };

            let bar_height = 30.0;
            TopBottomPanel::bottom(Id::new((tab, selected, "result pagination")))
                .exact_height(bar_height)
                .frame(frame(palette().canvas, 10, 2))
                .show_inside(ui, |ui| {
                    let r = ui.max_rect();
                    ui.painter().hline(
                        r.x_range(),
                        r.top() + 0.5,
                        Stroke::new(1.0_f32, palette().border),
                    );
                    ui.horizontal_centered(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        if let Some((page, page_size)) = server_paging {
                            let can_prev = can_query && page > 0;
                            let can_next = can_query && grid.more_rows;
                            let total_pages = query
                                .total_row_count
                                .map(|total| (total as usize).div_ceil(page_size.max(1)).max(1));

                            if ui
                                .add_enabled_ui(can_prev, |ui| {
                                    button(ui, None, "|<", ButtonKind::Ghost)
                                })
                                .inner
                                .on_hover_text(tr("First page"))
                                .clicked()
                            {
                                actions.push(Action::QueryPage {
                                    tab,
                                    page: 0,
                                    page_size,
                                });
                            }
                            if ui
                                .add_enabled_ui(can_prev, |ui| {
                                    button(ui, None, "<", ButtonKind::Ghost)
                                })
                                .inner
                                .on_hover_text(tr("Previous page"))
                                .clicked()
                            {
                                actions.push(Action::QueryPage {
                                    tab,
                                    page: page.saturating_sub(1),
                                    page_size,
                                });
                            }
                            let page_label = match total_pages {
                                Some(tp) => msg!("Page {} / {}", "第 {} / {} 页", page + 1, tp),
                                None => msg!("Page {}", "第 {} 页", page + 1),
                            };
                            ui.label(text(page_label, 12.0, palette().ink));
                            if ui
                                .add_enabled_ui(can_next, |ui| {
                                    button(ui, None, ">", ButtonKind::Ghost)
                                })
                                .inner
                                .on_hover_text(tr("Next page"))
                                .clicked()
                            {
                                actions.push(Action::QueryPage {
                                    tab,
                                    page: page + 1,
                                    page_size,
                                });
                            }
                            if let Some(tp) = total_pages {
                                let can_last = can_query && page + 1 < tp;
                                if ui
                                    .add_enabled_ui(can_last, |ui| {
                                        button(ui, None, ">|", ButtonKind::Ghost)
                                    })
                                    .inner
                                    .on_hover_text(tr("Last page"))
                                    .clicked()
                                {
                                    actions.push(Action::QueryPage {
                                        tab,
                                        page: tp.saturating_sub(1),
                                        page_size,
                                    });
                                }
                            }
                            ui.separator();
                            let jump_resp = ui.add(
                                TextEdit::singleline(&mut query.page_jump)
                                    .hint_text(tr("Go"))
                                    .desired_width(38.0),
                            );
                            if jump_resp.lost_focus()
                                && ui.input(|i| i.key_pressed(Key::Enter))
                                && can_query
                                && let Ok(target) = query.page_jump.trim().parse::<usize>()
                                && target >= 1
                            {
                                let max_p = total_pages.unwrap_or(usize::MAX);
                                let target_idx = target.min(max_p).saturating_sub(1);
                                query.page_jump.clear();
                                actions.push(Action::QueryPage {
                                    tab,
                                    page: target_idx,
                                    page_size,
                                });
                            }
                            ui.separator();
                            ui.label(text(tr("Per page"), 11.5, palette().muted));
                            let mut chosen = page_size;
                            ComboBox::from_id_salt(("server page size", tab, selected))
                                .width(66.0)
                                .selected_text(format!("{chosen}"))
                                .show_ui(ui, |ui| {
                                    for sz in [50usize, 100, 200, 500, 1000] {
                                        ui.selectable_value(&mut chosen, sz, format!("{sz}"));
                                    }
                                });
                            if chosen != page_size && can_query {
                                actions.push(Action::QueryPage {
                                    tab,
                                    page: 0,
                                    page_size: chosen,
                                });
                            }

                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if query.counting_rows {
                                    ui.spinner();
                                    ui.label(text(tr("Counting…"), 11.5, palette().muted));
                                } else if grid.more_rows && query.total_row_count.is_none() {
                                    if ui
                                        .add_enabled_ui(can_query, |ui| {
                                            button(ui, None, tr("Count total"), ButtonKind::Ghost)
                                        })
                                        .inner
                                        .clicked()
                                    {
                                        actions.push(Action::CountQueryRows(tab));
                                    }
                                    ui.separator();
                                }
                                let range_text = if grid.rows.is_empty() {
                                    tr("0 rows").to_owned()
                                } else {
                                    let start = page * page_size + 1;
                                    let end = page * page_size + grid.rows.len();
                                    if let Some(total) = query.total_row_count {
                                        msg!(
                                            "Rows {start}–{end} of {total}",
                                            "第 {start}–{end} 行 · 共 {total} 行"
                                        )
                                    } else if grid.more_rows {
                                        msg!(
                                            "Rows {start}–{end} (more available)",
                                            "第 {start}–{end} 行（还有更多）"
                                        )
                                    } else {
                                        msg!("Rows {start}–{end}", "第 {start}–{end} 行")
                                    }
                                };
                                ui.label(text(range_text, 11.5, palette().muted));
                            });
                        } else {
                            let total_visible = selection.visible_rows(grid.rows.len());
                            let (page, total_pages, start, end) =
                                selection.client_page_bounds(total_visible, settings.page_size);
                            let can_prev = page > 0;
                            let can_next = page + 1 < total_pages;

                            if ui
                                .add_enabled_ui(can_prev, |ui| {
                                    button(ui, None, "|<", ButtonKind::Ghost)
                                })
                                .inner
                                .on_hover_text(tr("First page"))
                                .clicked()
                            {
                                selection.set_page(0);
                            }
                            if ui
                                .add_enabled_ui(can_prev, |ui| {
                                    button(ui, None, "<", ButtonKind::Ghost)
                                })
                                .inner
                                .on_hover_text(tr("Previous page"))
                                .clicked()
                            {
                                selection.set_page(page.saturating_sub(1));
                            }
                            ui.label(text(
                                msg!("Page {} / {}", "第 {} / {} 页", page + 1, total_pages),
                                12.0,
                                palette().ink,
                            ));
                            if ui
                                .add_enabled_ui(can_next, |ui| {
                                    button(ui, None, ">", ButtonKind::Ghost)
                                })
                                .inner
                                .on_hover_text(tr("Next page"))
                                .clicked()
                            {
                                selection.set_page(page + 1);
                            }
                            if ui
                                .add_enabled_ui(can_next, |ui| {
                                    button(ui, None, ">|", ButtonKind::Ghost)
                                })
                                .inner
                                .on_hover_text(tr("Last page"))
                                .clicked()
                            {
                                selection.set_page(total_pages.saturating_sub(1));
                            }
                            ui.separator();
                            ui.label(text(tr("Per page"), 11.5, palette().muted));
                            let current_sz = selection.effective_page_size(settings.page_size);
                            let mut chosen = current_sz;
                            let selected_label = if chosen == 0 {
                                tr("All").to_owned()
                            } else {
                                format!("{chosen}")
                            };
                            ComboBox::from_id_salt(("client page size", tab, selected))
                                .width(66.0)
                                .selected_text(selected_label)
                                .show_ui(ui, |ui| {
                                    for sz in [50usize, 100, 200, 500, 1000] {
                                        ui.selectable_value(&mut chosen, sz, format!("{sz}"));
                                    }
                                    ui.selectable_value(&mut chosen, 0, tr("All"));
                                });
                            if chosen != current_sz {
                                selection.page_size = Some(chosen);
                                selection.set_page(0);
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let range_text = if total_visible == 0 {
                                    tr("0 rows").to_owned()
                                } else {
                                    msg!(
                                        "Rows {}–{} of {total_visible}",
                                        "第 {}–{} 行 · 共 {total_visible} 行",
                                        start + 1,
                                        end
                                    )
                                };
                                ui.label(text(range_text, 11.5, palette().muted));
                            });
                        }
                    });
                });

            CentralPanel::default()
                .frame(frame(palette().surface, 0, 0))
                .show_inside(ui, |ui| {
                    let extras = grid::GridExtras {
                        masking,
                        foreign_keys: &[],
                        fk_profile: None,
                    };
                    grid::show_full(
                        ui,
                        (tab, selected),
                        grid,
                        selection,
                        paging,
                        None,
                        false,
                        &extras,
                        actions,
                        settings,
                    );
                });
        }
        Some(db::Output::Status {
            affected,
            warnings,
            insert_id,
            info,
        }) => {
            frame(palette().surface, 16, 14).show(ui, |ui| {
                ui.label(
                    text(
                        msg!("{affected} rows affected", "影响 {affected} 行"),
                        15.0,
                        palette().ink,
                    )
                    .strong(),
                );
                if *warnings > 0 {
                    ui.label(text(
                        msg!("{warnings} server warnings", "服务器返回 {warnings} 条警告"),
                        12.5,
                        palette().warn,
                    ));
                }
                if let Some(id) = insert_id {
                    ui.label(text(
                        msg!("Last insert ID · {id}", "最后插入的 ID · {id}"),
                        12.5,
                        palette().muted,
                    ));
                }
                if !info.is_empty() {
                    ui.label(text(info, 12.5, palette().muted));
                }
            });
        }
        None => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn inspector_view(
    ui: &mut Ui,
    tab: u64,
    profile_id: Option<&str>,
    inspector: &mut Inspector,
    session: Option<&Session>,
    read_only: bool,
    mask_eligible: bool,
    mask_revealed: bool,
    actions: &mut Vec<Action>,
    settings: &Preferences,
) {
    let online = session.is_some_and(|s| s.info.is_some());
    let busy = session.is_some_and(|s| s.running.is_some() || s.cancelling);
    let object = &inspector.object;
    let symbol = object_icon(object.kind);
    let header_resp = frame(palette().canvas, 12, 5).show(ui, |ui| {
        ui.horizontal(|ui| {
            icon(ui, symbol, 16.0, palette().accent);
            ui.add(
                Label::new(
                    text(
                        format!("{}.{}", object.schema, object.name),
                        14.0,
                        palette().ink,
                    )
                    .strong(),
                )
                .truncate(),
            )
            .on_hover_text(format!(
                "{} {}",
                tr(object.kind.keyword()),
                object.qualified()
            ));
            ui.separator();
            for (kind, name) in [
                (db::Inspection::Columns, tr("Columns")),
                (db::Inspection::Data, tr("Data preview")),
                (db::Inspection::Indexes, tr("Indexes")),
                (db::Inspection::ForeignKeys, tr("Foreign keys")),
                (db::Inspection::Triggers, tr("Triggers")),
                (db::Inspection::Stats, tr("Info")),
                (db::Inspection::Definition, tr("Definition")),
            ] {
                if kind.supported_by(object.kind)
                    && pane_tab(ui, name, inspector.kind == kind).clicked()
                {
                    actions.push(Action::Inspect(kind, false));
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let can_export =
                    matches!(inspector.results.get(&inspector.kind), Some(Load::Ready(_)))
                        && inspector.kind != db::Inspection::Definition;
                if can_export
                    && button(ui, Some(Icon::Export), tr("Export…"), ButtonKind::Outline).clicked()
                {
                    actions.push(Action::Export);
                }
                if inspector.kind == db::Inspection::Definition
                    && let Some(Load::Ready(grid)) = inspector.results.get(&inspector.kind)
                    && let Some(definition) = object.kind.definition(grid)
                {
                    if button(
                        ui,
                        Some(Icon::Copy),
                        tr("Copy definition"),
                        ButtonKind::Outline,
                    )
                    .clicked()
                    {
                        ui.ctx().copy_text(definition.text().to_owned());
                    }
                    if button(ui, Some(Icon::Search), tr("Find"), ButtonKind::Ghost)
                        .on_hover_text("Ctrl+F")
                        .clicked()
                    {
                        editor::open_definition_find(
                            ui.ctx(),
                            tab,
                            definition.text(),
                            &mut inspector.definition_find,
                        );
                    }
                }
                let has_staged_edits = !inspector.edits.is_empty();
                let refresh_enabled =
                    online && !(inspector.kind == db::Inspection::Data && has_staged_edits);
                if ui
                    .add_enabled_ui(refresh_enabled, |ui| {
                        button(ui, Some(Icon::Refresh), tr("Refresh"), ButtonKind::Ghost)
                    })
                    .inner
                    .on_disabled_hover_text(if has_staged_edits {
                        tr("Apply or discard staged table edits before refreshing.")
                    } else {
                        tr("Connection is offline")
                    })
                    .clicked()
                {
                    actions.push(Action::Inspect(inspector.kind, true));
                }
            });
        });
    });
    ui.painter().hline(
        header_resp.response.rect.x_range(),
        header_resp.response.rect.bottom() - 0.5,
        Stroke::new(1.0_f32, palette().border),
    );

    let editable_table = inspector.kind == db::Inspection::Data
        && object.kind == db::ObjectKind::Table
        && online
        && !read_only;

    if inspector.kind == db::Inspection::Data {
        let has_staged = !inspector.edits.is_empty();
        let data_bar = frame(palette().surface, 10, 4).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(text("WHERE", 11.5, palette().muted).monospace());
                let filter_resp = ui.add_enabled(
                    !has_staged,
                    TextEdit::singleline(&mut inspector.data_filter)
                        .hint_text(tr("e.g. id > 100"))
                        .desired_width(180.0),
                );
                ui.label(text("ORDER BY", 11.5, palette().muted).monospace());
                let order_resp = ui.add_enabled(
                    !has_staged,
                    TextEdit::singleline(&mut inspector.data_order)
                        .hint_text(tr("e.g. id DESC"))
                        .desired_width(130.0),
                );
                let enter = !has_staged
                    && (filter_resp.lost_focus() || order_resp.lost_focus())
                    && ui.input(|i| i.key_pressed(Key::Enter));
                if (ui
                    .add_enabled_ui(online && !has_staged, |ui| {
                        button(ui, None, tr("Apply"), ButtonKind::Outline)
                    })
                    .inner
                    .on_disabled_hover_text(if has_staged {
                        tr("Apply or discard staged edits before filtering.")
                    } else {
                        tr("Connection is offline")
                    })
                    .clicked()
                    || enter)
                    && online
                    && !has_staged
                {
                    inspector.data_page = 0;
                    actions.push(Action::Inspect(db::Inspection::Data, true));
                }
                if !has_staged
                    && (!inspector.data_filter.is_empty() || !inspector.data_order.is_empty())
                    && button(ui, Some(Icon::Close), "", ButtonKind::Ghost)
                        .on_hover_text(tr("Clear filter"))
                        .clicked()
                {
                    inspector.data_filter.clear();
                    inspector.data_order.clear();
                    inspector.data_page = 0;
                    actions.push(Action::Inspect(db::Inspection::Data, true));
                }
                if ui
                    .add_enabled_ui(online && !has_staged, |ui| {
                        button(
                            ui,
                            Some(Icon::Sparkles),
                            tr("AI filter"),
                            if inspector.nl_filter_open {
                                ButtonKind::Outline
                            } else {
                                ButtonKind::Ghost
                            },
                        )
                    })
                    .inner
                    .on_hover_text(tr(
                        "Describe a filter in natural language to generate a SQL WHERE condition",
                    ))
                    .clicked()
                {
                    inspector.nl_filter_open = !inspector.nl_filter_open;
                    inspector.nl_filter_error = None;
                }
                if mask_eligible {
                    let mask_label = if mask_revealed {
                        tr("Unmasked")
                    } else {
                        tr("Masked")
                    };
                    if pill(
                        ui,
                        mask_label,
                        if mask_revealed {
                            palette().error_bg
                        } else {
                            palette().warn_bg
                        },
                        if mask_revealed {
                            palette().error
                        } else {
                            palette().warn
                        },
                    )
                    .on_hover_text(tr("Toggle sensitive column masking for this tab"))
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                    {
                        actions.push(Action::ToggleMaskReveal(tab));
                    }
                }
                ui.separator();
                if pane_tab(ui, tr("Grid"), !inspector.data_form_view).clicked() {
                    inspector.data_form_view = false;
                }
                if pane_tab(ui, tr("Form"), inspector.data_form_view)
                    .on_hover_text(tr("Single-record vertical form view"))
                    .clicked()
                {
                    if let Some(sel) = inspector.selections.get_mut(&db::Inspection::Data) {
                        sel.sync_form_row_from_cursor();
                    }
                    inspector.data_form_view = true;
                }

                ui.separator();
                let page_size = inspector
                    .data_page_size
                    .unwrap_or(settings.results.preview_rows);
                let loaded_rows = match inspector.results.get(&db::Inspection::Data) {
                    Some(Load::Ready(g)) => g.rows.len(),
                    _ => 0,
                };
                let can_prev = online && !has_staged && inspector.data_page > 0;
                let can_next = online && !has_staged && loaded_rows >= page_size;
                if ui
                    .add_enabled_ui(can_prev, |ui| button(ui, None, "|<", ButtonKind::Ghost))
                    .inner
                    .on_hover_text(tr("First page"))
                    .clicked()
                {
                    inspector.data_page = 0;
                    actions.push(Action::Inspect(db::Inspection::Data, true));
                }
                if ui
                    .add_enabled_ui(can_prev, |ui| {
                        button(ui, None, tr("Prev"), ButtonKind::Ghost)
                    })
                    .inner
                    .clicked()
                {
                    inspector.data_page = inspector.data_page.saturating_sub(1);
                    actions.push(Action::Inspect(db::Inspection::Data, true));
                }
                ui.label(text(
                    msg!("Page {}", "第 {} 页", inspector.data_page + 1),
                    11.5,
                    palette().muted,
                ));
                if ui
                    .add_enabled_ui(can_next, |ui| {
                        button(ui, None, tr("Next"), ButtonKind::Ghost)
                    })
                    .inner
                    .clicked()
                {
                    inspector.data_page += 1;
                    actions.push(Action::Inspect(db::Inspection::Data, true));
                }
                let mut chosen = page_size;
                ui.add_enabled_ui(!has_staged, |ui| {
                    ComboBox::from_id_salt(("preview page size", tab))
                        .width(66.0)
                        .selected_text(format!("{chosen}"))
                        .show_ui(ui, |ui| {
                            for sz in [50usize, 100, 200, 500, 1000] {
                                ui.selectable_value(&mut chosen, sz, format!("{sz}"));
                            }
                        });
                });
                if chosen != page_size && online && !has_staged {
                    inspector.data_page_size = Some(chosen);
                    inspector.data_page = 0;
                    actions.push(Action::Inspect(db::Inspection::Data, true));
                }

                if editable_table
                    && let Some(Load::Ready(_)) = inspector.results.get(&db::Inspection::Data)
                {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if !inspector.edits.is_empty() {
                            if ui
                                .add_enabled_ui(!busy, |ui| {
                                    button(
                                        ui,
                                        None,
                                        &msg!(
                                            "Apply ({})",
                                            "提交 ({})",
                                            inspector.edits.change_count()
                                        ),
                                        ButtonKind::Primary,
                                    )
                                })
                                .inner
                                .clicked()
                            {
                                actions.push(Action::ReviewTableEdits);
                            }
                            if button(ui, None, tr("Discard"), ButtonKind::Ghost).clicked() {
                                inspector.edits.clear();
                            }
                        }
                        if button(ui, Some(Icon::Plus), tr("Add row"), ButtonKind::Outline)
                            .clicked()
                        {
                            actions.push(Action::AddTableRow);
                        }
                    });
                }
            });
        });
        ui.painter().hline(
            data_bar.response.rect.x_range(),
            data_bar.response.rect.bottom() - 0.5,
            Stroke::new(1.0_f32, palette().border),
        );
        if inspector.nl_filter_open {
            let nl_bar = frame(palette().canvas, 10, 4).show(ui, |ui| {
                ui.horizontal(|ui| {
                    icon(ui, Icon::Sparkles, 13.5, palette().accent);
                    let nl_busy = inspector.nl_filter_rx.is_some();
                    let resp = ui.add_enabled(
                        !nl_busy,
                        TextEdit::singleline(&mut inspector.nl_filter_prompt)
                            .hint_text(tr(
                                "e.g. orders from last 7 days with status paid and amount > 100",
                            ))
                            .desired_width((ui.available_width() - 120.0).max(160.0)),
                    );
                    let submit = (resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)))
                        || ui
                            .add_enabled_ui(
                                !nl_busy && !inspector.nl_filter_prompt.trim().is_empty(),
                                |ui| button(ui, None, tr("Generate WHERE"), ButtonKind::Primary),
                            )
                            .inner
                            .clicked();
                    if submit && !nl_busy && !inspector.nl_filter_prompt.trim().is_empty() {
                        actions.push(Action::NlFilterSubmit {
                            tab,
                            prompt: inspector.nl_filter_prompt.trim().to_owned(),
                        });
                    }
                    if nl_busy {
                        ui.spinner();
                    }
                });
                if let Some(err) = &inspector.nl_filter_error {
                    ui.label(text(err, 11.5, palette().error));
                }
            });
            ui.painter().hline(
                nl_bar.response.rect.x_range(),
                nl_bar.response.rect.bottom() - 0.5,
                Stroke::new(1.0_f32, palette().border),
            );
        }
    }

    CentralPanel::default()
        .frame(frame(palette().surface, 0, 0))
        .show_inside(ui, |ui| match inspector.results.get(&inspector.kind) {
            Some(Load::Ready(grid)) if inspector.kind == db::Inspection::Definition => {
                let Some(definition) = object.kind.definition(grid) else {
                    empty(
                        ui,
                        symbol,
                        tr("Definition unavailable"),
                        tr("MySQL did not return a definition for this account."),
                    );
                    return;
                };
                if matches!(definition, db::Cell::Truncated(_)) {
                    frame(palette().warn_bg, 12, 4).show(ui, |ui| {
                        ui.label(text(
                            tr("The server definition exceeded the display limit."),
                            12.0,
                            palette().warn,
                        ));
                    });
                }
                editor::show_definition(
                    ui,
                    tab,
                    definition.text(),
                    Some(object.schema.as_str()),
                    &mut inspector.definition_find,
                    &mut inspector.definition_scroll_to_caret,
                    actions,
                    &settings.editor,
                );
            }
            Some(Load::Ready(grid)) => {
                let page_size = inspector
                    .data_page_size
                    .unwrap_or(settings.results.preview_rows);
                let paging = if inspector.kind == db::Inspection::Data {
                    grid::GridPaging {
                        row_offset: inspector.data_page.saturating_mul(page_size),
                        server_paged: true,
                    }
                } else {
                    grid::GridPaging::default()
                };
                let mask_active =
                    inspector.kind == db::Inspection::Data && mask_eligible && !mask_revealed;
                let extras = grid::GridExtras {
                    masking: Some((&settings.masking, mask_active)),
                    foreign_keys: if inspector.kind == db::Inspection::Data {
                        &inspector.foreign_keys
                    } else {
                        &[]
                    },
                    fk_profile: (inspector.kind == db::Inspection::Data)
                        .then_some(profile_id)
                        .flatten(),
                };
                if inspector.kind == db::Inspection::Data && inspector.data_form_view {
                    let table_qual = object.qualified();
                    let no_bs = session.is_some_and(|s| s.no_backslash_escapes);
                    record_view::show(
                        ui,
                        record_view::RecordViewParams {
                            id_salt: tab.wrapping_mul(19),
                            grid,
                            selection: inspector.selections.entry(inspector.kind).or_default(),
                            field_filter: &mut inspector.form_filter,
                            edits: editable_table.then_some(&inspector.edits),
                            editable: editable_table,
                            table_name: Some(&table_qual),
                            masking: Some((&settings.masking, mask_active)),
                            no_backslash_escapes: no_bs,
                        },
                        actions,
                    );
                } else {
                    grid::show_full(
                        ui,
                        (tab, inspector.kind),
                        grid,
                        inspector.selections.entry(inspector.kind).or_default(),
                        paging,
                        editable_table.then_some(&inspector.edits),
                        editable_table,
                        &extras,
                        actions,
                        &settings.results,
                    );
                }
            }
            Some(Load::Loading) => {
                frame(palette().surface, 15, 12).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(tr("Loading object information…"));
                    });
                });
            }
            Some(Load::Error(error)) => {
                frame(palette().surface, 15, 12).show(ui, |ui| {
                    ui.label(text(error, 13.5, palette().error));
                });
            }
            None => empty(
                ui,
                symbol,
                tr("Object information unavailable"),
                if online {
                    tr("Select Refresh to load this view.")
                } else {
                    tr("Reconnect to load this view.")
                },
            ),
        });
}

pub fn elapsed(duration: Duration) -> String {
    if duration.as_millis() == 0 {
        "<1 ms".into()
    } else if duration.as_secs() == 0 {
        format!("{} ms", duration.as_millis())
    } else {
        format!("{:.2} s", duration.as_secs_f64())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(rows: usize) -> db::RunReport {
        db::RunReport {
            outputs: vec![db::Output::Grid(db::Grid {
                columns: vec!["Sample".into()],
                column_meta: Vec::new(),
                rows: (0..rows)
                    .map(|_| vec![db::Cell::Text("value".into())])
                    .collect(),
                total_rows: rows,
                truncated_cells: false,
                more_rows: false,
            })],
            failure: None,
            elapsed: Duration::ZERO,
            omitted_sets: 0,
            server_page: None,
            in_transaction: None,
            no_backslash_escapes: false,
        }
    }

    fn divider(shape: &Shape) -> Option<Pos2> {
        match shape {
            Shape::LineSegment {
                points: [start, end],
                stroke,
            } if (end.x - start.x - 30.0).abs() < 0.1 && stroke.width == 2.0 => {
                Some(start.lerp(*end, 0.5))
            }
            Shape::Vec(shapes) => shapes.iter().find_map(divider),
            _ => None,
        }
    }

    #[test]
    fn dragging_results_keeps_the_split_after_replacing_a_large_grid() {
        let ctx = Context::default();
        let mut settings = Preferences::default();
        settings.editor.syntax_check = false;
        let mut query = Query {
            schema: None,
            sql: "SELECT 1;".into(),
            last_executed_sql: None,
            path: None,
            crlf: false,
            has_bom: false,
            dirty: false,
            report: Some(report(2_000)),
            selected_output: 0,
            history: false,
            result_fraction: None,
            assist: Box::default(),
            selections: HashMap::new(),
            server_page: 0,
            server_page_size: None,
            total_row_count: None,
            counting_rows: false,
            page_jump: String::new(),
            dedicated: None,
            explain: Default::default(),
            result_view_mode: ResultViewMode::Grid,
            chart: Default::default(),
            form_filter: String::new(),
            split_mode: EditorSplit::None,
            split_ratio: 0.5,
            active_pane: EditorPane::Primary,
            secondary_sql: String::new(),
            secondary_assist: None,
            pinned_results: Vec::new(),
            active_pinned: None,
            next_pin_id: 1,
            timeout_override_secs: None,
        };
        let pointer = |pos, pressed| Event::PointerButton {
            pos,
            pressed,
            modifiers: Modifiers::NONE,
            button: PointerButton::Primary,
        };
        let render = |query: &mut Query, events, height| {
            let output = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, height))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        let mut history_filter = String::new();
                        let mut history_conn_filter = String::new();
                        let mut history_status_filter = HistoryStatusFilter::All;
                        query_view(
                            ui,
                            1,
                            "Query 1",
                            query,
                            Connections {
                                profiles: &[],
                                sessions: &HashMap::new(),
                                active: None,
                                settings: &settings,
                                snippets: &[],
                                has_diff_baseline: false,
                                mask_eligible: false,
                                mask_revealed: false,
                            },
                            &VecDeque::new(),
                            &mut history_filter,
                            &mut history_conn_filter,
                            &mut history_status_filter,
                            false,
                            &mut vec![],
                        );
                    });
                },
            );
            output
                .shapes
                .iter()
                .find_map(|shape| divider(&shape.shape))
                .unwrap()
        };
        let start = render(&mut query, vec![], 640.0);
        render(
            &mut query,
            vec![Event::PointerMoved(start), pointer(start, true)],
            640.0,
        );
        let up = start - vec2(0.0, 83.0);
        let moved = render(&mut query, vec![Event::PointerMoved(up)], 640.0);
        assert!((moved.y - up.y).abs() < 1.0, "{moved:?} != {up:?}");
        render(&mut query, vec![pointer(up, false)], 640.0);

        query.report = Some(report(4_000));
        let refreshed = render(&mut query, vec![], 640.0);
        assert!((refreshed.y - moved.y).abs() < 1.0);
        let fraction = query.result_fraction.unwrap();
        render(&mut query, vec![], 480.0);
        assert_eq!(query.result_fraction, Some(fraction));
        assert!((render(&mut query, vec![], 640.0).y - moved.y).abs() < 1.0);
    }

    #[test]
    fn drag_drop_sql_file_opens_deduplicated_and_shows_saved_vs_unsaved_state() {
        let ctx = Context::default();
        let mut app = App::new(&ctx);
        app.tabs.clear();
        let initial_tabs = app.tabs.len();

        let path = std::env::temp_dir().join(format!(
            "dockline_drop_test_long_filename_{}.sql",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::write(&path, "SELECT 42 AS answer;\n").unwrap();

        let mut drop_input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 640.0))),
            ..Default::default()
        };
        drop_input.dropped_files.push(DroppedFile {
            path: Some(path.clone()),
            ..Default::default()
        });
        let _ = ctx.run(drop_input, |ctx| {
            app.handle_dropped_files(ctx);
        });
        assert_eq!(app.tabs.len(), initial_tabs + 1);
        let opened_id = app.active;
        let opened = app.active_tab().expect("dropped SQL tab should be active");
        assert!(matches!(
            &opened.content,
            Content::Query(q) if q.path.as_deref() == Some(path.as_path()) && !q.dirty && q.sql == "SELECT 42 AS answer;\n"
        ));

        // Dropping the same file again should activate the existing tab without duplicating.
        let mut second_drop = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 640.0))),
            ..Default::default()
        };
        second_drop.dropped_files.push(DroppedFile {
            path: Some(path.clone()),
            ..Default::default()
        });
        let _ = ctx.run(second_drop, |ctx| {
            app.handle_dropped_files(ctx);
        });
        assert_eq!(app.tabs.len(), initial_tabs + 1);
        assert_eq!(app.active, opened_id);

        // Render clean saved file tab vs dirty tab and verify amber unsaved dot appears only when dirty.
        fn has_warn_circle(shape: &Shape, warn: Color32) -> bool {
            match shape {
                Shape::Circle(c) => c.fill == warn && c.radius >= 3.5,
                Shape::Vec(list) => list.iter().any(|s| has_warn_circle(s, warn)),
                _ => false,
            }
        }
        let clean_out = ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 640.0))),
                ..Default::default()
            },
            |ctx| {
                let mut actions = Vec::new();
                show(ctx, &mut app, &mut actions);
            },
        );
        let warn = palette().warn;
        assert!(
            !clean_out
                .shapes
                .iter()
                .any(|s| has_warn_circle(&s.shape, warn)),
            "clean saved tab should not show amber unsaved dot"
        );

        if let Some(q) = app.active_query() {
            q.dirty = true;
        }
        let dirty_out = ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 640.0))),
                ..Default::default()
            },
            |ctx| {
                let mut actions = Vec::new();
                show(ctx, &mut app, &mut actions);
            },
        );
        assert!(
            dirty_out
                .shapes
                .iter()
                .any(|s| has_warn_circle(&s.shape, warn)),
            "dirty tab should always paint amber unsaved indicator dot even for long filenames"
        );

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn vertical_split_editor_aligns_line_numbers_across_both_panes() {
        let ctx = Context::default();
        let mut app = App::new(&ctx);
        app.tabs.clear();
        app.new_query("SELECT 1;\nSELECT 2;\n".into(), None, None);
        if let Some(q) = app.active_query() {
            q.split_mode = EditorSplit::Vertical;
            q.secondary_sql = "SELECT 1;\nSELECT 2;\n".into();
        }
        let mut run_once = || {
            ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 720.0))),
                    ..Default::default()
                },
                |ctx| {
                    let mut actions = Vec::new();
                    show(ctx, &mut app, &mut actions);
                },
            )
        };
        let _ = run_once();
        let out = run_once();

        fn collect_text_positions(shape: &Shape, needle: &str, out: &mut Vec<Pos2>) {
            match shape {
                Shape::Text(t) if t.galley.text() == needle => out.push(t.pos),
                Shape::Vec(list) => {
                    for s in list {
                        collect_text_positions(s, needle, out);
                    }
                }
                _ => {}
            }
        }
        let mut line1_positions = Vec::new();
        for cs in &out.shapes {
            collect_text_positions(&cs.shape, "1", &mut line1_positions);
        }
        line1_positions.sort_by(|a, b| a.x.total_cmp(&b.x));
        assert!(
            line1_positions.len() >= 2,
            "expected line number '1' in both split panes, found {line1_positions:?}"
        );
        let left_y = line1_positions[0].y;
        let right_y = line1_positions[line1_positions.len() - 1].y;
        assert!(
            (left_y - right_y).abs() < 0.5,
            "vertical split line 1 must align vertically: left_y={left_y}, right_y={right_y}"
        );
    }

    fn test_query(report: db::RunReport) -> Query {
        Query {
            schema: None,
            sql: "SELECT 1;".into(),
            last_executed_sql: None,
            path: None,
            crlf: false,
            has_bom: false,
            dirty: false,
            report: Some(report),
            selected_output: 0,
            history: false,
            result_fraction: None,
            assist: Box::default(),
            selections: HashMap::new(),
            server_page: 0,
            server_page_size: None,
            total_row_count: None,
            counting_rows: false,
            page_jump: String::new(),
            dedicated: None,
            explain: Default::default(),
            result_view_mode: ResultViewMode::Grid,
            chart: Default::default(),
            form_filter: String::new(),
            split_mode: EditorSplit::None,
            split_ratio: 0.5,
            active_pane: EditorPane::Primary,
            secondary_sql: String::new(),
            secondary_assist: None,
            pinned_results: Vec::new(),
            active_pinned: None,
            next_pin_id: 1,
            timeout_override_secs: None,
        }
    }

    fn multi_report(count: usize, omitted_sets: usize) -> db::RunReport {
        db::RunReport {
            outputs: (0..count)
                .map(|i| {
                    db::Output::Grid(db::Grid {
                        columns: vec!["id".into()],
                        column_meta: Vec::new(),
                        rows: vec![vec![db::Cell::Text(format!("{i}"))]],
                        total_rows: i + 1,
                        truncated_cells: false,
                        more_rows: false,
                    })
                })
                .collect(),
            failure: None,
            elapsed: Duration::from_millis(12),
            omitted_sets,
            server_page: None,
            in_transaction: None,
            no_backslash_escapes: false,
        }
    }

    fn collect_clipped_texts(output: &FullOutput) -> Vec<(String, Rect)> {
        fn walk(shape: &Shape, clip: Rect, out: &mut Vec<(String, Rect)>) {
            match shape {
                Shape::Text(t) => {
                    let rect = Rect::from_min_size(t.pos, t.galley.size()).intersect(clip);
                    if rect.is_positive() {
                        out.push((t.galley.text().to_owned(), rect));
                    }
                }
                Shape::Vec(list) => {
                    for s in list {
                        walk(s, clip, out);
                    }
                }
                _ => {}
            }
        }
        let mut texts = Vec::new();
        for cs in &output.shapes {
            walk(&cs.shape, cs.clip_rect, &mut texts);
        }
        texts
    }

    fn render_query_frame(
        ctx: &Context,
        query: &mut Query,
        width: f32,
        events: Vec<Event>,
    ) -> FullOutput {
        let mut settings = Preferences::default();
        settings.editor.syntax_check = false;
        ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 640.0))),
                events,
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    let mut history_filter = String::new();
                    let mut history_conn_filter = String::new();
                    let mut history_status_filter = HistoryStatusFilter::All;
                    query_view(
                        ui,
                        1,
                        "Query 1",
                        query,
                        Connections {
                            profiles: &[],
                            sessions: &HashMap::new(),
                            active: None,
                            settings: &settings,
                            snippets: &[],
                            has_diff_baseline: true,
                            mask_eligible: false,
                            mask_revealed: false,
                        },
                        &VecDeque::new(),
                        &mut history_filter,
                        &mut history_conn_filter,
                        &mut history_status_filter,
                        false,
                        &mut vec![],
                    );
                });
            },
        )
    }

    fn test_ctx() -> Context {
        let ctx = Context::default();
        apply(
            &ctx,
            crate::preferences::Theme::Light,
            crate::preferences::Accent::Teal,
        );
        ctx
    }

    fn click_pos(ctx: &Context, query: &mut Query, width: f32, pos: Pos2) -> FullOutput {
        let btn = |pressed| Event::PointerButton {
            pos,
            pressed,
            modifiers: Modifiers::NONE,
            button: PointerButton::Primary,
        };
        let _ = render_query_frame(ctx, query, width, vec![Event::PointerMoved(pos), btn(true)]);
        let _ = render_query_frame(ctx, query, width, vec![btn(false)]);
        render_query_frame(ctx, query, width, vec![])
    }

    #[test]
    fn many_result_sets_never_overlap_action_buttons_or_overflow_controls() {
        let ctx = test_ctx();
        let mut query = test_query(multi_report(24, 3));

        // Run two frames so cached layout measurements settle.
        let _ = render_query_frame(&ctx, &mut query, 1100.0, vec![]);
        let out = render_query_frame(&ctx, &mut query, 1100.0, vec![]);
        let texts = collect_clipped_texts(&out);

        let find_rect = |needle: &str| -> Rect {
            texts
                .iter()
                .find(|(t, _)| t == needle)
                .map(|(_, r)| *r)
                .unwrap_or_else(|| panic!("expected text '{needle}' in output"))
        };

        let export_rect = find_rect(tr("Export…"));
        let pin_rect = find_rect(tr("Pin tab"));
        let baseline_rect = find_rect(tr("Baseline"));
        let diff_rect = find_rect(tr("Diff"));
        let picker_rect = find_rect("1/24+");

        let result_prefix = format!("{} ", tr("Result"));
        let visible_result_tabs: Vec<&(String, Rect)> = texts
            .iter()
            .filter(|(t, _)| t.starts_with(&result_prefix))
            .collect();
        assert!(
            !visible_result_tabs.is_empty(),
            "expected visible result set tabs"
        );

        let action_rects = [export_rect, pin_rect, baseline_rect, diff_rect];
        for (label, tab_rect) in &visible_result_tabs {
            for action_rect in action_rects {
                assert!(
                    !tab_rect.intersects(action_rect),
                    "result tab '{label}' {tab_rect:?} overlapped action button {action_rect:?}"
                );
            }
            assert!(
                tab_rect.top() >= export_rect.bottom() - 1.0,
                "result tab '{label}' should sit on its own row below primary actions: tab={tab_rect:?}, export={export_rect:?}"
            );
            assert!(
                tab_rect.right() <= picker_rect.left() - 20.0,
                "result tab '{label}' {tab_rect:?} must be clipped strictly left of overflow controls (picker={picker_rect:?})"
            );
        }
        assert!(
            picker_rect.right() <= 1100.0,
            "picker button should fit cleanly inside viewport: {picker_rect:?}"
        );
    }

    #[test]
    fn result_strip_scrolls_horizontally_on_mouse_wheel_and_picker_jump() {
        let ctx = test_ctx();
        let mut query = test_query(multi_report(24, 0));

        let _ = render_query_frame(&ctx, &mut query, 900.0, vec![]);
        let out = render_query_frame(&ctx, &mut query, 900.0, vec![]);
        let texts = collect_clipped_texts(&out);
        let tab1_title = format!("{} 1", tr("Result"));
        let tab1_rect = texts
            .iter()
            .find(|(t, _)| t == &tab1_title)
            .map(|(_, r)| *r)
            .expect("Result 1 should be visible initially");

        // Hover over the result strip and turn the vertical mouse wheel downward.
        let hover_pos = tab1_rect.center();
        let _ = render_query_frame(
            &ctx,
            &mut query,
            900.0,
            vec![
                Event::PointerMoved(hover_pos),
                Event::MouseWheel {
                    unit: MouseWheelUnit::Point,
                    delta: vec2(0.0, -320.0),
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        let after_wheel = render_query_frame(&ctx, &mut query, 900.0, vec![]);
        let wheel_state = ctx
            .data(|d| d.get_temp::<ResultStripState>(Id::new((1u64, "result_strip_state"))))
            .expect("strip state should be recorded");
        assert!(
            wheel_state.offset_x > 10.0,
            "vertical wheel over overflowing strip should scroll horizontally, offset_x={}",
            wheel_state.offset_x
        );

        // Click the right scroll arrow button (positioned immediately left of the picker button)
        // to scroll further right so Result 1 and Result 2 move completely out of view.
        let picker_rect = collect_clipped_texts(&after_wheel)
            .into_iter()
            .find(|(t, _)| t == "1/24")
            .map(|(_, r)| r)
            .expect("picker button should be visible");
        let right_arrow_pos = pos2(picker_rect.left() - 20.0, picker_rect.center().y);
        let after_arrow = click_pos(&ctx, &mut query, 900.0, right_arrow_pos);
        let arrow_state = ctx
            .data(|d| d.get_temp::<ResultStripState>(Id::new((1u64, "result_strip_state"))))
            .expect("strip state should be recorded after arrow click");
        assert!(
            arrow_state.offset_x > wheel_state.offset_x + 100.0,
            "clicking right scroll arrow should advance horizontal offset: before={}, after={}",
            wheel_state.offset_x,
            arrow_state.offset_x
        );
        assert!(
            !collect_clipped_texts(&after_arrow)
                .iter()
                .any(|(t, _)| t == &tab1_title),
            "Result 1 should scroll out of view after clicking right arrow (offset_x={})",
            arrow_state.offset_x
        );

        // Open the picker menu and click Result 2 (currently scrolled off-screen to the left)
        // to verify jumping selects it and scrolls it back into view.
        let menu_out = click_pos(&ctx, &mut query, 900.0, picker_rect.center());
        let menu_texts = collect_clipped_texts(&menu_out);
        let target_prefix = format!("{} 2 ·", tr("Result"));
        let item_rect = menu_texts
            .iter()
            .find(|(t, _)| t.starts_with(&target_prefix))
            .map(|(_, r)| *r)
            .unwrap_or_else(|| {
                panic!("picker popup should list '{target_prefix}', got {menu_texts:?}")
            });
        assert!(
            item_rect.right() <= 900.0,
            "picker popup should stay inside viewport: {item_rect:?}"
        );
        let jumped = click_pos(&ctx, &mut query, 900.0, item_rect.center());
        assert_eq!(query.selected_output, 1);
        let tab2_title = format!("{} 2", tr("Result"));
        assert!(
            collect_clipped_texts(&jumped)
                .iter()
                .any(|(t, _)| t == &tab2_title),
            "jumping via picker should scroll Result 2 back into the visible strip"
        );
    }

    #[test]
    fn narrow_primary_header_wraps_instead_of_overlapping_view_tabs() {
        let ctx = test_ctx();
        let mut query = test_query(report(10));

        // Wide viewport: single row, zero overlap, no secondary strip for a single result set.
        let wide = render_query_frame(&ctx, &mut query, 1200.0, vec![]);
        let wide_texts = collect_clipped_texts(&wide);
        let wide_history = wide_texts
            .iter()
            .find(|(t, _)| t == tr("History"))
            .map(|(_, r)| *r)
            .unwrap();
        let wide_export = wide_texts
            .iter()
            .find(|(t, _)| t == tr("Export…"))
            .map(|(_, r)| *r)
            .unwrap();
        assert!(
            (wide_history.center().y - wide_export.center().y).abs() < 3.0,
            "single result at wide width should stay on one row: history={wide_history:?}, export={wide_export:?}"
        );
        assert!(
            wide_history.right() < wide_export.left(),
            "wide row should have no overlap"
        );

        // Narrow viewport: right controls wrap below view tabs instead of colliding.
        let narrow = render_query_frame(&ctx, &mut query, 620.0, vec![]);
        let narrow_texts = collect_clipped_texts(&narrow);
        let narrow_history = narrow_texts
            .iter()
            .find(|(t, _)| t == tr("History"))
            .map(|(_, r)| *r)
            .unwrap();
        let narrow_export = narrow_texts
            .iter()
            .find(|(t, _)| t == tr("Export…"))
            .map(|(_, r)| *r)
            .unwrap();
        let narrow_baseline = narrow_texts
            .iter()
            .find(|(t, _)| t == tr("Baseline"))
            .map(|(_, r)| *r)
            .unwrap();
        assert!(
            !narrow_history.intersects(narrow_baseline)
                && !narrow_history.intersects(narrow_export),
            "narrow header must not overlap view tabs with actions"
        );
        assert!(
            narrow_baseline.top() >= narrow_history.bottom(),
            "narrow header actions should wrap below view tabs: history={narrow_history:?}, baseline={narrow_baseline:?}"
        );
    }

    #[test]
    fn pinned_and_multi_result_tabs_never_overlap_pinned_controls() {
        let ctx = test_ctx();
        let mut query = test_query(multi_report(16, 0));
        let sample_grid = match &query.report.as_ref().unwrap().outputs[0] {
            db::Output::Grid(g) => g.clone(),
            _ => unreachable!(),
        };
        query.pinned_results.push(PinnedResult {
            id: 1,
            title: "Pinned Audit 1".into(),
            sql_preview: "SELECT 1".into(),
            elapsed: Duration::from_millis(5),
            grid: sample_grid,
            selection: grid::Selection::default(),
            view_mode: ResultViewMode::Grid,
            chart: Default::default(),
            form_filter: String::new(),
        });
        query.active_pinned = Some(1);

        let _ = render_query_frame(&ctx, &mut query, 1000.0, vec![]);
        let out = render_query_frame(&ctx, &mut query, 1000.0, vec![]);
        let texts = collect_clipped_texts(&out);
        let pinned_tab = texts
            .iter()
            .find(|(t, _)| t == "Pinned Audit 1")
            .map(|(_, r)| *r)
            .expect("pinned tab should be visible");
        let export_rect = texts
            .iter()
            .find(|(t, _)| t == tr("Export…"))
            .map(|(_, r)| *r)
            .expect("Export button should be visible");
        let grid_rect = texts
            .iter()
            .find(|(t, _)| t == tr("Grid"))
            .map(|(_, r)| *r)
            .expect("pinned Grid view switcher should be visible");

        assert!(
            !pinned_tab.intersects(export_rect) && !pinned_tab.intersects(grid_rect),
            "pinned tab {pinned_tab:?} must not overlap header controls"
        );
        assert!(
            pinned_tab.top() >= export_rect.bottom() - 1.0,
            "pinned tab should sit in the dedicated result strip below primary controls"
        );
    }

    fn make_tabs_app(ctx: &Context, count: usize) -> App {
        let mut app = App::new(ctx);
        app.tabs.clear();
        for i in 1..=count {
            app.tabs.push(super::super::Tab {
                id: i as u64,
                name: format!("Tab {i}"),
                profile: None,
                content: Content::Query(test_query(report(0))),
            });
        }
        app.active = 1;
        app.next = (count as u64) + 1;
        app
    }

    fn render_tabs_frame(
        ctx: &Context,
        app: &App,
        width: f32,
        events: Vec<Event>,
    ) -> (FullOutput, Vec<Action>) {
        let mut actions = Vec::new();
        let out = ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 400.0))),
                events,
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default()
                    .frame(frame(palette().surface, 0, 0))
                    .show(ctx, |ui| {
                        tabs(ui, app, &mut actions);
                    });
            },
        );
        (out, actions)
    }

    fn click_tabs_pos(
        ctx: &Context,
        app: &App,
        width: f32,
        pos: Pos2,
    ) -> (FullOutput, Vec<Action>) {
        let btn = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let mut all_actions = Vec::new();
        let (_, a1) = render_tabs_frame(ctx, app, width, vec![Event::PointerMoved(pos), btn(true)]);
        all_actions.extend(a1);
        let (_, a2) = render_tabs_frame(ctx, app, width, vec![btn(false)]);
        all_actions.extend(a2);
        let (out, a3) = render_tabs_frame(ctx, app, width, vec![]);
        all_actions.extend(a3);
        (out, all_actions)
    }

    #[test]
    fn workspace_tabs_scroll_horizontally_on_mouse_wheel_and_reveal_hidden_tabs() {
        let ctx = test_ctx();
        let app = make_tabs_app(&ctx, 18);

        let _ = render_tabs_frame(&ctx, &app, 900.0, vec![]);
        let (initial, _) = render_tabs_frame(&ctx, &app, 900.0, vec![]);
        let texts = collect_clipped_texts(&initial);

        let tab1_rect = texts
            .iter()
            .find(|(t, _)| t == "Tab 1")
            .map(|(_, r)| *r)
            .expect("Tab 1 should be visible initially");
        let picker_rect = texts
            .iter()
            .find(|(t, _)| t == "1/18")
            .map(|(_, r)| *r)
            .expect("overflow tab picker '1/18' should be visible");
        let ai_rect = texts
            .iter()
            .find(|(t, _)| t == "AI")
            .map(|(_, r)| *r)
            .expect("AI button should be visible");
        assert!(
            picker_rect.right() < ai_rect.left(),
            "overflow picker should stay to the left of + and AI: picker={picker_rect:?}, ai={ai_rect:?}"
        );
        assert!(
            !texts.iter().any(|(t, _)| t == "Tab 18"),
            "Tab 18 should initially be scrolled off-screen to the right"
        );

        // Hover over the tab bar and roll the vertical mouse wheel downward to scroll right.
        let hover_pos = tab1_rect.center();
        let _ = render_tabs_frame(
            &ctx,
            &app,
            900.0,
            vec![
                Event::PointerMoved(hover_pos),
                Event::MouseWheel {
                    unit: MouseWheelUnit::Point,
                    delta: vec2(0.0, -360.0),
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        let _ = render_tabs_frame(&ctx, &app, 900.0, vec![]);
        let state_after_down = ctx
            .data(|d| d.get_temp::<WorkTabStripState>(Id::new("work_tab_strip_state")))
            .expect("tab strip state should be stored");
        assert!(
            state_after_down.offset_x > 10.0,
            "vertical wheel downward should scroll tabs right, offset_x={}",
            state_after_down.offset_x
        );

        // Keep scrolling right with the vertical mouse wheel until Tab 18 becomes visible and clickable.
        let mut last_out = initial;
        for _ in 0..8 {
            let _ = render_tabs_frame(
                &ctx,
                &app,
                900.0,
                vec![
                    Event::PointerMoved(hover_pos),
                    Event::MouseWheel {
                        unit: MouseWheelUnit::Point,
                        delta: vec2(0.0, -360.0),
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
            let (out, _) = render_tabs_frame(&ctx, &app, 900.0, vec![]);
            last_out = out;
        }
        let tab18_rect = collect_clipped_texts(&last_out)
            .into_iter()
            .find(|(t, _)| t == "Tab 18")
            .map(|(_, r)| r)
            .expect("Tab 18 should become visible after wheel scrolling right");
        assert!(
            tab18_rect.right() <= picker_rect.left(),
            "Tab 18 should be cleanly inside the scroll viewport"
        );

        // Click the newly revealed Tab 18 and confirm it emits Action::Activate(18).
        let (_, click_actions) = click_tabs_pos(&ctx, &app, 900.0, tab18_rect.center());
        assert!(
            click_actions
                .iter()
                .any(|a| matches!(a, Action::Activate(18))),
            "clicking revealed Tab 18 should activate it (actions len={})",
            click_actions.len()
        );

        // Roll wheel upward to scroll back left.
        let offset_before_up = ctx
            .data(|d| d.get_temp::<WorkTabStripState>(Id::new("work_tab_strip_state")))
            .unwrap()
            .offset_x;
        let _ = render_tabs_frame(
            &ctx,
            &app,
            900.0,
            vec![
                Event::PointerMoved(hover_pos),
                Event::MouseWheel {
                    unit: MouseWheelUnit::Point,
                    delta: vec2(0.0, 420.0),
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        let _ = render_tabs_frame(&ctx, &app, 900.0, vec![]);
        let offset_after_up = ctx
            .data(|d| d.get_temp::<WorkTabStripState>(Id::new("work_tab_strip_state")))
            .unwrap()
            .offset_x;
        assert!(
            offset_after_up < offset_before_up - 10.0,
            "vertical wheel upward should scroll tabs left: before={offset_before_up}, after={offset_after_up}"
        );
    }

    #[test]
    fn workspace_tabs_auto_scroll_on_active_change_and_picker_jump() {
        let ctx = test_ctx();
        let mut app = make_tabs_app(&ctx, 18);

        let _ = render_tabs_frame(&ctx, &app, 900.0, vec![]);
        let _ = render_tabs_frame(&ctx, &app, 900.0, vec![]);

        // Activating an off-screen tab (e.g. new tab / Ctrl+Shift+Tab / sidebar open) scrolls it into view.
        app.active = 18;
        let _ = render_tabs_frame(&ctx, &app, 900.0, vec![]);
        let (after_activate, _) = render_tabs_frame(&ctx, &app, 900.0, vec![]);
        let texts = collect_clipped_texts(&after_activate);
        assert!(
            texts.iter().any(|(t, _)| t == "Tab 18"),
            "activating off-screen Tab 18 should auto-scroll it into view"
        );
        assert!(
            !texts.iter().any(|(t, _)| t == "Tab 1"),
            "Tab 1 should be scrolled out of view when Tab 18 is revealed"
        );

        // Clicking the left arrow scrolls back toward earlier tabs.
        let picker_rect = texts
            .iter()
            .find(|(t, _)| t == "18/18")
            .map(|(_, r)| *r)
            .expect("picker button '18/18' should be visible");
        let offset_before_arrow = ctx
            .data(|d| d.get_temp::<WorkTabStripState>(Id::new("work_tab_strip_state")))
            .unwrap()
            .offset_x;
        // Left arrow sits immediately left of right arrow (22px) + gap (2px) + gap (3px) before picker.
        let left_arrow_pos = pos2(picker_rect.left() - 40.0, picker_rect.center().y);
        let _ = click_tabs_pos(&ctx, &app, 900.0, left_arrow_pos);
        let offset_after_arrow = ctx
            .data(|d| d.get_temp::<WorkTabStripState>(Id::new("work_tab_strip_state")))
            .unwrap()
            .offset_x;
        assert!(
            offset_after_arrow < offset_before_arrow - 100.0,
            "clicking left arrow should decrease offset: before={offset_before_arrow}, after={offset_after_arrow}"
        );

        // Open the all-tabs picker popup and jump directly to Tab 2 (currently off-screen).
        let (menu_out, _) = click_tabs_pos(&ctx, &app, 900.0, picker_rect.center());
        let tab2_item = collect_clipped_texts(&menu_out)
            .into_iter()
            .find(|(t, _)| t == "Tab 2")
            .map(|(_, r)| r)
            .expect("picker popup should list Tab 2");
        let (_, jump_actions) = click_tabs_pos(&ctx, &app, 900.0, tab2_item.center());
        assert!(
            jump_actions
                .iter()
                .any(|a| matches!(a, Action::Activate(2))),
            "clicking Tab 2 in picker should activate Tab 2 (actions len={})",
            jump_actions.len()
        );
        app.active = 2;
        let (after_jump, _) = render_tabs_frame(&ctx, &app, 900.0, vec![]);
        assert!(
            collect_clipped_texts(&after_jump)
                .iter()
                .any(|(t, _)| t == "Tab 2"),
            "jumping via picker should scroll Tab 2 back into the visible strip"
        );
    }

    #[test]
    fn workspace_tabs_touchpad_vertical_scroll_with_small_horizontal_jitter() {
        let ctx = test_ctx();
        let app = make_tabs_app(&ctx, 18);

        let _ = render_tabs_frame(&ctx, &app, 900.0, vec![]);
        let (initial, _) = render_tabs_frame(&ctx, &app, 900.0, vec![]);
        let tab1_rect = collect_clipped_texts(&initial)
            .into_iter()
            .find(|(t, _)| t == "Tab 1")
            .map(|(_, r)| r)
            .unwrap();

        let _ = render_tabs_frame(
            &ctx,
            &app,
            900.0,
            vec![
                Event::PointerMoved(tab1_rect.center()),
                Event::MouseWheel {
                    unit: MouseWheelUnit::Point,
                    delta: vec2(-0.5, -240.0),
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        let _ = render_tabs_frame(&ctx, &app, 900.0, vec![]);
        let state = ctx
            .data(|d| d.get_temp::<WorkTabStripState>(Id::new("work_tab_strip_state")))
            .unwrap();
        assert!(
            state.offset_x > 20.0,
            "dominant vertical touchpad scroll with slight x jitter should still scroll tabs horizontally, offset_x={}",
            state.offset_x
        );
    }

    #[test]
    fn workspace_tabs_without_overflow_hide_overflow_controls() {
        let ctx = test_ctx();
        let app = make_tabs_app(&ctx, 3);

        let _ = render_tabs_frame(&ctx, &app, 900.0, vec![]);
        let (out, _) = render_tabs_frame(&ctx, &app, 900.0, vec![]);
        let texts = collect_clipped_texts(&out);
        assert!(texts.iter().any(|(t, _)| t == "Tab 1"));
        assert!(texts.iter().any(|(t, _)| t == "Tab 3"));
        assert!(
            !texts.iter().any(|(t, _)| t == "1/3"),
            "non-overflowing tab bar should not show overflow picker"
        );
    }
}
