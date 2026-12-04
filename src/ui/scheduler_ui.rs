use super::locale::{msg, tr};
use super::{Action, Load, Session, style::*};
use crate::{
    db::ExportFormat,
    profiles::Profile,
    scheduler::{self, ScheduleKind, ScheduledTask, TaskActionKind},
};
use eframe::egui::*;
use std::collections::{HashMap, HashSet};

pub(super) struct SchedulerView {
    pub selected_id: Option<String>,
    pub feedback: Option<(String, bool)>,
}

impl SchedulerView {
    pub fn new(tasks: &[ScheduledTask]) -> Self {
        Self {
            selected_id: tasks.first().map(|t| t.id.clone()),
            feedback: None,
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn show(
    ui: &mut Ui,
    tab_id: u64,
    profiles: &[Profile],
    sessions: &HashMap<String, Session>,
    tasks: &mut Vec<ScheduledTask>,
    running_tasks: &HashSet<String>,
    view: &mut SchedulerView,
    actions: &mut Vec<Action>,
) {
    let mut dirty = false;

    let bar = frame(palette().canvas, 12, 8).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(text(tr("Scheduled tasks"), 14.5, palette().ink).strong());
            ui.label(text(
                tr("Runs automatically while Dockline SQL is open and target connection is online"),
                11.5,
                palette().muted,
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, Some(Icon::Plus), tr("New task"), ButtonKind::Primary).clicked() {
                    let default_pid = sessions
                        .keys()
                        .next()
                        .cloned()
                        .or_else(|| profiles.first().map(|p| p.id.clone()))
                        .unwrap_or_default();
                    let default_schema = sessions
                        .get(&default_pid)
                        .and_then(|s| s.default_schema.clone())
                        .unwrap_or_default();
                    let task = ScheduledTask {
                        profile_id: default_pid,
                        schema: default_schema,
                        ..Default::default()
                    };
                    let id = task.id.clone();
                    tasks.push(task);
                    view.selected_id = Some(id);
                    dirty = true;
                }
            });
        });
        if let Some((msg_text, is_err)) = &view.feedback {
            ui.add_space(4.0);
            ui.label(text(
                msg_text,
                12.0,
                if *is_err {
                    palette().error
                } else {
                    palette().accent
                },
            ));
        }
    });
    ui.painter().hline(
        bar.response.rect.x_range(),
        bar.response.rect.bottom() - 0.5,
        Stroke::new(1.0_f32, palette().border),
    );

    if tasks.is_empty() {
        empty(
            ui,
            Icon::Event,
            tr("No scheduled tasks yet"),
            tr(
                "Click New task to schedule recurring SQL scripts, automated query exports, or schema backups.",
            ),
        );
        return;
    }

    if view
        .selected_id
        .as_deref()
        .is_none_or(|id| !tasks.iter().any(|t| t.id == id))
    {
        view.selected_id = tasks.first().map(|t| t.id.clone());
    }

    // Left task list
    SidePanel::left(Id::new(("sched_list", tab_id)))
        .default_width(275.0)
        .min_width(210.0)
        .frame(frame(palette().canvas, 8, 8))
        .show_inside(ui, |ui| {
            ScrollArea::vertical()
                .id_salt(("sched_list_scroll", tab_id))
                .show(ui, |ui| {
                    for task in tasks.iter_mut() {
                        let selected = view.selected_id.as_deref() == Some(task.id.as_str());
                        let is_running = running_tasks.contains(&task.id);
                        let bg = if selected {
                            palette().selection
                        } else {
                            palette().surface
                        };
                        let resp = frame(bg, 8, 6)
                            .corner_radius(6)
                            .stroke(Stroke::new(
                                1.0_f32,
                                if selected {
                                    palette().accent
                                } else {
                                    palette().border
                                },
                            ))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    if ui.checkbox(&mut task.enabled, "").changed() {
                                        dirty = true;
                                    }
                                    ui.vertical(|ui| {
                                        ui.label(text(&task.name, 12.5, palette().ink).strong());
                                        ui.horizontal(|ui| {
                                            ui.label(text(
                                                task.schedule_summary(),
                                                11.0,
                                                palette().muted,
                                            ));
                                            if is_running {
                                                ui.spinner();
                                            } else if let Some(last) = task.logs.first() {
                                                pill(
                                                    ui,
                                                    if last.success {
                                                        tr("OK")
                                                    } else {
                                                        tr("Fail")
                                                    },
                                                    if last.success {
                                                        palette().soft
                                                    } else {
                                                        palette().error_bg
                                                    },
                                                    if last.success {
                                                        palette().accent
                                                    } else {
                                                        palette().error
                                                    },
                                                );
                                            }
                                        });
                                    });
                                });
                            })
                            .response;
                        if resp.interact(Sense::click()).clicked() {
                            view.selected_id = Some(task.id.clone());
                        }
                        ui.add_space(6.0);
                    }
                });
        });

    let mut delete_id: Option<String> = None;
    if let Some(sel_id) = view.selected_id.clone()
        && let Some(task) = tasks.iter_mut().find(|t| t.id == sel_id)
    {
        let is_running = running_tasks.contains(&task.id);
        let online = sessions
            .get(&task.profile_id)
            .is_some_and(|s| s.info.is_some());
        let schemas: Vec<String> = sessions
            .get(&task.profile_id)
            .map(|s| match &s.schemas {
                Load::Ready(list) => list.clone(),
                _ => Vec::new(),
            })
            .unwrap_or_default();

        // Bottom logs panel
        TopBottomPanel::bottom(Id::new(("sched_logs", tab_id)))
            .resizable(true)
            .default_height(190.0)
            .min_height(120.0)
            .frame(frame(palette().canvas, 12, 8))
            .show_inside(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        text(
                            msg!("Execution history ({})", "执行记录 ({})", task.logs.len()),
                            12.5,
                            palette().ink,
                        )
                        .strong(),
                    );
                    if !task.logs.is_empty()
                        && button(ui, None, tr("Clear logs"), ButtonKind::Ghost).clicked()
                    {
                        task.logs.clear();
                        dirty = true;
                    }
                });
                ui.separator();
                if task.logs.is_empty() {
                    ui.label(text(
                        tr("No executions recorded yet. Click Run now or enable the schedule."),
                        12.0,
                        palette().muted,
                    ));
                } else {
                    ScrollArea::vertical()
                        .id_salt(("sched_logs_scroll", tab_id))
                        .show(ui, |ui| {
                            for (i, log) in task.logs.iter().enumerate() {
                                let bg = if i.is_multiple_of(2) {
                                    palette().surface
                                } else {
                                    palette().stripe
                                };
                                frame(bg, 8, 4).show(ui, |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        pill(
                                            ui,
                                            if log.success { tr("OK") } else { tr("Error") },
                                            if log.success {
                                                palette().soft
                                            } else {
                                                palette().error_bg
                                            },
                                            if log.success {
                                                palette().accent
                                            } else {
                                                palette().error
                                            },
                                        );
                                        ui.label(
                                            text(
                                                scheduler::format_timestamp_display(
                                                    log.started_unix,
                                                    task.tz_offset_hours,
                                                ),
                                                11.5,
                                                palette().muted,
                                            )
                                            .monospace(),
                                        );
                                        ui.label(text(
                                            format!("{} ms", log.elapsed_ms),
                                            11.5,
                                            palette().muted,
                                        ));
                                        ui.label(text(&log.summary, 12.0, palette().ink));
                                        if let Some(p) = &log.output_path {
                                            let ps = p.display().to_string();
                                            ui.label(text(&ps, 11.5, palette().accent).monospace());
                                            if button(ui, Some(Icon::Copy), "", ButtonKind::Ghost)
                                                .on_hover_text(tr("Copy path"))
                                                .clicked()
                                            {
                                                ui.ctx().copy_text(ps);
                                            }
                                        }
                                        if let Some(err) = &log.error {
                                            ui.label(text(err, 11.5, palette().error));
                                        }
                                    });
                                });
                            }
                        });
                }
            });

        // Main editor form
        CentralPanel::default()
            .frame(frame(palette().surface, 14, 10))
            .show_inside(ui, |ui| {
                ScrollArea::vertical()
                    .id_salt(("sched_form", tab_id))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(text(tr("Task configuration"), 14.0, palette().ink).strong());
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if button(ui, Some(Icon::Trash), tr("Delete"), ButtonKind::Ghost)
                                    .clicked()
                                {
                                    delete_id = Some(task.id.clone());
                                }
                                if ui
                                    .add_enabled_ui(online && !is_running, |ui| {
                                        button(
                                            ui,
                                            Some(Icon::Play),
                                            if is_running {
                                                tr("Running…")
                                            } else {
                                                tr("Run now")
                                            },
                                            ButtonKind::Primary,
                                        )
                                    })
                                    .inner
                                    .on_disabled_hover_text(tr(
                                        "Connect the target server in the sidebar to run this task",
                                    ))
                                    .clicked()
                                {
                                    actions.push(Action::RunScheduledTaskNow(task.id.clone()));
                                }
                            });
                        });
                        ui.add_space(8.0);

                        Grid::new(("sched_cfg_grid", tab_id))
                            .num_columns(2)
                            .spacing(vec2(16.0, 8.0))
                            .show(ui, |ui| {
                                ui.label(text(tr("Task name"), 12.5, palette().ink));
                                dirty |= ui
                                    .add(TextEdit::singleline(&mut task.name).desired_width(300.0))
                                    .changed();
                                ui.end_row();

                                ui.label(text(tr("Enabled"), 12.5, palette().ink));
                                dirty |= ui
                                    .checkbox(
                                        &mut task.enabled,
                                        tr("Automatically execute on schedule"),
                                    )
                                    .changed();
                                ui.end_row();

                                ui.label(text(tr("Connection"), 12.5, palette().ink));
                                ui.horizontal(|ui| {
                                    let conn_name = profiles
                                        .iter()
                                        .find(|p| p.id == task.profile_id)
                                        .map_or(tr("Select connection"), |p| p.name.as_str());
                                    ComboBox::from_id_salt(("sched_conn", tab_id))
                                        .width(200.0)
                                        .selected_text(conn_name)
                                        .show_ui(ui, |ui| {
                                            for p in profiles {
                                                if ui
                                                    .selectable_label(
                                                        task.profile_id == p.id,
                                                        &p.name,
                                                    )
                                                    .clicked()
                                                {
                                                    task.profile_id = p.id.clone();
                                                    dirty = true;
                                                }
                                            }
                                        });
                                    pill(
                                        ui,
                                        if online { tr("Online") } else { tr("Offline") },
                                        if online {
                                            palette().soft
                                        } else {
                                            palette().warn_bg
                                        },
                                        if online {
                                            palette().accent
                                        } else {
                                            palette().warn
                                        },
                                    );
                                });
                                ui.end_row();

                                ui.label(text(tr("Schema"), 12.5, palette().ink));
                                ui.horizontal(|ui| {
                                    dirty |= ui
                                        .add(
                                            TextEdit::singleline(&mut task.schema)
                                                .hint_text(tr("Default schema"))
                                                .desired_width(180.0),
                                        )
                                        .changed();
                                    if !schemas.is_empty() {
                                        ComboBox::from_id_salt(("sched_schema_pick", tab_id))
                                            .width(24.0)
                                            .selected_text("")
                                            .show_ui(ui, |ui| {
                                                for sc in &schemas {
                                                    if ui
                                                        .selectable_label(&task.schema == sc, sc)
                                                        .clicked()
                                                    {
                                                        task.schema = sc.clone();
                                                        dirty = true;
                                                    }
                                                }
                                            });
                                    }
                                });
                                ui.end_row();

                                ui.label(text(tr("Action type"), 12.5, palette().ink));
                                ComboBox::from_id_salt(("sched_kind", tab_id))
                                    .width(200.0)
                                    .selected_text(tr(task.kind.label()))
                                    .show_ui(ui, |ui| {
                                        for k in TaskActionKind::ALL {
                                            if ui
                                                .selectable_value(&mut task.kind, k, tr(k.label()))
                                                .changed()
                                            {
                                                dirty = true;
                                            }
                                        }
                                    });
                                ui.end_row();

                                ui.label(text(tr("Schedule"), 12.5, palette().ink));
                                ui.horizontal_wrapped(|ui| {
                                    ComboBox::from_id_salt(("sched_mode", tab_id))
                                        .width(150.0)
                                        .selected_text(tr(task.schedule_kind.label()))
                                        .show_ui(ui, |ui| {
                                            for sk in ScheduleKind::ALL {
                                                if ui
                                                    .selectable_value(
                                                        &mut task.schedule_kind,
                                                        sk,
                                                        tr(sk.label()),
                                                    )
                                                    .changed()
                                                {
                                                    dirty = true;
                                                }
                                            }
                                        });
                                    match task.schedule_kind {
                                        ScheduleKind::IntervalMinutes => {
                                            dirty |= ui
                                                .add(
                                                    DragValue::new(&mut task.interval_minutes)
                                                        .range(1..=10_080)
                                                        .suffix(" min"),
                                                )
                                                .changed();
                                        }
                                        ScheduleKind::DailyTime => {
                                            dirty |= ui
                                                .add(
                                                    DragValue::new(&mut task.daily_hour)
                                                        .range(0..=23)
                                                        .suffix("h"),
                                                )
                                                .changed();
                                            ui.label(":");
                                            dirty |= ui
                                                .add(
                                                    DragValue::new(&mut task.daily_minute)
                                                        .range(0..=59)
                                                        .suffix("m"),
                                                )
                                                .changed();
                                            ui.label(text("UTC", 11.5, palette().muted));
                                            dirty |= ui
                                                .add(
                                                    DragValue::new(&mut task.tz_offset_hours)
                                                        .range(-12..=14),
                                                )
                                                .changed();
                                        }
                                    }
                                });
                                ui.end_row();

                                if matches!(
                                    task.kind,
                                    TaskActionKind::ExportQuery | TaskActionKind::BackupSchema
                                ) {
                                    ui.label(text(tr("Output folder"), 12.5, palette().ink));
                                    ui.horizontal(|ui| {
                                        let mut dir_str = task.output_dir.display().to_string();
                                        if ui
                                            .add(
                                                TextEdit::singleline(&mut dir_str)
                                                    .desired_width(260.0),
                                            )
                                            .changed()
                                        {
                                            task.output_dir = dir_str.into();
                                            dirty = true;
                                        }
                                        if button(
                                            ui,
                                            Some(Icon::Folder),
                                            tr("Browse…"),
                                            ButtonKind::Outline,
                                        )
                                        .clicked()
                                            && let Some(folder) =
                                                rfd::FileDialog::new().pick_folder()
                                        {
                                            task.output_dir = folder;
                                            dirty = true;
                                        }
                                    });
                                    ui.end_row();

                                    ui.label(text(tr("File prefix"), 12.5, palette().ink));
                                    ui.horizontal(|ui| {
                                        dirty |= ui
                                            .add(
                                                TextEdit::singleline(&mut task.file_prefix)
                                                    .desired_width(160.0),
                                            )
                                            .changed();
                                        if task.kind == TaskActionKind::ExportQuery {
                                            ComboBox::from_id_salt(("sched_exp_fmt", tab_id))
                                                .width(135.0)
                                                .selected_text(task.export_format.label())
                                                .show_ui(ui, |ui| {
                                                    for fmt in ExportFormat::ALL {
                                                        if ui
                                                            .selectable_value(
                                                                &mut task.export_format,
                                                                fmt,
                                                                fmt.label(),
                                                            )
                                                            .changed()
                                                        {
                                                            dirty = true;
                                                        }
                                                    }
                                                });
                                        } else {
                                            dirty |= ui
                                                .checkbox(
                                                    &mut task.backup_include_structure,
                                                    tr("Structure"),
                                                )
                                                .changed();
                                            dirty |= ui
                                                .checkbox(&mut task.backup_include_data, tr("Data"))
                                                .changed();
                                        }
                                    });
                                    ui.end_row();
                                }
                            });

                        if matches!(
                            task.kind,
                            TaskActionKind::RunSql | TaskActionKind::ExportQuery
                        ) {
                            ui.add_space(8.0);
                            ui.label(text(tr("SQL statement / script"), 12.5, palette().ink));
                            ui.add_space(4.0);
                            dirty |= ui
                                .add(
                                    TextEdit::multiline(&mut task.sql)
                                        .font(TextStyle::Monospace)
                                        .desired_rows(6)
                                        .desired_width(ui.available_width()),
                                )
                                .changed();
                        }
                    });
            });
    }

    if let Some(id) = delete_id {
        tasks.retain(|t| t.id != id);
        view.selected_id = tasks.first().map(|t| t.id.clone());
        dirty = true;
    }

    if dirty {
        match scheduler::save(tasks) {
            Ok(()) => view.feedback = None,
            Err(e) => view.feedback = Some((e, true)),
        }
    }
}
