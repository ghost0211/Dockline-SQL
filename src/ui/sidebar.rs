use super::locale::tr;
use super::{Action, App, Content, Load, ObjectGroup, Session, style::*};
use crate::db;
use eframe::egui::*;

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
                if !app.profiles.is_empty() {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if button(ui, Some(Icon::Plus), "", ButtonKind::Nav)
                            .on_hover_text(tr("New MySQL connection"))
                            .clicked()
                        {
                            actions.push(Action::ConnectionForm);
                        }
                        if !app.sessions.is_empty()
                            && button(ui, Some(Icon::CollapseAll), "", ButtonKind::Nav)
                                .on_hover_text(tr("Collapse all connections"))
                                .clicked()
                        {
                            actions.push(Action::CollapseAll(None));
                        }
                    });
                }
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
                    ui.horizontal(|ui| {
                        icon(ui, Icon::Search, 13.5, palette().nav_muted);
                        let clear_w = if app.filter.is_empty() { 0.0 } else { 22.0 };
                        ui.add(
                            TextEdit::singleline(&mut app.filter)
                                .frame(false)
                                .text_color(palette().nav_text)
                                .hint_text(text(
                                    tr("Filter loaded objects"),
                                    12.0,
                                    palette().nav_muted,
                                ))
                                .desired_width((ui.available_width() - clear_w).max(40.0)),
                        );
                        if !app.filter.is_empty()
                            && ui
                                .add(
                                    Button::new(text("×", 13.0, palette().nav_muted))
                                        .frame(false)
                                        .min_size(vec2(18.0, 18.0)),
                                )
                                .on_hover_text(tr("Clear filter"))
                                .clicked()
                        {
                            app.filter.clear();
                        }
                    });
                });
            ui.add_space(7.0);
            let filter = app.filter.trim().to_lowercase();
            let active = app.active_tab().and_then(|tab| tab.profile.as_deref());
            ScrollArea::vertical()
                .id_salt("connection tree")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    for profile in &app.profiles {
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
                                let (rect, click) = ui.allocate_exact_size(size, Sense::click());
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
                                let text_x = rect.left() + 41.0;
                                let clip = Rect::from_min_max(
                                    pos2(text_x, rect.top()),
                                    pos2(rect.right() - 6.0, rect.bottom()),
                                );
                                let painter =
                                    painter.with_clip_rect(clip.intersect(ui.clip_rect()));
                                let title = if profile.read_only {
                                    format!("{} [RO]", profile.name)
                                } else {
                                    profile.name.clone()
                                };
                                painter.text(
                                    pos2(text_x, rect.top() + 6.0),
                                    Align2::LEFT_TOP,
                                    &title,
                                    FontId::proportional(13.0),
                                    palette().nav_text,
                                );
                                let subtitle = format!("{}:{}", profile.host, profile.port);
                                painter.text(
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
                                let tip = if session.is_none() {
                                    tr("Click to connect")
                                } else if collapsed {
                                    tr("Click to expand")
                                } else {
                                    tr("Click to collapse")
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
                                let draw_conn_menu = |ui: &mut Ui, actions: &mut Vec<Action>| {
                                    let mut clicked = false;
                                    if session.is_some() {
                                        let fold_label = if collapsed {
                                            tr("Expand")
                                        } else {
                                            tr("Collapse")
                                        };
                                        if ui.button(fold_label).clicked() {
                                            actions.push(Action::ToggleConnectionFold(id.clone()));
                                            clicked = true;
                                        }
                                        if !collapsed
                                            && ui.button(tr("Collapse all schemas")).clicked()
                                        {
                                            actions.push(Action::CollapseAll(Some(id.clone())));
                                            clicked = true;
                                        }
                                        ui.separator();
                                    }
                                    if connected {
                                        if ui.button(tr("New query")).clicked() {
                                            actions
                                                .push(Action::QueryWith(id.clone(), String::new()));
                                            clicked = true;
                                        }
                                        if ui.button(tr("Command-line console")).clicked() {
                                            actions.push(Action::OpenConsole(id.clone(), None));
                                            clicked = true;
                                        }
                                        if ui.button(tr("Refresh schemas")).clicked() {
                                            actions.push(Action::Refresh(id.clone()));
                                            clicked = true;
                                        }
                                        ui.separator();
                                        if ui.button(tr("Active sessions (PROCESSLIST)")).clicked()
                                        {
                                            actions.push(Action::RunDiagnostic(
                                                id.clone(),
                                                "SHOW FULL PROCESSLIST;".into(),
                                            ));
                                            clicked = true;
                                        }
                                        if ui.button(tr("Server variables")).clicked() {
                                            actions.push(Action::RunDiagnostic(
                                                id.clone(),
                                                "SHOW GLOBAL VARIABLES;".into(),
                                            ));
                                            clicked = true;
                                        }
                                        if ui.button(tr("Server status")).clicked() {
                                            actions.push(Action::RunDiagnostic(
                                                id.clone(),
                                                "SHOW GLOBAL STATUS;".into(),
                                            ));
                                            clicked = true;
                                        }
                                        ui.separator();
                                        if ui
                                            .add_enabled(!busy, Button::new(tr("Disconnect")))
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
                                    if ui.button(tr("Edit connection…")).clicked() {
                                        actions.push(Action::Edit(id.clone()));
                                        clicked = true;
                                    }
                                    if ui.button(tr("Duplicate connection")).clicked() {
                                        actions.push(Action::DuplicateConnection(id.clone()));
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
                                && !collapsed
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
                                        let selected =
                                            app.active_tab().and_then(|tab| match &tab.content {
                                                Content::Object(inspector)
                                                    if tab.profile.as_ref() == Some(id) =>
                                                {
                                                    Some(&inspector.object)
                                                }
                                                _ => None,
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
                });
        });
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
    let matches_filter = |name: &str| filter.is_empty() || name.to_lowercase().contains(filter);
    let has_match = |group: &ObjectGroup| {
        matches!(&group.objects,
        Some(Load::Ready(objects)) if objects.iter().any(|object| matches_filter(&object.name)))
    };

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
        if !schema_matches && !groups.is_some_and(|groups| groups.values().any(has_match)) {
            continue;
        }
        ui.push_id(schema, |ui| {
            let opened = session.expanded.contains(schema) || !schema_matches;
            let is_default = session.default_schema.as_deref() == Some(schema.as_str());
            let row = tree_item(
                ui,
                8.0,
                Some(tree_arrow(opened)),
                Icon::Database,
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
                if ui.button(tr("Use schema in a new query")).clicked() {
                    actions.push(Action::QueryWith(
                        id.into(),
                        format!("USE {};\n", db::identifier(schema)),
                    ));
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
                if !schema_matches && !group.is_some_and(has_match) {
                    continue;
                }
                ui.push_id(kind, |ui| {
                    let opened = group.is_some_and(|group| group.expanded) || !schema_matches;
                    let count = match group.and_then(|g| g.objects.as_ref()) {
                        Some(Load::Ready(objects)) => Some(objects.len()),
                        _ => None,
                    };
                    let row = tree_item(
                        ui,
                        22.0,
                        Some(tree_arrow(opened)),
                        Icon::Folder,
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
                        if ui.button(tr("Refresh category")).clicked() {
                            actions.push(Action::RefreshCategory(id.into(), schema.clone(), kind));
                            ui.close();
                        }
                    });
                    if !opened {
                        return;
                    }
                    match group.and_then(|group| group.objects.as_ref()) {
                        Some(Load::Ready(objects)) if objects.is_empty() => {
                            loading_label(ui, tr("No visible objects"), 44.0)
                        }
                        Some(Load::Ready(objects)) => {
                            for object in objects
                                .iter()
                                .filter(|object| schema_matches || matches_filter(&object.name))
                            {
                                ui.push_id(&object.name, |ui| {
                                    object_row(
                                        ui,
                                        id,
                                        session,
                                        object,
                                        selected == Some(object),
                                        results,
                                        actions,
                                    )
                                });
                            }
                        }
                        Some(Load::Error(error)) => loading_label(ui, error, 44.0),
                        Some(Load::Loading) | None => loading(ui, tr("Loading…"), 44.0),
                    }
                });
            }
        });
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
            .contains(&(object.schema.clone(), object.name.clone()));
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
                palette().nav_muted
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
                palette().nav_muted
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
                }),
                running: None,
                cancelling: false,
                in_transaction: false,
                schemas: Load::Ready(vec!["shop".into()]),
                expanded: HashSet::new(),
                groups: HashMap::new(),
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
                }),
                running: None,
                cancelling: false,
                in_transaction: false,
                schemas: Load::Ready(vec!["shop".into()]),
                expanded: HashSet::new(),
                groups: HashMap::new(),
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
}
