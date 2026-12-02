use super::locale::{msg, tr};
use super::{
    Action, App, Content, History, Inspector, Load, Query, Session, editor, grid, style::*,
};
use crate::{
    db,
    preferences::{Preferences, Results},
    profiles::Profile,
};
use eframe::egui::*;
use std::{
    collections::{HashMap, VecDeque},
    time::Duration,
};

pub fn footer(ctx: &Context, app: &App) {
    TopBottomPanel::bottom("app status")
        .exact_height(29.0)
        .frame(frame(palette().surface, 15, 0))
        .show(ctx, |ui| {
            ui.add_space(5.0);
            ui.horizontal(|ui| {
                let active = app.active_tab().and_then(|tab| tab.profile.as_ref());
                let session = active.and_then(|id| app.sessions.get(id));
                let info = session.and_then(|session| session.info.as_ref());
                dot(
                    ui,
                    if info.is_some() {
                        palette().accent
                    } else {
                        palette().muted
                    },
                );
                let state = if let Some(info) = info {
                    msg!(
                        "MySQL {}  ·  Session {}",
                        "MySQL {}  ·  会话 {}",
                        info.version,
                        info.id
                    )
                } else if session.is_some() {
                    tr("Connecting…").into()
                } else {
                    tr("No active session").into()
                };
                ui.label(text(state, 12.0, palette().muted));
                if let Some(job) = &app.lookup
                    && job.tab == app.active
                    && active == Some(&job.profile)
                {
                    ui.separator();
                    ui.add(
                        Label::new(text(
                            msg!("Looking up {}…", "正在查找 {}…", job.name),
                            12.0,
                            palette().muted,
                        ))
                        .truncate(),
                    );
                } else if let Some((message, is_error)) = &app.notice {
                    ui.separator();
                    ui.add(
                        Label::new(text(
                            message.as_str(),
                            12.0,
                            if *is_error {
                                palette().error
                            } else {
                                palette().muted
                            },
                        ))
                        .truncate(),
                    )
                    .on_hover_text(message);
                }
            });
        });
}

pub fn show(ctx: &Context, app: &mut App, actions: &mut Vec<Action>) {
    CentralPanel::default()
        .frame(frame(palette().canvas, 14, 13))
        .show(ctx, |ui| {
            tabs(ui, app, actions);
            ui.add_space(7.0);
            let Some(tab) = app.tabs.iter_mut().find(|tab| tab.id == app.active) else {
                CentralPanel::default()
                    .frame(
                        frame(palette().surface, 12, 12)
                            .stroke(Stroke::new(1.0_f32, palette().border))
                            .corner_radius(8),
                    )
                    .show_inside(ui, |ui| {
                        empty(
                            ui,
                            Icon::Query,
                            tr("No open query tabs"),
                            tr("Open a SQL file or create a new query."),
                        );
                    });
                return;
            };
            let session = tab.profile.as_deref().and_then(|id| app.sessions.get(id));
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
                    };
                    query_view(ui, tab.id, query, connections, &app.history, focus, actions);
                }
                Content::Object(inspector) => {
                    inspector_view(ui, tab.id, inspector, session, actions, &app.settings)
                }
            }
        });
}

fn tabs(ui: &mut Ui, app: &App, actions: &mut Vec<Action>) {
    ScrollArea::horizontal()
        .id_salt("work tabs")
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                for tab in &app.tabs {
                    ui.push_id(tab.id, |ui| {
                        let selected = tab.id == app.active;
                        let dirty = matches!(&tab.content, Content::Query(query) if query.dirty);
                        let symbol = match &tab.content {
                            Content::Query(_) => Icon::Query,
                            Content::Object(inspector) => object_icon(inspector.object.kind),
                        };
                        let title = if dirty {
                            format!("{}  •", tab.name)
                        } else {
                            tab.name.clone()
                        };
                        frame(
                            if selected {
                                palette().surface
                            } else {
                                palette().canvas
                            },
                            4,
                            1,
                        )
                        .corner_radius(6)
                        .stroke(Stroke::new(
                            1.0_f32,
                            if selected {
                                palette().border
                            } else {
                                Color32::TRANSPARENT
                            },
                        ))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 0.0;
                                let display: String = title.chars().take(32).collect();
                                let display = if display.len() < title.len() {
                                    format!("{display}…")
                                } else {
                                    display
                                };
                                let open = button(ui, Some(symbol), &display, ButtonKind::Ghost);
                                if open.on_hover_text(&tab.name).clicked() {
                                    actions.push(Action::Activate(tab.id));
                                }
                                if button(ui, Some(Icon::Close), "", ButtonKind::Ghost)
                                    .on_hover_text(tr("Close tab"))
                                    .clicked()
                                {
                                    actions.push(Action::Close(tab.id));
                                }
                            });
                        });
                    });
                }
            });
        });
}

struct Connections<'a> {
    profiles: &'a [Profile],
    sessions: &'a HashMap<String, Session>,
    active: Option<&'a str>,
    settings: &'a Preferences,
}

fn query_view(
    ui: &mut Ui,
    tab: u64,
    query: &mut Query,
    connections: Connections<'_>,
    history: &VecDeque<History>,
    focus: bool,
    actions: &mut Vec<Action>,
) {
    let session = connections
        .active
        .and_then(|id| connections.sessions.get(id));
    let info = session.and_then(|session| session.info.as_ref());
    let running = session.and_then(|s| s.running);
    let cancelling = session.is_some_and(|s| s.cancelling);
    let ctx = ui.ctx().clone();
    if connections.settings.editor.syntax_check {
        query.assist.poll(&ctx, &query.sql);
    }
    let (line, column) = editor::cursor(&ctx, tab, &query.sql);
    let possible =
        info.is_some() && running.is_none() && !cancelling && !query.sql.trim().is_empty();

    frame(palette().surface, 11, 5)
        .corner_radius(6)
        .stroke(Stroke::new(1.0_f32, palette().border))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let run = ui
                    .add_enabled_ui(possible, |ui| {
                        button(ui, Some(Icon::Play), tr("Run SQL"), ButtonKind::Primary)
                    })
                    .inner;
                if run
                    .on_hover_text(tr("Ctrl+Enter · Run the selection, or the whole tab"))
                    .clicked()
                {
                    actions.push(Action::Run);
                }
                if (running.is_some() || cancelling)
                    && let Some(id) = connections.active
                {
                    let stop = ui
                        .add_enabled_ui(
                            !cancelling && info.is_some_and(db::SessionInfo::can_cancel),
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
                        .on_hover_text(if info.is_some_and(db::SessionInfo::can_cancel) {
                            tr("Cancel the running SQL statement")
                        } else {
                            tr("This server does not expose session attributes to this account")
                        })
                        .clicked()
                    {
                        actions.push(Action::Cancel(id.into()));
                    }
                }
                ui.separator();
                if button(ui, None, tr("Format"), ButtonKind::Ghost)
                    .on_hover_text(tr("Ctrl+Shift+F · Format selection or entire tab"))
                    .clicked()
                {
                    editor::format(&ctx, tab, query);
                }
                let save = button(ui, Some(Icon::Save), tr("Save SQL"), ButtonKind::Ghost);
                if save.on_hover_text(tr("Ctrl+S · Save SQL file")).clicked() {
                    actions.push(Action::SaveFile(false));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let profile = connections
                        .profiles
                        .iter()
                        .find(|profile| Some(profile.id.as_str()) == connections.active);
                    let name = profile.map_or(tr("Select connection"), |p| p.name.as_str());
                    let name: String = name.chars().take(28).collect();
                    ui.add_enabled_ui(running != Some(tab), |ui| {
                        ComboBox::from_id_salt(("query connection", tab))
                            .width(139.0)
                            .selected_text(text(name, 13.0, palette().ink))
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
                            palette().accent
                        } else {
                            palette().muted
                        },
                    );
                });
            });
        });
    ui.add_space(7.0);

    let (editor_rect, result_rect) = query_split(
        ui,
        tab,
        &mut query.result_fraction,
        connections.settings.results.default_height,
    );
    let mut results = clipped_pane(ui, (tab, "results"), result_rect);
    CentralPanel::default()
        .frame(
            frame(palette().surface, 0, 0)
                .stroke(Stroke::new(1.0_f32, palette().border))
                .corner_radius(7),
        )
        .show_inside(&mut results, |ui| {
            frame(palette().surface, 11, 5).show(ui, |ui| {
                ui.horizontal(|ui| {
                    if pane_tab(ui, tr("Results"), !query.history).clicked() {
                        query.history = false;
                    }
                    if pane_tab(ui, tr("History"), query.history).clicked() {
                        query.history = true;
                    }
                    if !query.history {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let has_rows = matches!(
                                query
                                    .report
                                    .as_ref()
                                    .and_then(|report| report.outputs.get(query.selected_output)),
                                Some(db::Output::Grid(_))
                            );
                            if running != Some(tab)
                                && has_rows
                                && button(
                                    ui,
                                    Some(Icon::Export),
                                    tr("Export CSV…"),
                                    ButtonKind::Outline,
                                )
                                .clicked()
                            {
                                actions.push(Action::Export);
                            }
                            if let Some(report) = &query.report
                                && running != Some(tab)
                            {
                                ui.label(text(elapsed(report.elapsed), 12.0, palette().muted));
                            }
                        });
                    }
                });
            });
            ui.separator();
            if query.history {
                history_view(ui, history, connections.profiles, actions);
            } else if running == Some(tab) {
                ui.add_space(15.0);
                ui.horizontal(|ui| {
                    ui.add_space(15.0);
                    ui.spinner();
                    ui.label(tr("Waiting for MySQL…"));
                });
            } else if let Some(report) = &query.report {
                output_view(
                    ui,
                    tab,
                    report,
                    &mut query.selected_output,
                    &mut query.selections,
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
    CentralPanel::default()
        .frame(
            frame(palette().surface, 0, 0)
                .stroke(Stroke::new(1.0_f32, palette().border))
                .corner_radius(7),
        )
        .show_inside(&mut editor_pane, |ui| {
            TopBottomPanel::bottom("editor status")
                .exact_height(28.0)
                .frame(frame(palette().surface, 11, 0))
                .show_inside(ui, |ui| {
                    ui.add_space(5.0);
                    ui.horizontal(|ui| {
                        ui.label(text(
                            msg!("Ln {line}, Col {column}", "第 {line} 行，第 {column} 列"),
                            12.0,
                            palette().muted,
                        ));
                        ui.separator();
                        editor::status(ui, tab, query, connections.settings.editor.syntax_check);
                    });
                });
            editor::show(
                ui,
                tab,
                query,
                focus,
                connections.active.zip(session),
                actions,
                &connections.settings.editor,
            );
        });
}

fn query_split(ui: &mut Ui, tab: u64, saved: &mut Option<f32>, default: u8) -> (Rect, Rect) {
    let (bounds, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
    let gap = 9.0_f32.min(bounds.height());
    let usable = (bounds.height() - gap).max(1.0);
    let min = 130.0_f32.min(usable * 0.5);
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
    ui.painter().hline(
        Rangef::new(bounds.center().x - 15.0, bounds.center().x + 15.0),
        editor_bottom + gap * 0.5,
        Stroke::new(
            2.0_f32,
            if response.hovered() || response.dragged() {
                palette().accent
            } else {
                palette().border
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

fn pane_tab(ui: &mut Ui, name: &str, selected: bool) -> Response {
    let label = text(
        name,
        13.0,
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
            .corner_radius(5),
    )
}

fn history_view(
    ui: &mut Ui,
    history: &VecDeque<History>,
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
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for (index, row) in history.iter().enumerate() {
                ui.push_id(index, |ui| {
                    frame(
                        if index % 2 == 0 {
                            palette().surface
                        } else {
                            palette().canvas
                        },
                        12,
                        5,
                    )
                    .show(ui, |ui| {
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
                            let width = (ui.available_width() - 248.0).max(110.0);
                            ui.add_sized(
                                [width, 25.0],
                                Label::new(text(label, 13.0, palette().ink).monospace()).truncate(),
                            );
                            ui.add_sized(
                                [100.0, 25.0],
                                Label::new(text(&row.connection, 12.0, palette().muted)).truncate(),
                            );
                            ui.label(text(elapsed(row.elapsed), 12.0, palette().muted));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if row.reopen
                                    && profiles.iter().any(|p| p.id == row.profile_id)
                                    && button(ui, Some(Icon::Open), tr("Open"), ButtonKind::Ghost)
                                        .clicked()
                                {
                                    actions.push(Action::QueryWith(
                                        row.profile_id.clone(),
                                        row.sql.clone(),
                                    ));
                                }
                            });
                        });
                    });
                });
            }
        });
}

fn output_view(
    ui: &mut Ui,
    tab: u64,
    report: &db::RunReport,
    selected: &mut usize,
    selections: &mut HashMap<usize, grid::Selection>,
    actions: &mut Vec<Action>,
    settings: &Results,
) {
    if let Some(error) = &report.failure {
        frame(palette().error_bg, 12, 7).show(ui, |ui| {
            ui.add_sized(
                [ui.available_width(), 22.0],
                Label::new(text(&error.message, 13.0, palette().error)).truncate(),
            )
            .on_hover_text(&error.message);
        });
    }
    if report.outputs.len() > 1 || report.omitted_sets != 0 {
        frame(palette().canvas, 10, 3).show(ui, |ui| {
            ScrollArea::horizontal()
                .id_salt(("output tabs", tab))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        for (index, output) in report.outputs.iter().enumerate() {
                            let title = format!(
                                "{} {}",
                                if matches!(output, db::Output::Grid(_)) {
                                    tr("Result")
                                } else {
                                    tr("Status")
                                },
                                index + 1
                            );
                            if pane_tab(ui, &title, *selected == index).clicked() {
                                *selected = index;
                            }
                        }
                        if report.omitted_sets > 0 {
                            ui.label(text(
                                msg!(
                                    "{} more result sets omitted",
                                    "已省略另外 {} 个结果集",
                                    report.omitted_sets
                                ),
                                12.0,
                                palette().muted,
                            ));
                        }
                    });
                });
        });
    }
    match report.outputs.get(*selected) {
        Some(db::Output::Grid(grid)) => grid::show(
            ui,
            (tab, *selected),
            grid,
            selections.entry(*selected).or_default(),
            actions,
            settings,
        ),
        Some(db::Output::Status {
            affected,
            warnings,
            insert_id,
            info,
        }) => {
            frame(palette().surface, 15, 13).show(ui, |ui| {
                ui.label(
                    text(
                        msg!("{affected} rows affected", "影响 {affected} 行"),
                        16.0,
                        palette().ink,
                    )
                    .strong(),
                );
                if *warnings > 0 {
                    ui.label(text(
                        msg!("{warnings} server warnings", "服务器返回 {warnings} 条警告"),
                        13.0,
                        palette().muted,
                    ));
                }
                if let Some(id) = insert_id {
                    ui.label(text(
                        msg!("Last insert ID · {id}", "最后插入的 ID · {id}"),
                        13.0,
                        palette().muted,
                    ));
                }
                if !info.is_empty() {
                    ui.label(text(info, 13.0, palette().muted));
                }
            });
        }
        None => {}
    }
}

fn inspector_view(
    ui: &mut Ui,
    tab: u64,
    inspector: &mut Inspector,
    session: Option<&Session>,
    actions: &mut Vec<Action>,
    settings: &Preferences,
) {
    let online = session.is_some_and(|s| s.info.is_some());
    let object = &inspector.object;
    let symbol = object_icon(object.kind);
    frame(palette().surface, 15, 11)
        .corner_radius(7)
        .stroke(Stroke::new(1.0_f32, palette().border))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                icon(ui, symbol, 23.0, palette().accent);
                ui.add(
                    Label::new(
                        text(
                            format!("{}.{}", object.schema, object.name),
                            19.0,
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
            });
            ui.add_space(7.0);
            ui.horizontal(|ui| {
                for (kind, name) in [
                    (db::Inspection::Columns, tr("Columns")),
                    (db::Inspection::Data, tr("Data preview")),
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
                        && button(
                            ui,
                            Some(Icon::Export),
                            tr("Export CSV…"),
                            ButtonKind::Outline,
                        )
                        .clicked()
                    {
                        actions.push(Action::Export);
                    }
                    if ui
                        .add_enabled_ui(online, |ui| {
                            button(ui, Some(Icon::Refresh), tr("Refresh"), ButtonKind::Ghost)
                        })
                        .inner
                        .clicked()
                    {
                        actions.push(Action::Inspect(inspector.kind, true));
                    }
                });
            });
        });
    ui.add_space(7.0);
    CentralPanel::default()
        .frame(
            frame(palette().surface, 0, 0)
                .corner_radius(7)
                .stroke(Stroke::new(1.0_f32, palette().border)),
        )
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
                let sql = definition.text();
                frame(palette().surface, 12, 6).show(ui, |ui| {
                    if button(
                        ui,
                        Some(Icon::Copy),
                        tr("Copy definition"),
                        ButtonKind::Outline,
                    )
                    .clicked()
                    {
                        ui.ctx().copy_text(sql.to_owned());
                    }
                    if matches!(definition, db::Cell::Truncated(_)) {
                        ui.label(text(
                            tr("The server definition exceeded the display limit."),
                            13.0,
                            palette().muted,
                        ));
                    }
                });
                editor::show_definition(ui, tab, sql, &settings.editor);
            }
            Some(Load::Ready(grid)) => {
                grid::show(
                    ui,
                    (tab, inspector.kind),
                    grid,
                    inspector.selections.entry(inspector.kind).or_default(),
                    actions,
                    &settings.results,
                );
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
                    ui.label(text(error, 14.0, palette().error));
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
                rows: (0..rows)
                    .map(|_| vec![db::Cell::Text("value".into())])
                    .collect(),
                total_rows: rows,
                truncated_cells: false,
            })],
            failure: None,
            elapsed: Duration::ZERO,
            omitted_sets: 0,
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
            sql: "SELECT 1;".into(),
            path: None,
            dirty: false,
            report: Some(report(2_000)),
            selected_output: 0,
            history: false,
            result_fraction: None,
            assist: Box::default(),
            selections: HashMap::new(),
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
                        query_view(
                            ui,
                            1,
                            query,
                            Connections {
                                profiles: &[],
                                sessions: &HashMap::new(),
                                active: None,
                                settings: &settings,
                            },
                            &VecDeque::new(),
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
}
