use super::locale::{msg, tr};
use super::{Action, App, Content, Load, ObjectGroup, Session, style::*};
use crate::{db, profiles::Profile};
use eframe::egui::*;
use std::collections::BTreeMap;

fn ordered_profile_groups(profiles: &[Profile]) -> Vec<(Option<String>, Vec<usize>)> {
    let any_named = profiles.iter().any(|p| !p.group.trim().is_empty());
    let sort_in_group = |indices: &mut Vec<usize>| {
        indices.sort_by_key(|&idx| (!profiles[idx].pinned, idx));
    };
    if !any_named {
        let mut all: Vec<usize> = (0..profiles.len()).collect();
        sort_in_group(&mut all);
        return vec![(None, all)];
    }
    let mut named: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut ungrouped: Vec<usize> = Vec::new();
    for (idx, p) in profiles.iter().enumerate() {
        let g = p.group.trim();
        if g.is_empty() {
            ungrouped.push(idx);
        } else {
            named.entry(g.to_owned()).or_default().push(idx);
        }
    }
    let mut out = Vec::with_capacity(named.len() + usize::from(!ungrouped.is_empty()));
    for (name, mut indices) in named {
        sort_in_group(&mut indices);
        out.push((Some(name), indices));
    }
    if !ungrouped.is_empty() {
        sort_in_group(&mut ungrouped);
        out.push((Some(String::new()), ungrouped));
    }
    out
}

pub fn show(ctx: &Context, app: &mut App, actions: &mut Vec<Action>) {
    SidePanel::left("connections")
        .default_width(256.0)
        .width_range(210.0..=400.0)
        .frame(frame(palette().nav, 10, 10))
        .show(ctx, |ui| {
            let panel_rect = ui.max_rect();
            ui.painter().vline(
                panel_rect.right() - 0.5,
                panel_rect.y_range(),
                Stroke::new(1.0_f32, palette().border),
            );
            ui.horizontal(|ui| {
                ui.label(text(tr("CONNECTIONS"), 11.0, palette().nav_muted).strong());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if !app.profiles.is_empty()
                        && button(ui, Some(Icon::Plus), "", ButtonKind::Nav)
                            .on_hover_text(tr("New MySQL connection"))
                            .clicked()
                    {
                        actions.push(Action::ConnectionForm);
                    }
                    if button(ui, Some(Icon::Import), "", ButtonKind::Nav)
                        .on_hover_text(tr("Import / export saved connections…"))
                        .clicked()
                    {
                        actions.push(Action::OpenProfileTransfer);
                    }
                    if !app.sessions.is_empty()
                        && button(ui, Some(Icon::CollapseAll), "", ButtonKind::Nav)
                            .on_hover_text(tr("Collapse all connections"))
                            .clicked()
                    {
                        actions.push(Action::CollapseAll(None));
                    }
                });
            });
            ui.add_space(6.0);
            if app.profiles.is_empty() {
                frame(palette().surface, 12, 12)
                    .corner_radius(6)
                    .stroke(Stroke::new(1.0_f32, palette().border))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        icon(ui, Icon::Database, 18.0, palette().accent);
                        ui.add_space(4.0);
                        ui.label(
                            text(tr("No saved connections"), 13.5, palette().nav_text).strong(),
                        );
                        ui.label(text(
                            tr("Add a MySQL server to browse schemas and run SQL."),
                            12.5,
                            palette().nav_muted,
                        ));
                        ui.add_space(8.0);
                        if button(
                            ui,
                            Some(Icon::Plus),
                            tr("New connection"),
                            ButtonKind::Primary,
                        )
                        .clicked()
                        {
                            actions.push(Action::ConnectionForm);
                        }
                    });
                return;
            }

            frame(palette().surface, 7, 2)
                .corner_radius(5)
                .stroke(Stroke::new(1.0_f32, palette().border))
                .show(ui, |ui| {
                    let inner_w = ui.available_width().max(40.0);
                    ui.allocate_ui_with_layout(
                        vec2(inner_w, 22.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            icon(ui, Icon::Search, 13.5, palette().nav_muted);
                            let has_filter = !app.filter.is_empty();
                            let clear_w = if has_filter { 22.0 } else { 0.0 };
                            let edit_resp = ui.add(
                                TextEdit::singleline(&mut app.filter)
                                    .frame(false)
                                    .margin(Margin::symmetric(0, 2))
                                    .text_color(palette().nav_text)
                                    .hint_text(text(
                                        tr("Search schemas & objects…"),
                                        12.0,
                                        palette().nav_muted,
                                    ))
                                    .desired_width((ui.available_width() - clear_w).max(24.0)),
                            );
                            if (edit_resp.has_focus() || edit_resp.lost_focus())
                                && ui.input(|i| i.key_pressed(Key::Enter))
                            {
                                app.filter_submit_now = true;
                            }
                            if has_filter {
                                let (btn_rect, btn_resp) =
                                    ui.allocate_exact_size(vec2(18.0, 18.0), Sense::click());
                                let color = if btn_resp.hovered() {
                                    palette().nav_text
                                } else {
                                    palette().nav_muted
                                };
                                ui.painter().text(
                                    btn_rect.center(),
                                    Align2::CENTER_CENTER,
                                    "×",
                                    FontId::proportional(13.0),
                                    color,
                                );
                                if btn_resp
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .on_hover_text(tr("Clear filter"))
                                    .clicked()
                                {
                                    app.filter.clear();
                                }
                            }
                        },
                    );
                });
            ui.add_space(7.0);
            let filter = app.filter.trim().to_lowercase();
            let active = app.active_tab().and_then(|tab| tab.profile.as_deref());
            ScrollArea::vertical()
                .id_salt("connection tree")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let grouped = ordered_profile_groups(&app.profiles);
                    for (group_header, indices) in grouped {
                        let group_collapsed = if let Some(group_key) = &group_header {
                            let collapsed = app.collapsed_groups.contains(group_key);
                            let display_name = if group_key.is_empty() {
                                tr("Ungrouped")
                            } else {
                                group_key.as_str()
                            };
                            let (g_rect, g_resp) = ui.allocate_exact_size(
                                vec2(ui.available_width(), 24.0),
                                Sense::click(),
                            );
                            if ui.is_rect_visible(g_rect) {
                                let p = ui.painter_at(g_rect);
                                if g_resp.hovered() {
                                    p.rect_filled(g_rect, 4, palette().nav_panel);
                                }
                                let y = g_rect.center().y;
                                tree_arrow(!collapsed).paint(
                                    &p,
                                    pos2(g_rect.left() + 8.0, y),
                                    9.5,
                                    palette().nav_muted,
                                );
                                Icon::Folder.paint(
                                    &p,
                                    pos2(g_rect.left() + 23.0, y),
                                    12.5,
                                    palette().nav_muted,
                                );
                                let count_str = indices.len().to_string();
                                let count_galley = p.layout_no_wrap(
                                    count_str,
                                    FontId::monospace(10.5),
                                    palette().nav_muted,
                                );
                                let pill_w = count_galley.size().x + 8.0;
                                let pill_rect = Rect::from_min_size(
                                    pos2(g_rect.right() - pill_w - 4.0, y - 7.5),
                                    vec2(pill_w, 15.0),
                                );
                                p.rect_filled(pill_rect, 4, palette().canvas);
                                p.galley(
                                    pos2(
                                        pill_rect.center().x - count_galley.size().x * 0.5,
                                        pill_rect.center().y - count_galley.size().y * 0.5,
                                    ),
                                    count_galley,
                                    palette().nav_muted,
                                );
                                let clip = Rect::from_min_max(
                                    pos2(g_rect.left() + 34.0, g_rect.top()),
                                    pos2(
                                        (pill_rect.left() - 4.0).max(g_rect.left() + 34.0),
                                        g_rect.bottom(),
                                    ),
                                );
                                p.with_clip_rect(clip.intersect(ui.clip_rect())).text(
                                    pos2(g_rect.left() + 34.0, y),
                                    Align2::LEFT_CENTER,
                                    display_name,
                                    FontId::proportional(11.5),
                                    palette().nav_muted,
                                );
                            }
                            if g_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                actions.push(Action::ToggleConnectionGroup(group_key.clone()));
                            }
                            collapsed
                        } else {
                            false
                        };
                        if group_collapsed {
                            continue;
                        }
                        for idx in indices {
                            let profile = &app.profiles[idx];
                            let id = &profile.id;
                            let session = app.sessions.get(id);
                            let connected = session.and_then(|s| s.info.as_ref()).is_some();
                            let busy = session.is_some_and(|s| s.running.is_some() || s.cancelling);
                            let collapsed = app.collapsed_connections.contains(id);
                            ui.push_id(id, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 3.0;
                                    let width = ui.available_width() - ICON_BUTTON_WIDTH - 3.0;
                                    let size = vec2(width.max(90.0), 42.0);
                                    let (rect, click) =
                                        ui.allocate_exact_size(size, Sense::click());
                                    let status_color = if connected {
                                        env_color(profile.environment).unwrap_or(palette().success)
                                    } else {
                                        palette().nav_muted
                                    };
                                    let focused = active == Some(id);
                                    let fill = if click.hovered() || focused {
                                        palette().nav_panel
                                    } else {
                                        Color32::TRANSPARENT
                                    };
                                    let painter = ui.painter_at(rect);
                                    if fill != Color32::TRANSPARENT {
                                        painter.rect_filled(rect, 5, fill);
                                    }
                                    if let Some(env_col) = env_color(profile.environment) {
                                        painter.rect_filled(
                                            Rect::from_min_size(
                                                rect.min + vec2(0.0, 5.0),
                                                vec2(3.0, rect.height() - 10.0),
                                            ),
                                            1,
                                            env_col,
                                        );
                                    } else if focused {
                                        painter.rect_filled(
                                            Rect::from_min_size(
                                                rect.min + vec2(0.0, 6.0),
                                                vec2(2.5, rect.height() - 12.0),
                                            ),
                                            1,
                                            palette().accent,
                                        );
                                    }
                                    let arrow_x = rect.left() + 12.0;
                                    if session.is_some() {
                                        let arrow_bg = Rect::from_center_size(
                                            pos2(arrow_x, rect.center().y),
                                            vec2(16.0, 16.0),
                                        );
                                        if click.hovered() {
                                            painter.rect_filled(arrow_bg, 3, palette().canvas);
                                        }
                                        tree_arrow(!collapsed).paint(
                                            &painter,
                                            pos2(arrow_x, rect.center().y),
                                            10.5,
                                            if click.hovered() {
                                                palette().ink
                                            } else {
                                                palette().nav_muted
                                            },
                                        );
                                    } else {
                                        painter.circle_filled(
                                            pos2(arrow_x, rect.center().y),
                                            2.6,
                                            palette().nav_line,
                                        );
                                    }
                                    Icon::Server.paint(
                                        &painter,
                                        pos2(rect.left() + 28.0, rect.center().y),
                                        14.0,
                                        status_color,
                                    );
                                    let right_pad = if profile.pinned { 20.0 } else { 6.0 };
                                    if profile.pinned {
                                        Icon::Pin.paint(
                                            &painter,
                                            pos2(rect.right() - 11.0, rect.top() + 13.0),
                                            11.0,
                                            palette().accent,
                                        );
                                    }
                                    let text_x = rect.left() + 41.0;
                                    let clip = Rect::from_min_max(
                                        pos2(text_x, rect.top()),
                                        pos2(rect.right() - right_pad, rect.bottom()),
                                    );
                                    let text_painter =
                                        painter.with_clip_rect(clip.intersect(ui.clip_rect()));
                                    let title = if profile.read_only {
                                        format!("{} [RO]", profile.name)
                                    } else {
                                        profile.name.clone()
                                    };
                                    text_painter.text(
                                        pos2(text_x, rect.top() + 6.0),
                                        Align2::LEFT_TOP,
                                        &title,
                                        FontId::proportional(13.0),
                                        palette().nav_text,
                                    );
                                    let note_first =
                                        profile.note.lines().map(str::trim).find(|l| !l.is_empty());
                                    let subtitle = match note_first {
                                        Some(note) => {
                                            format!("{}:{} · {note}", profile.host, profile.port)
                                        }
                                        None => format!("{}:{}", profile.host, profile.port),
                                    };
                                    text_painter.text(
                                        pos2(text_x, rect.top() + 23.0),
                                        Align2::LEFT_TOP,
                                        subtitle,
                                        FontId::proportional(11.5),
                                        palette().nav_muted,
                                    );
                                    click.widget_info(|| {
                                        WidgetInfo::labeled(
                                            WidgetType::Button,
                                            true,
                                            format!(
                                                "{} · {}",
                                                profile.name,
                                                if connected {
                                                    tr("Connected")
                                                } else {
                                                    tr("Connect")
                                                }
                                            ),
                                        )
                                    });
                                    let base_tip = if session.is_none() {
                                        tr("Click to connect")
                                    } else if collapsed {
                                        tr("Click to expand")
                                    } else {
                                        tr("Click to collapse")
                                    };
                                    let tip = if profile.note.trim().is_empty() {
                                        base_tip.to_owned()
                                    } else {
                                        msg!(
                                            "{base_tip}\nNote: {}",
                                            "{base_tip}\n备注：{}",
                                            profile.note.trim()
                                        )
                                    };
                                    let click = click
                                        .on_hover_text(tip)
                                        .on_hover_cursor(CursorIcon::PointingHand);
                                    if click.clicked() {
                                        if session.is_none() {
                                            actions.push(Action::Connect(id.clone()));
                                        } else {
                                            actions.push(Action::ToggleConnectionFold(id.clone()));
                                        }
                                    }
                                    let draw_conn_menu =
                                        |ui: &mut Ui, actions: &mut Vec<Action>| {
                                            let mut clicked = false;
                                            if session.is_some() {
                                                let fold_label = if collapsed {
                                                    tr("Expand")
                                                } else {
                                                    tr("Collapse")
                                                };
                                                if ui.button(fold_label).clicked() {
                                                    actions.push(Action::ToggleConnectionFold(
                                                        id.clone(),
                                                    ));
                                                    clicked = true;
                                                }
                                                if !collapsed
                                                    && ui
                                                        .button(tr("Collapse all schemas"))
                                                        .clicked()
                                                {
                                                    actions.push(Action::CollapseAll(Some(
                                                        id.clone(),
                                                    )));
                                                    clicked = true;
                                                }
                                                ui.separator();
                                            }
                                            if connected {
                                                if ui.button(tr("New query")).clicked() {
                                                    actions.push(Action::QueryWith(
                                                        id.clone(),
                                                        String::new(),
                                                    ));
                                                    clicked = true;
                                                }
                                                if ui.button(tr("Command-line console")).clicked() {
                                                    actions.push(Action::OpenConsole(
                                                        id.clone(),
                                                        None,
                                                    ));
                                                    clicked = true;
                                                }
                                                if ui.button(tr("Refresh schemas")).clicked() {
                                                    actions.push(Action::Refresh(id.clone()));
                                                    clicked = true;
                                                }
                                                ui.separator();
                                                if ui
                                                    .button(tr("Active sessions (PROCESSLIST)"))
                                                    .clicked()
                                                {
                                                    actions.push(Action::OpenMonitor(
                                                        id.clone(),
                                                        db::MonitorKind::Processes,
                                                    ));
                                                    clicked = true;
                                                }
                                                if ui.button(tr("Server variables")).clicked() {
                                                    actions.push(Action::OpenMonitor(
                                                        id.clone(),
                                                        db::MonitorKind::Variables,
                                                    ));
                                                    clicked = true;
                                                }
                                                if ui.button(tr("Server status")).clicked() {
                                                    actions.push(Action::OpenMonitor(
                                                        id.clone(),
                                                        db::MonitorKind::Status,
                                                    ));
                                                    clicked = true;
                                                }
                                                if ui.button(tr("Locks & deadlocks")).clicked() {
                                                    actions.push(Action::OpenMonitor(
                                                        id.clone(),
                                                        db::MonitorKind::Locks,
                                                    ));
                                                    clicked = true;
                                                }
                                                if ui.button(tr("Slow / Top SQL")).clicked() {
                                                    actions.push(Action::OpenMonitor(
                                                        id.clone(),
                                                        db::MonitorKind::SlowSql,
                                                    ));
                                                    clicked = true;
                                                }
                                                if ui.button(tr("Tables & indexes")).clicked() {
                                                    actions.push(Action::OpenMonitor(
                                                        id.clone(),
                                                        db::MonitorKind::TableHealth,
                                                    ));
                                                    clicked = true;
                                                }
                                                if ui.button(tr("Replication & binlog")).clicked() {
                                                    actions.push(Action::OpenMonitor(
                                                        id.clone(),
                                                        db::MonitorKind::Replication,
                                                    ));
                                                    clicked = true;
                                                }
                                                if ui.button(tr("Users & roles")).clicked() {
                                                    actions.push(Action::OpenUsers(id.clone()));
                                                    clicked = true;
                                                }
                                                ui.separator();
                                                if ui
                                                    .add_enabled(
                                                        !busy,
                                                        Button::new(tr("Disconnect")),
                                                    )
                                                    .clicked()
                                                {
                                                    actions.push(Action::Disconnect(id.clone()));
                                                    clicked = true;
                                                }
                                            } else if session.is_none() {
                                                if ui.button(tr("Connect")).clicked() {
                                                    actions.push(Action::Connect(id.clone()));
                                                    clicked = true;
                                                }
                                                if ui.button(tr("Remove connection…")).clicked() {
                                                    actions.push(Action::Remove(id.clone()));
                                                    clicked = true;
                                                }
                                            } else {
                                                ui.label(tr("Connecting…"));
                                            }
                                            let pin_label = if profile.pinned {
                                                tr("Unpin")
                                            } else {
                                                tr("Pin to top")
                                            };
                                            if ui.button(pin_label).clicked() {
                                                actions
                                                    .push(Action::TogglePinConnection(id.clone()));
                                                clicked = true;
                                            }
                                            if ui.button(tr("Edit connection…")).clicked() {
                                                actions.push(Action::Edit(id.clone()));
                                                clicked = true;
                                            }
                                            if ui.button(tr("Duplicate connection")).clicked() {
                                                actions
                                                    .push(Action::DuplicateConnection(id.clone()));
                                                clicked = true;
                                            }
                                            if clicked {
                                                ui.close();
                                            }
                                        };
                                    context_menu(&click, |ui| draw_conn_menu(ui, actions));
                                    let label = if session.is_some() && !connected {
                                        tr("Connecting…")
                                    } else {
                                        tr("Connection actions")
                                    };
                                    let menu = button(ui, Some(Icon::More), "", ButtonKind::Nav)
                                        .on_hover_text(label);
                                    popup_menu(&menu, |ui| draw_conn_menu(ui, actions));
                                });
                                if let Some(session) = session
                                    && (!collapsed || !filter.is_empty())
                                {
                                    match &session.schemas {
                                        Load::Loading => loading(
                                            ui,
                                            if connected {
                                                tr("Loading schemas…")
                                            } else {
                                                tr("Connecting…")
                                            },
                                            18.0,
                                        ),
                                        Load::Error(error) => {
                                            ui.label(text(error, 12.0, palette().error));
                                            if button(
                                                ui,
                                                Some(Icon::Refresh),
                                                tr("Retry"),
                                                ButtonKind::Outline,
                                            )
                                            .clicked()
                                            {
                                                actions.push(Action::Refresh(id.clone()));
                                            }
                                        }
                                        Load::Ready(schemas) => {
                                            let selected = app.active_tab().and_then(|tab| {
                                                match &tab.content {
                                                    Content::Object(inspector)
                                                        if tab.profile.as_ref() == Some(id) =>
                                                    {
                                                        Some(&inspector.object)
                                                    }
                                                    _ => None,
                                                }
                                            });
                                            schema_tree(
                                                ui,
                                                id,
                                                schemas,
                                                session,
                                                (filter.as_str(), app.settings.system_schemas),
                                                selected,
                                                &app.settings.results,
                                                actions,
                                            );
                                        }
                                    }
                                }
                                ui.add_space(4.0);
                            });
                        }
                    }
                });
        });
}

fn contains_lower(haystack: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    if haystack.is_ascii() && needle_lower.is_ascii() {
        let nb = needle_lower.as_bytes();
        let hb = haystack.as_bytes();
        return hb.windows(nb.len()).any(|w| w.eq_ignore_ascii_case(nb));
    }
    haystack.to_lowercase().contains(needle_lower)
}

#[allow(clippy::too_many_arguments)]
fn schema_tree(
    ui: &mut Ui,
    id: &str,
    schemas: &[String],
    session: &Session,
    filter: (&str, bool),
    selected: Option<&db::SchemaObject>,
    results: &crate::preferences::Results,
    actions: &mut Vec<Action>,
) {
    let (filter, show_system) = filter;
    if schemas.is_empty() {
        ui.label(text(tr("No visible schemas"), 12.0, palette().nav_muted));
    }
    let matches_filter = |name: &str| contains_lower(name, filter);
    let has_match = |group: &ObjectGroup| {
        matches!(&group.objects,
        Some(Load::Ready(objects)) if objects.iter().any(|object| matches_filter(&object.name)))
    };

    let mut visible_schemas = 0usize;
    for schema in schemas {
        if !show_system
            && matches!(
                schema.as_str(),
                "information_schema" | "mysql" | "performance_schema" | "sys"
            )
        {
            continue;
        }
        let groups = session.groups.get(schema);
        let schema_matches = matches_filter(schema);
        let has_local_obj_match =
            !filter.is_empty() && groups.is_some_and(|groups| groups.values().any(has_match));
        let has_remote_obj_match = !filter.is_empty()
            && session
                .search
                .results
                .iter()
                .any(|o| o.schema == *schema && (schema_matches || matches_filter(&o.name)));
        if !schema_matches && !has_local_obj_match && !has_remote_obj_match {
            continue;
        }
        visible_schemas += 1;
        ui.push_id(schema, |ui| {
            let opened = session.expanded.contains(schema)
                || (!filter.is_empty() && (has_local_obj_match || has_remote_obj_match));
            let is_default = session.default_schema.as_deref() == Some(schema.as_str());
            let row = tree_item(
                ui,
                8.0,
                Some(tree_arrow(opened)),
                Icon::Database,
                None,
                schema,
                None,
                is_default,
                is_default,
            );
            if row.clicked() {
                actions.push(Action::Schema(id.into(), schema.clone()));
            }
            context_menu(&row, |ui| {
                if ui.button(tr("Set as active schema")).clicked() {
                    actions.push(Action::UseSchema(id.into(), schema.clone()));
                    ui.close();
                }
                if ui.button(tr("New query")).clicked() {
                    actions.push(Action::NewQueryInSchema(id.into(), schema.clone()));
                    ui.close();
                }
                if ui.button(tr("Command-line console")).clicked() {
                    actions.push(Action::OpenConsole(id.into(), Some(schema.clone())));
                    ui.close();
                }
                if ui.button(tr("Edit database…")).clicked() {
                    actions.push(Action::EditSchema(id.into(), schema.clone()));
                    ui.close();
                }
                if ui.button(tr("Import data…")).clicked() {
                    actions.push(Action::OpenImport {
                        profile: id.into(),
                        schema: schema.clone(),
                        table: None,
                    });
                    ui.close();
                }
                ui.separator();
                if ui.button(tr("ER Diagram")).clicked() {
                    actions.push(Action::OpenErDiagram(id.into(), schema.clone()));
                    ui.close();
                }
                if ui.button(tr("Visual query builder…")).clicked() {
                    actions.push(Action::OpenQueryBuilder(id.into(), schema.clone()));
                    ui.close();
                }
                if ui.button(tr("Schema Diff & Migration…")).clicked() {
                    actions.push(Action::OpenSchemaDiff);
                    ui.close();
                }
                if ui.button(tr("Global search in schema…")).clicked() {
                    actions.push(Action::OpenGlobalSearch(Some((id.into(), schema.clone()))));
                    ui.close();
                }
                if ui.button(tr("Data transfer from schema…")).clicked() {
                    actions.push(Action::OpenDataTransfer(Some((id.into(), schema.clone()))));
                    ui.close();
                }
                if ui.button(tr("Export data dictionary…")).clicked() {
                    actions.push(Action::OpenDataDictionary(Some((
                        id.into(),
                        schema.clone(),
                    ))));
                    ui.close();
                }
                if ui.button(tr("Backup schema (.sql)…")).clicked() {
                    actions.push(Action::OpenBackupForSchema(id.into(), schema.clone()));
                    ui.close();
                }
                if ui.button(tr("Run large SQL script…")).clicked() {
                    actions.push(Action::OpenRestoreForSchema(id.into(), schema.clone()));
                    ui.close();
                }
                ui.separator();
                if ui.button(tr("Refresh schemas")).clicked() {
                    actions.push(Action::Refresh(id.into()));
                    ui.close();
                }
                if ui.button(tr("Copy qualified name")).clicked() {
                    ui.ctx().copy_text(db::identifier(schema));
                    ui.close();
                }
            });
            if !opened {
                return;
            }

            for kind in db::ObjectKind::ALL {
                let group = groups.and_then(|groups| groups.get(&kind));
                let has_group_local_match = !filter.is_empty() && group.is_some_and(has_match);
                let remote_for_kind: Vec<&db::SchemaObject> = if filter.is_empty() {
                    Vec::new()
                } else {
                    session
                        .search
                        .results
                        .iter()
                        .filter(|o| {
                            o.schema == *schema
                                && o.kind == kind
                                && (schema_matches || matches_filter(&o.name))
                        })
                        .collect()
                };
                if !schema_matches && !has_group_local_match && remote_for_kind.is_empty() {
                    continue;
                }
                ui.push_id(kind, |ui| {
                    let opened = group.is_some_and(|group| group.expanded)
                        || (!filter.is_empty()
                            && (has_group_local_match || !remote_for_kind.is_empty()));
                    let count = match group.and_then(|g| g.objects.as_ref()) {
                        Some(Load::Ready(objects)) => Some(objects.len()),
                        _ if !remote_for_kind.is_empty() => Some(remote_for_kind.len()),
                        _ => None,
                    };
                    let row = tree_item(
                        ui,
                        22.0,
                        Some(tree_arrow(opened)),
                        object_icon(kind),
                        Some(object_color(kind)),
                        tr(kind.category()),
                        count,
                        false,
                        false,
                    );
                    if row.clicked() {
                        actions.push(Action::ToggleCategory(id.into(), schema.clone(), kind));
                    }
                    context_menu(&row, |ui| {
                        let create_label = match kind {
                            db::ObjectKind::Table => tr("New table…"),
                            db::ObjectKind::View => tr("New view…"),
                            db::ObjectKind::Procedure => tr("New procedure…"),
                            db::ObjectKind::Function => tr("New function…"),
                            db::ObjectKind::Trigger => tr("New trigger…"),
                            db::ObjectKind::Event => tr("New event…"),
                        };
                        if ui.button(create_label).clicked() {
                            actions.push(Action::CreateObjectTemplate(
                                id.into(),
                                schema.clone(),
                                kind,
                            ));
                            ui.close();
                        }
                        if kind == db::ObjectKind::Table && ui.button(tr("Import data…")).clicked()
                        {
                            actions.push(Action::OpenImport {
                                profile: id.into(),
                                schema: schema.clone(),
                                table: None,
                            });
                            ui.close();
                        }
                        if ui.button(tr("Refresh category")).clicked() {
                            actions.push(Action::RefreshCategory(id.into(), schema.clone(), kind));
                            ui.close();
                        }
                    });
                    if !opened {
                        return;
                    }
                    let mut render_list = |ui: &mut Ui, matching: &[&db::SchemaObject]| {
                        let has_expanded = kind.has_rows()
                            && session.expanded_tables.iter().any(|(s, _)| s == schema);
                        if !has_expanded && matching.len() > 60 {
                            let row_h = 24.0 + ui.spacing().item_spacing.y;
                            let top_y = ui.cursor().top();
                            let clip = ui.clip_rect();
                            let first = if clip.top() > top_y {
                                (((clip.top() - top_y) / row_h).floor() as usize)
                                    .saturating_sub(2)
                                    .min(matching.len())
                            } else {
                                0
                            };
                            let visible_budget =
                                ((clip.height() / row_h).ceil() as usize).saturating_add(5);
                            let last = (first + visible_budget).min(matching.len());
                            if first > 0 {
                                ui.add_space(first as f32 * row_h);
                            }
                            for object in &matching[first..last] {
                                ui.push_id(&object.name, |ui| {
                                    object_row(
                                        ui,
                                        id,
                                        session,
                                        object,
                                        selected == Some(*object),
                                        results,
                                        actions,
                                    )
                                });
                            }
                            if last < matching.len() {
                                ui.add_space((matching.len() - last) as f32 * row_h);
                            }
                        } else {
                            for object in matching {
                                ui.push_id(&object.name, |ui| {
                                    object_row(
                                        ui,
                                        id,
                                        session,
                                        object,
                                        selected == Some(*object),
                                        results,
                                        actions,
                                    )
                                });
                            }
                        }
                    };
                    match group.and_then(|group| group.objects.as_ref()) {
                        Some(Load::Ready(objects))
                            if objects.is_empty() && remote_for_kind.is_empty() =>
                        {
                            loading_label(ui, tr("No visible objects"), 44.0)
                        }
                        Some(Load::Ready(objects)) => {
                            let mut matching: Vec<&db::SchemaObject> = objects
                                .iter()
                                .filter(|object| schema_matches || matches_filter(&object.name))
                                .collect();
                            for remote in &remote_for_kind {
                                if !matching
                                    .iter()
                                    .any(|o| o.name.eq_ignore_ascii_case(&remote.name))
                                {
                                    matching.push(*remote);
                                }
                            }
                            render_list(ui, &matching);
                        }
                        _ if !remote_for_kind.is_empty() => {
                            render_list(ui, &remote_for_kind);
                        }
                        Some(Load::Error(error)) => loading_label(ui, error, 44.0),
                        Some(Load::Loading) | None => loading(ui, tr("Loading…"), 44.0),
                    }
                });
            }
        });
    }
    if !filter.is_empty() {
        if session.search.loading {
            loading(ui, tr("Searching objects…"), 12.0);
        } else if let Some(err) = &session.search.error {
            loading_label(ui, err, 12.0);
        } else if visible_schemas == 0 && session.search.query == filter {
            loading_label(ui, tr("No matching objects"), 12.0);
        }
    }
}

fn tree_arrow(open: bool) -> Icon {
    if open { Icon::Down } else { Icon::Chevron }
}

fn object_row(
    ui: &mut Ui,
    id: &str,
    session: &Session,
    object: &db::SchemaObject,
    selected: bool,
    results: &crate::preferences::Results,
    actions: &mut Vec<Action>,
) {
    let expandable = object.kind.has_rows();
    let expanded = expandable
        && session
            .expanded_tables
            .iter()
            .any(|(s, n)| s == &object.schema && n == &object.name);
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
    let arrow_rect = expandable.then(|| {
        Rect::from_min_size(
            pos2(rect.left() + 34.0, rect.top()),
            vec2(16.0, rect.height()),
        )
    });
    let arrow_clicked = arrow_rect.is_some_and(|r| {
        response.clicked()
            && response
                .interact_pointer_pos()
                .is_some_and(|p| r.contains(p))
    });

    if ui.is_rect_visible(rect) {
        let painter = ui.painter_at(rect);
        if response.hovered() || selected {
            painter.rect_filled(rect, 4, palette().nav_panel);
        }
        let y = rect.center().y;
        if expandable {
            tree_arrow(expanded).paint(
                &painter,
                pos2(rect.left() + 41.0, y),
                9.0,
                palette().nav_muted,
            );
        }
        let icon_x = rect.left() + 55.0;
        object_icon(object.kind).paint(
            &painter,
            pos2(icon_x, y),
            13.0,
            if selected {
                palette().accent
            } else {
                object_color(object.kind)
            },
        );
        let text_clip = Rect::from_min_max(
            pos2(icon_x + 11.0, rect.top()),
            pos2(rect.right() - 4.0, rect.bottom()),
        );
        painter
            .with_clip_rect(text_clip.intersect(ui.clip_rect()))
            .text(
                pos2(icon_x + 11.0, y),
                Align2::LEFT_CENTER,
                &object.name,
                FontId::proportional(12.5),
                if selected {
                    palette().accent
                } else {
                    palette().nav_text
                },
            );
    }
    let response = response
        .on_hover_text(&object.name)
        .on_hover_cursor(CursorIcon::PointingHand);
    if arrow_clicked {
        actions.push(Action::ToggleTableExpand(
            id.into(),
            object.schema.clone(),
            object.name.clone(),
        ));
    } else if response.clicked() {
        actions.push(Action::OpenObject(id.into(), object.clone()));
    }
    context_menu(&response, |ui| {
        let edit_label = match object.kind {
            db::ObjectKind::Table => tr("Edit table…"),
            db::ObjectKind::View => tr("Edit view"),
            db::ObjectKind::Procedure => tr("Edit procedure"),
            db::ObjectKind::Function => tr("Edit function"),
            db::ObjectKind::Trigger => tr("Edit trigger"),
            db::ObjectKind::Event => tr("Edit event"),
        };
        if ui.button(edit_label).clicked() {
            actions.push(Action::EditObject(id.into(), object.clone()));
            ui.close();
        }
        ui.separator();
        if object.kind.has_rows() && ui.button(tr("Preview data")).clicked() {
            actions.push(Action::OpenDataPreview(id.into(), object.clone()));
            ui.close();
        }
        if object.kind == db::ObjectKind::Table
            && ui.button(tr("Import data into table…")).clicked()
        {
            actions.push(Action::OpenImport {
                profile: id.into(),
                schema: object.schema.clone(),
                table: Some(object.name.clone()),
            });
            ui.close();
        }
        if object.kind == db::ObjectKind::Table {
            ui.menu_button(tr("Maintenance"), |ui| {
                for op in db::TableMaintenanceOp::ALL {
                    if ui.button(tr(op.label())).clicked() {
                        actions.push(Action::RunTableMaintenance {
                            profile: id.into(),
                            schema: object.schema.clone(),
                            table: object.name.clone(),
                            op,
                        });
                        ui.close();
                    }
                }
            });
        }
        if object.kind == db::ObjectKind::Table && ui.button(tr("Compare table data…")).clicked()
        {
            actions.push(Action::OpenDataCompare(Some((
                id.into(),
                object.schema.clone(),
                object.name.clone(),
            ))));
            ui.close();
        }
        if object.kind == db::ObjectKind::Table && ui.button(tr("Generate code…")).clicked() {
            actions.push(Action::OpenCodegen(Some((
                id.into(),
                object.schema.clone(),
                object.name.clone(),
            ))));
            ui.close();
        }
        if object.kind == db::ObjectKind::Table && ui.button(tr("Generate mock data…")).clicked()
        {
            actions.push(Action::OpenMockData(Some((
                id.into(),
                object.schema.clone(),
                object.name.clone(),
            ))));
            ui.close();
        }
        if object.kind.has_rows() && ui.button(tr("View columns")).clicked() {
            actions.push(Action::OpenObject(id.into(), object.clone()));
            ui.close();
        }
        if ui.button(tr("View source")).clicked() {
            actions.push(Action::OpenDefinition(id.into(), object.clone()));
            ui.close();
        }
        if object.kind.has_rows() && ui.button(tr("Open SELECT in new query")).clicked() {
            actions.push(Action::QueryWith(
                id.into(),
                format!(
                    "SELECT *\nFROM {}\nLIMIT {};\n",
                    object.qualified(),
                    results.preview_rows
                ),
            ));
            ui.close();
        }
        ui.separator();
        if ui.button(tr("Copy qualified name")).clicked() {
            ui.ctx().copy_text(object.qualified());
            ui.close();
        }
    });

    if expanded {
        match session
            .columns
            .get(&(object.schema.clone(), object.name.clone()))
        {
            Some(Load::Ready(cols)) if cols.is_empty() => {
                loading_label(ui, tr("No columns"), 62.0);
            }
            Some(Load::Ready(cols)) => {
                for col in cols {
                    let (col_rect, col_resp) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 21.0), Sense::click());
                    let mut display = col.name.clone();
                    if results.show_column_types && !col.column_type.is_empty() {
                        display.push_str("  ");
                        display.push_str(&col.column_type);
                    }
                    if results.show_column_comments && !col.comment.is_empty() {
                        display.push_str("  · ");
                        display.push_str(&col.comment);
                    }
                    if ui.is_rect_visible(col_rect) {
                        let painter = ui.painter_at(col_rect);
                        if col_resp.hovered() {
                            painter.rect_filled(col_rect, 3, palette().nav_panel);
                        }
                        Icon::Column.paint(
                            &painter,
                            pos2(col_rect.left() + 67.0, col_rect.center().y),
                            11.0,
                            if col.is_primary_key {
                                palette().accent
                            } else {
                                palette().nav_muted
                            },
                        );
                        painter
                            .with_clip_rect(
                                Rect::from_min_max(
                                    pos2(col_rect.left() + 77.0, col_rect.top()),
                                    pos2(col_rect.right() - 4.0, col_rect.bottom()),
                                )
                                .intersect(ui.clip_rect()),
                            )
                            .text(
                                pos2(col_rect.left() + 77.0, col_rect.center().y),
                                Align2::LEFT_CENTER,
                                &display,
                                FontId::monospace(11.5),
                                palette().nav_muted,
                            );
                    }
                    let mut tip = col.name.clone();
                    if !col.column_type.is_empty() {
                        tip.push_str(&format!(" ({})", col.column_type));
                    }
                    if col.is_primary_key {
                        tip.push_str(" · PK");
                    }
                    if !col.comment.is_empty() {
                        tip.push('\n');
                        tip.push_str(&col.comment);
                    }
                    tip.push('\n');
                    tip.push_str(tr("Click to copy column name"));
                    let col_resp = col_resp
                        .on_hover_text(tip)
                        .on_hover_cursor(CursorIcon::PointingHand);
                    if col_resp.clicked() {
                        ui.ctx().copy_text(db::identifier(&col.name));
                    }
                    context_menu(&col_resp, |ui| {
                        if object.kind == db::ObjectKind::Table
                            && ui.button(tr("Edit table…")).clicked()
                        {
                            actions.push(Action::EditObject(id.into(), object.clone()));
                            ui.close();
                        }
                        if ui.button(tr("Copy column name")).clicked() {
                            ui.ctx().copy_text(db::identifier(&col.name));
                            ui.close();
                        }
                        if !col.comment.is_empty() && ui.button(tr("Copy column comment")).clicked()
                        {
                            ui.ctx().copy_text(col.comment.clone());
                            ui.close();
                        }
                    });
                }
            }
            Some(Load::Error(error)) => loading_label(ui, error, 62.0),
            Some(Load::Loading) | None => loading(ui, tr("Loading columns…"), 62.0),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn tree_item(
    ui: &mut Ui,
    indent: f32,
    arrow: Option<Icon>,
    symbol: Icon,
    icon_color: Option<Color32>,
    name: &str,
    count: Option<usize>,
    selected: bool,
    emphasized: bool,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, name));
    if ui.is_rect_visible(rect) {
        let painter = ui.painter_at(rect);
        if response.hovered() || selected {
            painter.rect_filled(rect, 4, palette().nav_panel);
        }
        let y = rect.center().y;
        if let Some(arrow) = arrow {
            arrow.paint(
                &painter,
                pos2(rect.left() + indent + 4.0, y),
                9.5,
                palette().nav_muted,
            );
        }
        let offset = indent + if arrow.is_some() { 18.0 } else { 7.0 };
        symbol.paint(
            &painter,
            pos2(rect.left() + offset, y),
            13.0,
            if selected || emphasized {
                palette().accent
            } else {
                icon_color.unwrap_or(palette().nav_muted)
            },
        );
        let right_reserve = if let Some(n) = count {
            let label = n.to_string();
            let galley = painter.layout_no_wrap(
                label,
                FontId::monospace(10.5),
                if n == 0 {
                    palette().nav_muted
                } else {
                    palette().ink
                },
            );
            let w = galley.size().x + 8.0;
            let pill = Rect::from_min_size(pos2(rect.right() - w - 4.0, y - 7.5), vec2(w, 15.0));
            painter.rect_filled(pill, 4, palette().canvas);
            painter.galley(
                pos2(
                    pill.center().x - galley.size().x * 0.5,
                    pill.center().y - galley.size().y * 0.5,
                ),
                galley,
                palette().nav_muted,
            );
            w + 8.0
        } else {
            6.0
        };
        let clip = Rect::from_min_max(
            pos2(rect.left() + offset + 12.0, rect.top()),
            pos2(
                (rect.right() - right_reserve).max(rect.left() + offset + 12.0),
                rect.bottom(),
            ),
        );
        let text_color = if count == Some(0) {
            palette().nav_muted
        } else if emphasized {
            palette().accent
        } else {
            palette().nav_text
        };
        painter.with_clip_rect(clip.intersect(ui.clip_rect())).text(
            pos2(rect.left() + offset + 12.0, y),
            Align2::LEFT_CENTER,
            name,
            FontId::proportional(12.5),
            text_color,
        );
    }
    response
        .on_hover_text(name)
        .on_hover_cursor(CursorIcon::PointingHand)
}

fn loading(ui: &mut Ui, label: &str, indent: f32) {
    ui.horizontal(|ui| {
        ui.add_space(indent);
        ui.add(Spinner::new().size(12.0).color(palette().nav_muted));
        ui.label(text(label, 11.5, palette().nav_muted));
    });
}

fn loading_label(ui: &mut Ui, label: &str, indent: f32) {
    ui.horizontal(|ui| {
        ui.add_space(indent);
        ui.add(Label::new(text(label, 11.5, palette().nav_muted)).wrap());
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles::Profile;
    use std::collections::{HashMap, HashSet};

    fn has_text(shape: &Shape, needle: &str) -> bool {
        match shape {
            Shape::Text(t) => t.galley.text() == needle,
            Shape::Vec(list) => list.iter().any(|s| has_text(s, needle)),
            _ => false,
        }
    }

    #[test]
    fn clicking_connected_server_toggles_collapse_and_expand() {
        let ctx = Context::default();
        let mut app = App::new(&ctx);
        let profile = Profile {
            id: "srv-1".into(),
            name: "Local MySQL".into(),
            ..Profile::default()
        };
        app.profiles = vec![profile];
        app.sessions.insert(
            "srv-1".into(),
            Session {
                default_schema: Some("shop".into()),
                columns: HashMap::new(),
                expanded_tables: HashSet::new(),
                workers: db::Workers::dummy(ctx.clone()),
                info: Some(db::SessionInfo {
                    version: "8.0.36".into(),
                    id: 1,
                    cancel_token: None,
                    tls_tunnel_downgraded: false,
                }),
                running: None,
                cancelling: false,
                in_transaction: false,
                no_backslash_escapes: false,
                schemas: Load::Ready(vec!["shop".into()]),
                expanded: HashSet::new(),
                groups: HashMap::new(),
                search: Default::default(),
            },
        );

        let render = |app: &mut App, events: Vec<Event>| {
            let mut actions = Vec::new();
            let output = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 600.0))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    show(ctx, app, &mut actions);
                },
            );
            for act in actions {
                app.action(&ctx, act);
            }
            output
        };

        let initial = render(&mut app, vec![]);
        assert!(
            initial.shapes.iter().any(|s| has_text(&s.shape, "shop")),
            "connected schema should be visible initially"
        );

        let click_pos = pos2(80.0, 92.0);
        let btn = |pressed| Event::PointerButton {
            pos: click_pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        render(&mut app, vec![Event::PointerMoved(click_pos), btn(true)]);
        render(&mut app, vec![btn(false)]);
        assert!(app.collapsed_connections.contains("srv-1"));

        let after_fold = render(&mut app, vec![]);
        assert!(
            !after_fold.shapes.iter().any(|s| has_text(&s.shape, "shop")),
            "schema should be hidden when connection is collapsed"
        );

        render(&mut app, vec![Event::PointerMoved(click_pos), btn(true)]);
        render(&mut app, vec![btn(false)]);
        assert!(!app.collapsed_connections.contains("srv-1"));

        let after_unfold = render(&mut app, vec![]);
        assert!(
            after_unfold
                .shapes
                .iter()
                .any(|s| has_text(&s.shape, "shop")),
            "schema should reappear when connection is expanded again"
        );
    }

    #[test]
    fn connection_context_menu_does_not_wrap_narrowly_and_uses_short_new_query_label() {
        let ctx = Context::default();
        let mut app = App::new(&ctx);
        app.settings.language = crate::preferences::Language::English;
        crate::ui::locale::set(crate::preferences::Language::English);
        app.profiles = vec![Profile {
            id: "srv-1".into(),
            name: "Local MySQL".into(),
            ..Profile::default()
        }];

        let render = |app: &mut App, events: Vec<Event>| {
            let mut actions = Vec::new();
            let output = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 640.0))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    show(ctx, app, &mut actions);
                },
            );
            for act in actions {
                app.action(&ctx, act);
            }
            output
        };

        // First open context menu while disconnected (smaller menu)
        let pos = pos2(180.0, 92.0);
        render(&mut app, vec![]);
        render(
            &mut app,
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: PointerButton::Secondary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        render(
            &mut app,
            vec![Event::PointerButton {
                pos,
                button: PointerButton::Secondary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        );
        render(&mut app, vec![]);
        render(
            &mut app,
            vec![Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
        render(&mut app, vec![]);

        // Now connect and open context menu again with longer items
        app.sessions.insert(
            "srv-1".into(),
            Session {
                default_schema: None,
                columns: HashMap::new(),
                expanded_tables: HashSet::new(),
                workers: db::Workers::dummy(ctx.clone()),
                info: Some(db::SessionInfo {
                    version: "8.0.36".into(),
                    id: 1,
                    cancel_token: None,
                    tls_tunnel_downgraded: false,
                }),
                running: None,
                cancelling: false,
                in_transaction: false,
                no_backslash_escapes: false,
                schemas: Load::Ready(vec!["shop".into()]),
                expanded: HashSet::new(),
                groups: HashMap::new(),
                search: Default::default(),
            },
        );
        render(
            &mut app,
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: PointerButton::Secondary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        render(
            &mut app,
            vec![Event::PointerButton {
                pos,
                button: PointerButton::Secondary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        );
        let opened = render(&mut app, vec![]);
        assert!(
            opened
                .shapes
                .iter()
                .any(|s| has_text(&s.shape, "New query")),
            "connected context menu should show short 'New query' label"
        );
        assert!(
            opened
                .shapes
                .iter()
                .any(|s| has_text(&s.shape, "Command-line console")),
            "connected context menu should include 'Command-line console'"
        );
        fn find_galley_rows(shape: &Shape, needle: &str) -> Option<usize> {
            match shape {
                Shape::Text(t) if t.galley.text() == needle => Some(t.galley.rows.len()),
                Shape::Vec(list) => list.iter().find_map(|s| find_galley_rows(s, needle)),
                _ => None,
            }
        }
        let rows = opened
            .shapes
            .iter()
            .find_map(|s| find_galley_rows(&s.shape, "Active sessions (PROCESSLIST)"))
            .expect("Active sessions menu item should be visible");
        assert_eq!(
            rows, 1,
            "context menu item must stay on a single line without wrapping"
        );
    }

    #[test]
    fn pins_connections_within_their_own_group_only() {
        let make = |name: &str, group: &str, pinned: bool| Profile {
            name: name.into(),
            group: group.into(),
            pinned,
            ..Profile::default()
        };
        let profiles = vec![
            make("dev-a", "Dev", false),
            make("dev-pinned", "Dev", true),
            make("prod-a", "Prod", false),
            make("prod-pinned", "Prod", true),
            make("free-a", "", false),
            make("free-pinned", "", true),
        ];
        let groups = ordered_profile_groups(&profiles);
        assert_eq!(groups.len(), 3);
        assert_eq!(groups[0].0.as_deref(), Some("Dev"));
        assert_eq!(groups[0].1, vec![1, 0]);
        assert_eq!(groups[1].0.as_deref(), Some("Prod"));
        assert_eq!(groups[1].1, vec![3, 2]);
        assert_eq!(groups[2].0.as_deref(), Some(""));
        assert_eq!(groups[2].1, vec![5, 4]);
    }

    #[test]
    fn schema_context_menu_new_query_selects_schema_without_injecting_use_sql() {
        let ctx = Context::default();
        let mut app = App::new(&ctx);
        app.settings.system_schemas = false;
        app.profiles = vec![Profile {
            id: "srv-1".into(),
            name: "Unified Dev".into(),
            ..Profile::default()
        }];
        app.sessions.insert(
            "srv-1".into(),
            Session {
                default_schema: None,
                columns: HashMap::new(),
                expanded_tables: HashSet::new(),
                workers: db::Workers::dummy(ctx.clone()),
                info: Some(db::SessionInfo {
                    version: "8.0.43".into(),
                    id: 1,
                    cancel_token: None,
                    tls_tunnel_downgraded: false,
                }),
                running: None,
                cancelling: false,
                in_transaction: false,
                no_backslash_escapes: false,
                schemas: Load::Ready(vec!["app".into(), "erow_biz".into()]),
                expanded: HashSet::new(),
                groups: HashMap::new(),
                search: Default::default(),
            },
        );

        let render = |app: &mut App, events: Vec<Event>| {
            let mut actions = Vec::new();
            let output = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 600.0))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    show(ctx, app, &mut actions);
                },
            );
            (output, actions)
        };

        fn find_text_center(shape: &Shape, needle: &str) -> Option<Pos2> {
            match shape {
                Shape::Text(t) if t.galley.text() == needle => Some(t.pos + t.galley.size() * 0.5),
                Shape::Vec(list) => list.iter().find_map(|s| find_text_center(s, needle)),
                _ => None,
            }
        }

        let (initial, _) = render(&mut app, vec![]);
        let pos = initial
            .shapes
            .iter()
            .find_map(|s| find_text_center(&s.shape, "erow_biz"))
            .expect("erow_biz schema row should be visible");

        let _ = render(
            &mut app,
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: PointerButton::Secondary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        let _ = render(
            &mut app,
            vec![Event::PointerButton {
                pos,
                button: PointerButton::Secondary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        );
        let (opened, _) = render(&mut app, vec![]);
        let btn_pos = opened
            .shapes
            .iter()
            .find_map(|s| {
                find_text_center(&s.shape, "New query")
                    .or_else(|| find_text_center(&s.shape, "新建查询"))
            })
            .expect("schema context menu should display 'New query' / '新建查询'");
        assert!(
            !opened.shapes.iter().any(|s| {
                has_text(&s.shape, "Use schema in a new query")
                    || has_text(&s.shape, "在新建查询中使用此数据库")
            }),
            "schema context menu should no longer display old verbose label"
        );
        let _ = render(
            &mut app,
            vec![
                Event::PointerMoved(btn_pos),
                Event::PointerButton {
                    pos: btn_pos,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        let (_, actions) = render(
            &mut app,
            vec![Event::PointerButton {
                pos: btn_pos,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert!(
            actions.iter().any(|a| matches!(
                a,
                Action::NewQueryInSchema(p, s) if p == "srv-1" && s == "erow_biz"
            )),
            "clicking 'New query' on schema should emit Action::NewQueryInSchema"
        );

        let before = app.tabs.len();
        for act in actions {
            app.action(&ctx, act);
        }
        assert_eq!(app.tabs.len(), before + 1);
        let tab = app.active_tab().expect("new query tab should be active");
        assert_eq!(tab.profile.as_deref(), Some("srv-1"));
        match &tab.content {
            Content::Query(q) => {
                assert!(
                    q.sql.is_empty(),
                    "new query SQL should be empty, got: {}",
                    q.sql
                );
                assert_eq!(q.schema.as_deref(), Some("erow_biz"));
            }
            _ => panic!("expected query tab"),
        }

        // Opening another tab from a different schema should keep each tab's schema distinct.
        let erow_tab_id = tab.id;
        app.action(&ctx, Action::NewQueryInSchema("srv-1".into(), "app".into()));
        let app_tab = app.active_tab().expect("second query tab should be active");
        assert!(matches!(
            &app_tab.content,
            Content::Query(q) if q.schema.as_deref() == Some("app") && q.sql.is_empty()
        ));
        app.action(&ctx, Action::Activate(erow_tab_id));
        let switched = app.active_tab().expect("first query tab should be active");
        assert!(matches!(
            &switched.content,
            Content::Query(q) if q.schema.as_deref() == Some("erow_biz")
        ));
    }

    #[test]
    fn filtering_sidebar_does_not_expand_or_leave_gap() {
        let ctx = Context::default();
        let mut app = App::new(&ctx);
        app.settings.system_schemas = false;
        app.profiles = vec![Profile {
            id: "srv-1".into(),
            name: "Unified Dev".into(),
            ..Profile::default()
        }];

        let render = |app: &mut App, events: Vec<Event>| -> (f32, f32) {
            let mut actions = Vec::new();
            let mut central_left = 0.0_f32;
            let out = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 720.0))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    show(ctx, app, &mut actions);
                    CentralPanel::default()
                        .frame(frame(palette().surface, 0, 0))
                        .show(ctx, |ui| {
                            central_left = ui.max_rect().left();
                        });
                },
            );
            let nav_bg = palette().nav;
            let nav_right = out
                .shapes
                .iter()
                .filter_map(|cs| match &cs.shape {
                    Shape::Rect(r) if r.fill == nav_bg => Some(r.rect.right()),
                    _ => None,
                })
                .fold(0.0_f32, f32::max);
            (nav_right, central_left)
        };

        // Baseline with empty filter should stay stable at default width (256.0) with no gap.
        let mut w0 = 0.0;
        let mut c0 = 0.0;
        for _ in 0..10 {
            (w0, c0) = render(&mut app, vec![]);
        }
        assert!(
            (w0 - 256.0).abs() <= 1.0,
            "baseline sidebar width unexpected: w0={w0}, c0={c0}"
        );
        assert!(
            (c0 - w0).abs() <= 1.0,
            "baseline gap between sidebar (right={w0}) and central panel (left={c0})"
        );

        // Typing a long filter string must NOT grow the sidebar or create a gap.
        app.filter = "BatchSetGeographyEnable_VeryLongRoutineNameToVerifyNoHorizontalOverflowInSidebar_1234567890".into();
        let mut w1 = 0.0;
        let mut c1 = 0.0;
        for _ in 0..40 {
            (w1, c1) = render(&mut app, vec![]);
        }
        assert!(
            (w1 - w0).abs() <= 1.0,
            "sidebar width drifted when filtering: before={w0}, after={w1}, central_after={c1}"
        );
        assert!(
            (c1 - w1).abs() <= 1.0,
            "gap between sidebar (right={w1}) and central panel (left={c1})"
        );

        // Dragging the sidebar resize handle wider and narrower while filtered must stick without snapping back.
        for target_x in [330.0_f32, 215.0_f32] {
            let cur_w = render(&mut app, vec![]).0;
            let handle = pos2(cur_w, 300.0);
            let target = pos2(target_x, 300.0);
            let _ = render(&mut app, vec![Event::PointerMoved(handle)]);
            let _ = render(
                &mut app,
                vec![Event::PointerButton {
                    pos: handle,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                }],
            );
            let _ = render(&mut app, vec![Event::PointerMoved(target)]);
            let _ = render(
                &mut app,
                vec![Event::PointerButton {
                    pos: target,
                    button: PointerButton::Primary,
                    pressed: false,
                    modifiers: Modifiers::NONE,
                }],
            );
            let mut wr = 0.0;
            let mut cr = 0.0;
            for _ in 0..10 {
                (wr, cr) = render(&mut app, vec![]);
            }
            assert!(
                (wr - target_x).abs() <= 6.0,
                "resized sidebar width did not stick while filtered: target={target_x}, got={wr}, c={cr}"
            );
            assert!(
                (cr - wr).abs() <= 1.0,
                "gap after resizing filtered sidebar: right={wr}, central_left={cr}"
            );
        }
    }

    #[test]
    fn sidebar_search_shows_unloaded_server_procedure_and_dispatches_browse_query() {
        let ctx = Context::default();
        let mut app = App::new(&ctx);
        app.settings.system_schemas = false;
        app.profiles = vec![Profile {
            id: "srv-1".into(),
            name: "Unified Dev".into(),
            ..Profile::default()
        }];
        let (workers, _qrx, brx, ev_tx) = db::Workers::dummy_with_channels(ctx.clone());
        app.sessions.insert(
            "srv-1".into(),
            Session {
                default_schema: Some("erow_biz".into()),
                columns: HashMap::new(),
                expanded_tables: HashSet::new(),
                workers,
                info: Some(db::SessionInfo {
                    version: "8.0.35".into(),
                    id: 1,
                    cancel_token: None,
                    tls_tunnel_downgraded: false,
                }),
                running: None,
                cancelling: false,
                in_transaction: false,
                no_backslash_escapes: false,
                schemas: Load::Ready(vec!["app".into(), "dbo".into(), "erow_biz".into()]),
                expanded: HashSet::new(),
                groups: HashMap::new(),
                search: Default::default(),
            },
        );
        // Even if the connection is collapsed and `dbo` / `Procedures` were never expanded:
        app.collapsed_connections.insert("srv-1".into());
        app.filter = "SyncGeographyEnableOnSave".into();
        app.filter_submit_now = true;
        app.poll_sidebar_search(&ctx);

        match brx.try_recv().expect("expected Browse::SearchObjects") {
            db::Browse::SearchObjects {
                query,
                include_system,
            } => {
                assert_eq!(query, "syncgeographyenableonsave");
                assert!(!include_system);
            }
            _ => panic!("expected Browse::SearchObjects"),
        }
        assert!(app.sessions["srv-1"].search.loading);

        // Simulate server returning the matching procedure from unloaded `dbo` schema
        ev_tx
            .send(db::Event::SearchObjects {
                query: "syncgeographyenableonsave".into(),
                result: Ok(vec![db::SchemaObject {
                    schema: "dbo".into(),
                    name: "SyncGeographyEnableOnSave".into(),
                    kind: db::ObjectKind::Procedure,
                }]),
            })
            .unwrap();
        app.process_events();
        assert!(!app.sessions["srv-1"].search.loading);

        let mut actions = Vec::new();
        let out = ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 600.0))),
                ..Default::default()
            },
            |ctx| show(ctx, &mut app, &mut actions),
        );
        assert!(
            out.shapes.iter().any(|s| has_text(&s.shape, "dbo")),
            "matching schema dbo should auto-expand"
        );
        assert!(
            out.shapes
                .iter()
                .any(|s| has_text(&s.shape, "SyncGeographyEnableOnSave")),
            "unloaded procedure from server search should be displayed"
        );

        // Clearing filter cleans up remote search state cleanly
        app.filter.clear();
        app.poll_sidebar_search(&ctx);
        assert!(app.sessions["srv-1"].search.results.is_empty());
    }
}
