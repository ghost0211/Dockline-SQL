use super::locale::tr;
use super::{Action, App, Content, Load, ObjectGroup, Session, style::*};
use crate::db;
use eframe::egui::*;

pub fn show(ctx: &Context, app: &mut App, actions: &mut Vec<Action>) {
    SidePanel::left("connections")
        .default_width(250.0)
        .width_range(210.0..=390.0)
        .frame(frame(palette().nav, 13, 15))
        .show(ctx, |ui| {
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
                    });
                }
            });
            ui.add_space(8.0);
            if app.profiles.is_empty() {
                frame(palette().nav_panel, 13, 14)
                    .corner_radius(8)
                    .stroke(Stroke::new(1.0_f32, palette().nav_line))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        icon(ui, Icon::Database, 19.0, palette().bright);
                        ui.add_space(3.0);
                        ui.label(
                            text(tr("No saved connections"), 14.0, palette().nav_text).strong(),
                        );
                        ui.label(text(
                            tr("Add a MySQL server to browse schemas and run SQL."),
                            13.0,
                            palette().nav_muted,
                        ));
                        ui.add_space(7.0);
                        if button(ui, Some(Icon::Plus), tr("New connection"), ButtonKind::Nav)
                            .clicked()
                        {
                            actions.push(Action::ConnectionForm);
                        }
                    });
                return;
            }

            frame(palette().nav_panel, 9, 1)
                .corner_radius(6)
                .stroke(Stroke::new(1.0_f32, palette().nav_line))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        icon(ui, Icon::Search, 15.0, palette().nav_muted);
                        ui.add(
                            TextEdit::singleline(&mut app.filter)
                                .frame(false)
                                .text_color(palette().nav_text)
                                .hint_text(text(
                                    tr("Filter loaded objects"),
                                    12.0,
                                    palette().nav_muted,
                                ))
                                .desired_width(ui.available_width()),
                        );
                    });
                });
            ui.add_space(9.0);
            let filter = app.filter.trim().to_lowercase();
            let active = app.active_tab().and_then(|tab| tab.profile.as_deref());
            let active_query = app
                .active_tab()
                .is_some_and(|tab| matches!(tab.content, super::Content::Query(_)));
            ScrollArea::vertical()
                .id_salt("connection tree")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    for profile in &app.profiles {
                        let id = &profile.id;
                        let session = app.sessions.get(id);
                        let connected = session.and_then(|s| s.info.as_ref()).is_some();
                        let busy = session.is_some_and(|s| s.running.is_some() || s.cancelling);
                        ui.push_id(id, |ui| {
                            ui.horizontal(|ui| {
                                let width = ui.available_width()
                                    - ICON_BUTTON_WIDTH
                                    - ui.spacing().item_spacing.x;
                                let size = vec2(width.max(90.0), 47.0);
                                let (rect, click) = ui.allocate_exact_size(size, Sense::click());
                                let color = if connected {
                                    palette().bright
                                } else {
                                    palette().nav_muted
                                };
                                let focused = active == Some(id);
                                let fill = if click.hovered() || focused {
                                    palette().nav_panel
                                } else {
                                    palette().nav
                                };
                                let painter = ui.painter_at(rect);
                                painter.rect_filled(rect, 6, fill);
                                if focused {
                                    painter.rect_filled(
                                        Rect::from_min_size(
                                            rect.min + vec2(0.0, 8.0),
                                            vec2(2.0, rect.height() - 16.0),
                                        ),
                                        1,
                                        palette().bright,
                                    );
                                }
                                Icon::Server.paint(
                                    &painter,
                                    pos2(rect.left() + 15.0, rect.center().y),
                                    15.0,
                                    color,
                                );
                                let text_x = rect.left() + 30.0;
                                let clip = Rect::from_min_max(
                                    pos2(text_x, rect.top()),
                                    pos2(rect.right() - 8.0, rect.bottom()),
                                );
                                let painter =
                                    painter.with_clip_rect(clip.intersect(ui.clip_rect()));
                                painter.text(
                                    pos2(text_x, rect.top() + 7.0),
                                    Align2::LEFT_TOP,
                                    &profile.name,
                                    FontId::proportional(14.0),
                                    palette().nav_text,
                                );
                                painter.text(
                                    pos2(text_x, rect.top() + 25.0),
                                    Align2::LEFT_TOP,
                                    format!("{}:{}", profile.host, profile.port),
                                    FontId::proportional(12.0),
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
                                if click.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                    if session.is_none() {
                                        actions.push(Action::Connect(id.clone()));
                                    } else if connected {
                                        if active_query {
                                            actions.push(Action::Bind(id.clone()));
                                        } else {
                                            actions
                                                .push(Action::QueryWith(id.clone(), String::new()));
                                        }
                                    }
                                }
                                let label = if session.is_some() && !connected {
                                    tr("Connecting…")
                                } else {
                                    tr("Connection actions")
                                };
                                let menu = button(ui, Some(Icon::More), "", ButtonKind::Nav)
                                    .on_hover_text(label);
                                Popup::menu(&menu).show(|ui| {
                                    let mut clicked = false;
                                    if connected {
                                        if ui.button(tr("New query on this connection")).clicked() {
                                            actions
                                                .push(Action::QueryWith(id.clone(), String::new()));
                                            clicked = true;
                                        }
                                        if ui.button(tr("Refresh schemas")).clicked() {
                                            actions.push(Action::Refresh(id.clone()));
                                            clicked = true;
                                        }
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
                                    if clicked {
                                        ui.close();
                                    }
                                });
                            });
                            if let Some(session) = session {
                                match &session.schemas {
                                    Load::Loading => loading(
                                        ui,
                                        if connected {
                                            tr("Loading schemas…")
                                        } else {
                                            tr("Connecting…")
                                        },
                                        15.0,
                                    ),
                                    Load::Error(error) => {
                                        ui.label(text(error, 12.0, palette().nav_muted));
                                        if button(
                                            ui,
                                            Some(Icon::Refresh),
                                            tr("Retry"),
                                            ButtonKind::Nav,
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
                                            actions,
                                        );
                                    }
                                }
                            }
                            ui.add_space(7.0);
                        });
                    }
                });
        });
}

fn schema_tree(
    ui: &mut Ui,
    id: &str,
    schemas: &[String],
    session: &Session,
    filter: (&str, bool),
    selected: Option<&db::SchemaObject>,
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
            let row = tree_item(
                ui,
                6.0,
                Some(tree_arrow(opened)),
                Icon::Database,
                schema,
                false,
            );
            if row.clicked() {
                actions.push(Action::Schema(id.into(), schema.clone()));
            }
            row.context_menu(|ui| {
                if ui.button(tr("Use schema in a new query")).clicked() {
                    actions.push(Action::QueryWith(
                        id.into(),
                        format!("USE {};\n", db::identifier(schema)),
                    ));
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
                    let row = tree_item(
                        ui,
                        22.0,
                        Some(tree_arrow(opened)),
                        Icon::Folder,
                        tr(kind.category()),
                        false,
                    );
                    if row.clicked() {
                        actions.push(Action::ToggleCategory(id.into(), schema.clone(), kind));
                    }
                    row.context_menu(|ui| {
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
                            loading_label(ui, tr("No visible objects"), 47.0)
                        }
                        Some(Load::Ready(objects)) => {
                            for object in objects
                                .iter()
                                .filter(|object| schema_matches || matches_filter(&object.name))
                            {
                                ui.push_id(&object.name, |ui| {
                                    object_row(ui, id, object, selected == Some(object), actions)
                                });
                            }
                        }
                        Some(Load::Error(error)) => loading_label(ui, error, 47.0),
                        Some(Load::Loading) | None => loading(ui, tr("Loading…"), 47.0),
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
    object: &db::SchemaObject,
    selected: bool,
    actions: &mut Vec<Action>,
) {
    let row = tree_item(
        ui,
        49.0,
        None,
        object_icon(object.kind),
        &object.name,
        selected,
    );
    if row.clicked() {
        actions.push(Action::OpenObject(id.into(), object.clone()));
    }
    row.context_menu(|ui| {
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
                    db::PREVIEW_LIMIT
                ),
            ));
            ui.close();
        }
        if ui.button(tr("Copy qualified name")).clicked() {
            ui.ctx().copy_text(object.qualified());
            ui.close();
        }
    });
}

fn tree_item(
    ui: &mut Ui,
    indent: f32,
    arrow: Option<Icon>,
    symbol: Icon,
    name: &str,
    selected: bool,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 27.0), Sense::click());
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
                pos2(rect.left() + indent + 5.0, y),
                10.0,
                palette().nav_muted,
            );
        }
        let offset = indent + if arrow.is_some() { 19.0 } else { 8.0 };
        symbol.paint(
            &painter,
            pos2(rect.left() + offset, y),
            14.0,
            if selected {
                palette().bright
            } else {
                palette().nav_muted
            },
        );
        painter.text(
            pos2(rect.left() + offset + 13.0, y),
            Align2::LEFT_CENTER,
            name,
            FontId::proportional(13.0),
            palette().nav_text,
        );
    }
    response
        .on_hover_text(name)
        .on_hover_cursor(CursorIcon::PointingHand)
}

fn loading(ui: &mut Ui, label: &str, indent: f32) {
    ui.horizontal(|ui| {
        ui.add_space(indent);
        ui.add(Spinner::new().size(13.0).color(palette().nav_muted));
        ui.label(text(label, 12.0, palette().nav_muted));
    });
}

fn loading_label(ui: &mut Ui, label: &str, indent: f32) {
    ui.horizontal(|ui| {
        ui.add_space(indent);
        ui.add(Label::new(text(label, 12.0, palette().nav_muted)).wrap());
    });
}
