use super::locale::tr;
use super::{Action, App, Content, Load, editor, style::*};
use crate::{
    db,
    preferences::{Language, Theme},
};
use eframe::egui::*;

#[cfg(windows)]
use super::chrome;

#[derive(Clone, Copy)]
pub(super) enum View {
    Sidebar,
    AiPanel,
    Wrap,
    LineNumbers,
    Zoom(i8),
    ResetZoom,
    Fullscreen,
}

fn item(
    ui: &mut Ui,
    actions: &mut Vec<Action>,
    label: &str,
    shortcut: &str,
    enabled: bool,
    action: Action,
) {
    if ui
        .add_enabled(enabled, Button::new(label).shortcut_text(shortcut))
        .clicked()
    {
        actions.push(action);
        ui.close();
    }
}

pub(super) fn show(ctx: &Context, app: &App, actions: &mut Vec<Action>) {
    let tab = app.active_tab();
    let query = tab.and_then(|tab| match &tab.content {
        Content::Query(query) => Some(query),
        _ => None,
    });
    let session = tab
        .and_then(|tab| tab.profile.as_ref())
        .and_then(|profile| app.sessions.get(profile));
    let connected = session.is_some_and(|session| session.info.is_some());
    let connecting = session.is_some_and(|session| session.info.is_none());
    let can_auto_connect = session.is_none()
        && tab
            .and_then(|t| t.profile.as_deref())
            .is_some_and(|pid| app.get_profile(pid).is_some());
    let any_connected = app.sessions.values().any(|s| s.info.is_some());
    let can_find = query.is_some()
        || tab.is_some_and(|t| {
            matches!(
                &t.content,
                Content::Object(i) if i.kind == db::Inspection::Definition
            )
        });
    let busy = session.is_some_and(|s| s.running.is_some() || s.cancelling);
    let can_run = (connected || can_auto_connect)
        && !busy
        && !connecting
        && query.is_some_and(|q| !q.sql.trim().is_empty());
    let can_export = tab.is_some_and(|tab| match &tab.content {
        Content::Query(q) => {
            if let Some(pin_id) = q.active_pinned {
                q.pinned_results.iter().any(|p| p.id == pin_id)
            } else {
                q.report
                    .as_ref()
                    .and_then(|r| r.outputs.get(q.selected_output))
                    .is_some_and(|o| matches!(o, db::Output::Grid(_)))
            }
        }
        Content::Object(i) => {
            i.kind != db::Inspection::Definition
                && matches!(i.results.get(&i.kind), Some(Load::Ready(_)))
        }
        Content::Monitor(m) => m.active_grid().is_some(),
        Content::Console(_)
        | Content::Users(_)
        | Content::SchemaDiff(_)
        | Content::ErDiagram(_)
        | Content::GlobalSearch(_)
        | Content::DataTransfer(_)
        | Content::DataCompare(_)
        | Content::DataDictionary(_)
        | Content::Codegen(_)
        | Content::MockData(_)
        | Content::QueryBuilder(_)
        | Content::Scheduler(_) => false,
    });
    let (height, fill, padding) = if cfg!(windows) {
        (34.0, palette().canvas, 0)
    } else {
        (32.0, palette().canvas, 14)
    };
    #[cfg(windows)]
    let title_hint = {
        let profile = tab
            .and_then(|t| t.profile.as_deref())
            .and_then(|id| app.get_profile(id));
        let active_schema = tab
            .and_then(|t| match &t.content {
                Content::Query(q) => q.schema.as_deref(),
                _ => None,
            })
            .or_else(|| session.and_then(|s| s.default_schema.as_deref()));
        match (profile, active_schema) {
            (Some(p), Some(schema)) => format!("Dockline SQL  ·  {} / {}", p.name, schema),
            (Some(p), None) => format!("Dockline SQL  ·  {}", p.name),
            (None, _) => "Dockline SQL".to_owned(),
        }
    };
    TopBottomPanel::top("application menu")
        .exact_height(height)
        .frame(frame(fill, padding, 0).stroke(Stroke::NONE))
        .show(ctx, |ui| {
            let panel_rect = ui.max_rect();
            ui.painter().hline(
                panel_rect.x_range(),
                panel_rect.bottom() - 0.5,
                Stroke::new(1.0_f32, palette().border),
            );
            #[cfg(windows)]
            let (mut menu, compact) = chrome::layout(ui, app.settings.sidebar, actions);
            #[cfg(windows)]
            let ui = &mut menu;
            #[cfg(not(windows))]
            let compact = false;
            let spacing = if compact { 2.0 } else { 5.0 };
            let padding = if compact { 5.0 } else { 8.0 };
            ui.spacing_mut().interact_size.y = height;
            MenuBar::new()
                .style(move |style: &mut Style| {
                    eframe::egui::containers::menu::menu_style(style);
                    style.spacing.item_spacing.x = spacing;
                    style.spacing.button_padding.x = padding;
                    style.visuals.widgets.hovered.weak_bg_fill = palette().soft;
                    style.visuals.widgets.open.weak_bg_fill = palette().selection;
                })
                .ui(ui, |ui| {
                    ui.menu_button(tr("File"), |ui| {
                        item(
                            ui,
                            actions,
                            tr("New query"),
                            "Ctrl+T",
                            true,
                            Action::NewQuery,
                        );
                        item(
                            ui,
                            actions,
                            tr("Open SQL…"),
                            "Ctrl+O",
                            true,
                            Action::OpenFile,
                        );
                        ui.separator();
                        item(
                            ui,
                            actions,
                            tr("Save SQL"),
                            "Ctrl+S",
                            query.is_some(),
                            Action::SaveFile(false),
                        );
                        item(
                            ui,
                            actions,
                            tr("Save SQL as…"),
                            "Ctrl+Shift+S",
                            query.is_some(),
                            Action::SaveFile(true),
                        );
                        item(
                            ui,
                            actions,
                            tr("Export results…"),
                            "",
                            can_export,
                            Action::Export,
                        );
                        ui.separator();
                        item(
                            ui,
                            actions,
                            tr("Close tab"),
                            "Ctrl+W",
                            tab.is_some(),
                            Action::Close(app.active),
                        );
                        item(ui, actions, tr("Exit"), "Alt+F4", true, Action::Exit);
                    });
                    ui.menu_button(tr("Edit"), |ui| {
                        let enabled = query.is_some();
                        for (label, shortcut, command) in [
                            (tr("Undo"), "Ctrl+Z", editor::Command::Undo),
                            (tr("Redo"), "Ctrl+Y", editor::Command::Redo),
                            (tr("Cut"), "Ctrl+X", editor::Command::Cut),
                            (tr("Copy"), "Ctrl+C", editor::Command::Copy),
                            (tr("Paste"), "Ctrl+V", editor::Command::Paste),
                            (tr("Select all SQL"), "Ctrl+A", editor::Command::SelectAll),
                        ] {
                            item(
                                ui,
                                actions,
                                label,
                                shortcut,
                                enabled,
                                Action::EditSql(command),
                            );
                        }
                        ui.separator();
                        item(
                            ui,
                            actions,
                            tr("Find in SQL…"),
                            "Ctrl+F",
                            can_find,
                            Action::Find,
                        );
                        item(
                            ui,
                            actions,
                            tr("Replace in SQL…"),
                            "Ctrl+H",
                            enabled,
                            Action::Replace,
                        );
                        item(
                            ui,
                            actions,
                            tr("Toggle line comment"),
                            "Ctrl+/",
                            enabled,
                            Action::EditSql(editor::Command::ToggleComment),
                        );
                        item(
                            ui,
                            actions,
                            tr("Format SQL"),
                            "Ctrl+Shift+F",
                            enabled,
                            Action::EditSql(editor::Command::Format),
                        );
                        item(
                            ui,
                            actions,
                            tr("Convert to UPPERCASE"),
                            "Ctrl+Shift+U",
                            enabled,
                            Action::EditSql(editor::Command::Uppercase),
                        );
                        item(
                            ui,
                            actions,
                            tr("Convert to lowercase"),
                            "Ctrl+Shift+L",
                            enabled,
                            Action::EditSql(editor::Command::Lowercase),
                        );
                        item(
                            ui,
                            actions,
                            tr("Complete SQL"),
                            "Ctrl+Space",
                            enabled,
                            Action::EditSql(editor::Command::Complete),
                        );
                        ui.separator();
                        item(
                            ui,
                            actions,
                            tr("AI generate SQL…"),
                            "Ctrl+K",
                            enabled,
                            Action::AiOpenInline,
                        );
                    });
                    ui.menu_button(tr("View"), |ui| {
                        item(
                            ui,
                            actions,
                            tr("Quick open (tables, snippets, tabs)…"),
                            "Ctrl+P",
                            true,
                            Action::OpenPalette(super::palette::PaletteMode::QuickOpen),
                        );
                        item(
                            ui,
                            actions,
                            tr("Command palette…"),
                            "Ctrl+Shift+P",
                            true,
                            Action::OpenPalette(super::palette::PaletteMode::Commands),
                        );
                        item(
                            ui,
                            actions,
                            tr("Saved queries & snippets…"),
                            "",
                            true,
                            Action::OpenSnippets,
                        );
                        ui.separator();
                        item(
                            ui,
                            actions,
                            if app.settings.sidebar {
                                tr("Hide connections sidebar")
                            } else {
                                tr("Show connections sidebar")
                            },
                            "Ctrl+B",
                            true,
                            Action::View(View::Sidebar),
                        );
                        item(
                            ui,
                            actions,
                            if app.settings.ai_panel {
                                tr("Hide AI assistant")
                            } else {
                                tr("Show AI assistant")
                            },
                            "Ctrl+Shift+A",
                            true,
                            Action::View(View::AiPanel),
                        );
                        item(
                            ui,
                            actions,
                            if app.settings.editor.wrap {
                                tr("Disable soft wrap")
                            } else {
                                tr("Enable soft wrap")
                            },
                            "Alt+Z",
                            true,
                            Action::View(View::Wrap),
                        );
                        item(
                            ui,
                            actions,
                            if app.settings.editor.line_numbers {
                                tr("Hide line numbers")
                            } else {
                                tr("Show line numbers")
                            },
                            "",
                            true,
                            Action::View(View::LineNumbers),
                        );
                        ui.separator();
                        item(
                            ui,
                            actions,
                            tr("Zoom in"),
                            "Ctrl++",
                            app.settings.zoom < 175,
                            Action::View(View::Zoom(10)),
                        );
                        item(
                            ui,
                            actions,
                            tr("Zoom out"),
                            "Ctrl+-",
                            app.settings.zoom > 75,
                            Action::View(View::Zoom(-10)),
                        );
                        item(
                            ui,
                            actions,
                            tr("Actual size"),
                            "Ctrl+0",
                            app.settings.zoom != 100,
                            Action::View(View::ResetZoom),
                        );
                        item(
                            ui,
                            actions,
                            tr("Toggle full screen"),
                            "F11",
                            true,
                            Action::View(View::Fullscreen),
                        );
                    });
                    ui.menu_button(tr("Run"), |ui| {
                        item(
                            ui,
                            actions,
                            tr("Run current statement"),
                            "Ctrl+Enter",
                            can_run,
                            Action::Run,
                        );
                        item(
                            ui,
                            actions,
                            tr("Run entire script"),
                            "Ctrl+Shift+Enter",
                            can_run,
                            Action::RunAll,
                        );
                        item(
                            ui,
                            actions,
                            tr("EXPLAIN statement"),
                            "Ctrl+E",
                            can_run,
                            Action::Explain,
                        );
                        if let Some(tab) = tab
                            && query.is_some()
                        {
                            item(
                                ui,
                                actions,
                                tr("Visual EXPLAIN (JSON)"),
                                "",
                                can_run,
                                Action::VisualExplain {
                                    tab: tab.id,
                                    analyze: false,
                                },
                            );
                        }
                        if let Some(profile) = tab.and_then(|t| t.profile.clone()) {
                            let can_stop = session.is_some_and(|s| {
                                s.running.is_some()
                                    && !s.cancelling
                                    && s.info.as_ref().is_some_and(db::SessionInfo::can_cancel)
                            });
                            item(
                                ui,
                                actions,
                                tr("Cancel query"),
                                "",
                                can_stop,
                                Action::Cancel(profile.clone()),
                            );
                            ui.separator();
                            item(
                                ui,
                                actions,
                                tr("Commit transaction"),
                                "",
                                connected && !busy,
                                Action::Commit(profile.clone()),
                            );
                            item(
                                ui,
                                actions,
                                tr("Rollback transaction"),
                                "",
                                connected && !busy,
                                Action::Rollback(profile),
                            );
                        }
                    });
                    ui.menu_button(tr("Database"), |ui| {
                        item(
                            ui,
                            actions,
                            tr("New connection…"),
                            "",
                            true,
                            Action::ConnectionForm,
                        );
                        item(
                            ui,
                            actions,
                            tr("Import / export saved connections…"),
                            "",
                            true,
                            Action::OpenProfileTransfer,
                        );
                        ui.separator();
                        ui.menu_button(tr("Saved connections"), |ui| {
                            if app.profiles.is_empty() {
                                ui.label(tr("No saved connections"));
                            }
                            for profile in &app.profiles {
                                item(
                                    ui,
                                    actions,
                                    &profile.name,
                                    "",
                                    !app.sessions.contains_key(&profile.id),
                                    Action::Connect(profile.id.clone()),
                                );
                            }
                        });
                        ui.menu_button(tr("Edit saved connection"), |ui| {
                            if app.profiles.is_empty() {
                                ui.label(tr("No saved connections"));
                            }
                            for profile in &app.profiles {
                                item(
                                    ui,
                                    actions,
                                    &profile.name,
                                    "",
                                    true,
                                    Action::Edit(profile.id.clone()),
                                );
                            }
                        });
                        if let Some(profile) = tab.and_then(|t| t.profile.clone()) {
                            ui.separator();
                            item(
                                ui,
                                actions,
                                tr("Edit current connection…"),
                                "",
                                app.get_profile(&profile).is_some(),
                                Action::Edit(profile.clone()),
                            );
                            item(
                                ui,
                                actions,
                                tr("Refresh schema tree"),
                                "",
                                connected,
                                Action::Refresh(profile.clone()),
                            );
                            ui.menu_button(tr("Server monitor"), |ui| {
                                item(
                                    ui,
                                    actions,
                                    tr("Active sessions (PROCESSLIST)"),
                                    "",
                                    connected,
                                    Action::OpenMonitor(
                                        profile.clone(),
                                        db::MonitorKind::Processes,
                                    ),
                                );
                                item(
                                    ui,
                                    actions,
                                    tr("Server variables"),
                                    "",
                                    connected,
                                    Action::OpenMonitor(
                                        profile.clone(),
                                        db::MonitorKind::Variables,
                                    ),
                                );
                                item(
                                    ui,
                                    actions,
                                    tr("Server status"),
                                    "",
                                    connected,
                                    Action::OpenMonitor(profile.clone(), db::MonitorKind::Status),
                                );
                                ui.separator();
                                item(
                                    ui,
                                    actions,
                                    tr("Locks & deadlocks"),
                                    "",
                                    connected,
                                    Action::OpenMonitor(profile.clone(), db::MonitorKind::Locks),
                                );
                                item(
                                    ui,
                                    actions,
                                    tr("Slow / Top SQL"),
                                    "",
                                    connected,
                                    Action::OpenMonitor(profile.clone(), db::MonitorKind::SlowSql),
                                );
                                item(
                                    ui,
                                    actions,
                                    tr("Tables & indexes"),
                                    "",
                                    connected,
                                    Action::OpenMonitor(
                                        profile.clone(),
                                        db::MonitorKind::TableHealth,
                                    ),
                                );
                                item(
                                    ui,
                                    actions,
                                    tr("Replication & binlog"),
                                    "",
                                    connected,
                                    Action::OpenMonitor(
                                        profile.clone(),
                                        db::MonitorKind::Replication,
                                    ),
                                );
                            });
                            item(
                                ui,
                                actions,
                                tr("Users & roles"),
                                "",
                                connected,
                                Action::OpenUsers(profile.clone()),
                            );
                            ui.separator();
                            item(
                                ui,
                                actions,
                                tr("Disconnect"),
                                "",
                                connected && !busy,
                                Action::Disconnect(profile),
                            );
                        }
                    });
                    ui.menu_button(tr("Tools"), |ui| {
                        let resolved_profile = tab
                            .and_then(|t| t.profile.clone())
                            .filter(|pid| app.sessions.get(pid).is_some_and(|s| s.info.is_some()))
                            .or_else(|| {
                                app.preferred.clone().filter(|pid| {
                                    app.sessions.get(pid).is_some_and(|s| s.info.is_some())
                                })
                            })
                            .or_else(|| {
                                app.sessions
                                    .iter()
                                    .find(|(_, s)| s.info.is_some())
                                    .map(|(pid, _)| pid.clone())
                            });
                        let resolved_session = resolved_profile
                            .as_deref()
                            .and_then(|pid| app.sessions.get(pid));
                        let resolved_schema = tab
                            .and_then(|t| match &t.content {
                                Content::Query(q) => q.schema.clone(),
                                Content::Object(i) => Some(i.object.schema.clone()),
                                _ => None,
                            })
                            .or_else(|| resolved_session.and_then(|s| s.default_schema.clone()))
                            .unwrap_or_default();

                        item(
                            ui,
                            actions,
                            tr("Global object & data search…"),
                            "",
                            any_connected,
                            Action::OpenGlobalSearch(None),
                        );
                        item(
                            ui,
                            actions,
                            tr("Import data…"),
                            "",
                            resolved_profile.is_some(),
                            Action::OpenImport {
                                profile: resolved_profile.clone().unwrap_or_default(),
                                schema: resolved_schema.clone(),
                                table: None,
                            },
                        );
                        item(
                            ui,
                            actions,
                            tr("SQL Backup & Large Script Runner…"),
                            "",
                            any_connected,
                            Action::OpenBackupRestore,
                        );
                        item(
                            ui,
                            actions,
                            tr("Cross-connection data transfer…"),
                            "",
                            any_connected,
                            Action::OpenDataTransfer(None),
                        );
                        ui.separator();
                        item(
                            ui,
                            actions,
                            tr("Schema Diff & Migration…"),
                            "",
                            any_connected,
                            Action::OpenSchemaDiff,
                        );
                        item(
                            ui,
                            actions,
                            tr("Table data compare…"),
                            "",
                            any_connected,
                            Action::OpenDataCompare(None),
                        );
                        item(
                            ui,
                            actions,
                            tr("ER Diagram"),
                            "",
                            resolved_profile.is_some() && !resolved_schema.is_empty(),
                            Action::OpenErDiagram(
                                resolved_profile.clone().unwrap_or_default(),
                                resolved_schema.clone(),
                            ),
                        );
                        item(
                            ui,
                            actions,
                            tr("Visual query builder…"),
                            "",
                            resolved_profile.is_some() && !resolved_schema.is_empty(),
                            Action::OpenQueryBuilder(
                                resolved_profile.unwrap_or_default(),
                                resolved_schema,
                            ),
                        );
                        ui.separator();
                        item(
                            ui,
                            actions,
                            tr("Export data dictionary…"),
                            "",
                            any_connected,
                            Action::OpenDataDictionary(None),
                        );
                        item(
                            ui,
                            actions,
                            tr("Code generator…"),
                            "",
                            any_connected,
                            Action::OpenCodegen(None),
                        );
                        item(
                            ui,
                            actions,
                            tr("Mock data generator…"),
                            "",
                            any_connected,
                            Action::OpenMockData(None),
                        );
                        item(
                            ui,
                            actions,
                            tr("Scheduled tasks…"),
                            "",
                            true,
                            Action::OpenScheduler,
                        );
                    });
                    ui.menu_button(tr("Settings"), |ui| {
                        item(
                            ui,
                            actions,
                            tr("Preferences…"),
                            "Ctrl+,",
                            true,
                            Action::Settings,
                        );
                        item(
                            ui,
                            actions,
                            tr("AI assistant settings…"),
                            "",
                            true,
                            Action::OpenAiSettings,
                        );
                        ui.separator();
                        ui.menu_button(tr("Language"), |ui| {
                            for language in Language::ALL {
                                if ui
                                    .selectable_label(
                                        app.settings.language == language,
                                        language.label(),
                                    )
                                    .clicked()
                                {
                                    actions.push(Action::Language(language));
                                    ui.close();
                                }
                            }
                        });
                        ui.menu_button(tr("Theme"), |ui| {
                            for theme in Theme::ALL {
                                if ui
                                    .selectable_label(
                                        app.settings.theme == theme,
                                        tr(theme.label()),
                                    )
                                    .clicked()
                                {
                                    actions.push(Action::Theme(theme));
                                    ui.close();
                                }
                            }
                        });
                    });
                    ui.menu_button(tr("Help"), |ui| {
                        item(
                            ui,
                            actions,
                            tr("Keyboard shortcuts"),
                            "",
                            true,
                            Action::Shortcuts,
                        );
                        ui.separator();
                        item(
                            ui,
                            actions,
                            tr("Check for updates…"),
                            "",
                            true,
                            Action::CheckUpdates,
                        );
                        item(
                            ui,
                            actions,
                            tr("About Dockline SQL"),
                            "",
                            true,
                            Action::About,
                        );
                    });
                    #[cfg(windows)]
                    chrome::drag_area(ui, &title_hint);
                });
        });
}
