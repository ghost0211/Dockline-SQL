use super::locale::{msg, tr};
use super::{App, Load, style::*};
use crate::{
    backup::{BackupJob, BackupProgress, RestoreJob, RestoreProgress},
    db,
    profiles::Environment,
};
use eframe::egui::*;
use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, TryRecvError},
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BackupMode {
    ExportSql,
    RestoreScript,
}

pub(super) struct BackupRestoreDialog {
    pub mode: BackupMode,
    pub profile_id: String,
    pub schema: String,
    pub selected_tables: BTreeSet<String>,
    pub tables_initialized_for: Option<(String, String)>,
    pub include_structure: bool,
    pub include_data: bool,
    pub include_views: bool,
    pub include_routines: bool,
    pub include_triggers: bool,
    pub include_events: bool,
    pub drop_if_exists: bool,
    pub disable_fk_checks: bool,
    pub batch_rows: usize,
    pub restore_path: Option<PathBuf>,
    pub restore_use_tx: bool,
    pub restore_continue_on_error: bool,
    pub backup_running: Option<(Receiver<BackupProgress>, Arc<AtomicBool>)>,
    pub backup_progress: Option<BackupProgress>,
    pub restore_running: Option<(Receiver<RestoreProgress>, Arc<AtomicBool>)>,
    pub restore_progress: Option<RestoreProgress>,
    pub error: Option<String>,
}

impl BackupRestoreDialog {
    pub fn new(profile_id: String, schema: String, mode: BackupMode) -> Self {
        Self {
            mode,
            profile_id,
            schema,
            selected_tables: BTreeSet::new(),
            tables_initialized_for: None,
            include_structure: true,
            include_data: true,
            include_views: true,
            include_routines: true,
            include_triggers: true,
            include_events: false,
            drop_if_exists: true,
            disable_fk_checks: true,
            batch_rows: 200,
            restore_path: None,
            restore_use_tx: false,
            restore_continue_on_error: false,
            backup_running: None,
            backup_progress: None,
            restore_running: None,
            restore_progress: None,
            error: None,
        }
    }

    fn poll(&mut self) {
        if let Some((rx, _)) = &self.backup_running {
            let mut finished = false;
            loop {
                match rx.try_recv() {
                    Ok(p) => {
                        if matches!(p, BackupProgress::Done { .. } | BackupProgress::Error(_)) {
                            finished = true;
                        }
                        self.backup_progress = Some(p);
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        finished = true;
                        break;
                    }
                }
            }
            if finished {
                self.backup_running = None;
            }
        }
        if let Some((rx, _)) = &self.restore_running {
            let mut finished = false;
            loop {
                match rx.try_recv() {
                    Ok(p) => {
                        if matches!(p, RestoreProgress::Done { .. } | RestoreProgress::Fatal(_)) {
                            finished = true;
                        }
                        self.restore_progress = Some(p);
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        finished = true;
                        break;
                    }
                }
            }
            if finished {
                self.restore_running = None;
            }
        }
    }
}

pub(super) fn show(ctx: &Context, app: &mut App, state: &mut BackupRestoreDialog) -> bool {
    state.poll();
    let is_busy = state.backup_running.is_some() || state.restore_running.is_some();
    if is_busy {
        ctx.request_repaint_after(std::time::Duration::from_millis(120));
    }

    let online_profiles: Vec<(String, String, bool, Environment, Vec<String>)> = app
        .profiles
        .iter()
        .filter_map(|p| {
            let s = app.sessions.get(&p.id)?;
            s.info.as_ref()?;
            let schemas = match &s.schemas {
                Load::Ready(list) => list.clone(),
                _ => Vec::new(),
            };
            Some((
                p.id.clone(),
                p.name.clone(),
                p.read_only,
                p.environment,
                schemas,
            ))
        })
        .collect();

    if state.profile_id.is_empty()
        && let Some((id, _, _, _, schemas)) = online_profiles.first()
    {
        state.profile_id = id.clone();
        if state.schema.is_empty()
            && let Some(first) = schemas.first()
        {
            state.schema = first.clone();
        }
    }

    // Request tables for selected schema if not loaded yet
    let tables: Vec<String> = app
        .sessions
        .get(&state.profile_id)
        .and_then(|s| s.groups.get(&state.schema)?.get(&db::ObjectKind::Table))
        .and_then(|g| match &g.objects {
            Some(Load::Ready(list)) => Some(list.iter().map(|o| o.name.clone()).collect()),
            _ => None,
        })
        .unwrap_or_default();

    let key = (state.profile_id.clone(), state.schema.clone());
    if !tables.is_empty() && state.tables_initialized_for.as_ref() != Some(&key) {
        state.selected_tables = tables.iter().cloned().collect();
        state.tables_initialized_for = Some(key);
    }

    let (_, prof_name, read_only, env, schemas) = online_profiles
        .iter()
        .find(|(id, _, _, _, _)| id == &state.profile_id)
        .cloned()
        .unwrap_or_else(|| {
            (
                String::new(),
                String::new(),
                false,
                Environment::Default,
                Vec::new(),
            )
        });

    let modal_w = (ctx.content_rect().width() - 80.0).clamp(560.0, 760.0);
    let mut close = false;
    let mut start_backup = false;
    let mut start_restore = false;

    let resp = modal("backup restore dialog").show(ctx, |ui| {
        ui.set_width(modal_w);
        ui.horizontal(|ui| {
            ui.label(text(tr("SQL Backup & Large Script Runner"), 18.0, palette().ink).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled_ui(!is_busy, |ui| {
                    ui.selectable_value(
                        &mut state.mode,
                        BackupMode::RestoreScript,
                        tr("Run large SQL script"),
                    );
                    ui.selectable_value(
                        &mut state.mode,
                        BackupMode::ExportSql,
                        tr("Export database / tables"),
                    );
                });
            });
        });
        ui.add_space(6.0);

        ui.add_enabled_ui(!is_busy, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(text(tr("Connection"), 12.0, palette().muted));
                ComboBox::from_id_salt("backup_prof")
                    .width(180.0)
                    .selected_text(&prof_name)
                    .show_ui(ui, |ui| {
                        for (id, name, _, _, _) in &online_profiles {
                            ui.selectable_value(&mut state.profile_id, id.clone(), name);
                        }
                    });
                ui.label(text(tr("Database"), 12.0, palette().muted));
                let prev_schema = state.schema.clone();
                ComboBox::from_id_salt("backup_schema")
                    .width(160.0)
                    .selected_text(&state.schema)
                    .show_ui(ui, |ui| {
                        for s in &schemas {
                            ui.selectable_value(&mut state.schema, s.clone(), s);
                        }
                    });
                if state.schema != prev_schema {
                    state.tables_initialized_for = None;
                    state.selected_tables.clear();
                }
            });
        });
        ui.add_space(6.0);

        match state.mode {
            BackupMode::ExportSql => {
                ui.add_enabled_ui(!is_busy, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(text(
                            msg!(
                                "Tables ({} / {} selected)",
                                "数据表（已选 {} / {}）",
                                state.selected_tables.len(),
                                tables.len()
                            ),
                            12.0,
                            palette().muted,
                        ));
                        if button(ui, None, tr("Select all"), ButtonKind::Ghost).clicked() {
                            state.selected_tables = tables.iter().cloned().collect();
                        }
                        if button(ui, None, tr("Clear"), ButtonKind::Ghost).clicked() {
                            state.selected_tables.clear();
                        }
                    });
                    Frame::new()
                        .fill(palette().canvas)
                        .stroke(Stroke::new(1.0_f32, palette().border))
                        .corner_radius(6)
                        .inner_margin(Margin::symmetric(8, 6))
                        .show(ui, |ui| {
                            ScrollArea::vertical().max_height(150.0).show(ui, |ui| {
                                if tables.is_empty() {
                                    ui.label(text(
                                        tr("Expand Tables in the sidebar or click Refresh if table list is not yet loaded."),
                                        11.5,
                                        palette().muted,
                                    ));
                                } else {
                                    ui.horizontal_wrapped(|ui| {
                                        for t in &tables {
                                            let mut checked = state.selected_tables.contains(t);
                                            if ui.checkbox(&mut checked, t).changed() {
                                                if checked {
                                                    state.selected_tables.insert(t.clone());
                                                } else {
                                                    state.selected_tables.remove(t);
                                                }
                                            }
                                        }
                                    });
                                }
                            });
                        });
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.checkbox(&mut state.include_structure, tr("Structure (DDL)"));
                        ui.checkbox(&mut state.include_data, tr("Data (INSERT)"));
                        ui.checkbox(&mut state.drop_if_exists, tr("DROP IF EXISTS"));
                        ui.checkbox(&mut state.disable_fk_checks, tr("Disable FK checks"));
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.checkbox(&mut state.include_views, tr("Views"));
                        ui.checkbox(&mut state.include_routines, tr("Procedures & Functions"));
                        ui.checkbox(&mut state.include_triggers, tr("Triggers"));
                        ui.checkbox(&mut state.include_events, tr("Events"));
                    });
                });

                if let Some(p) = &state.backup_progress {
                    ui.add_space(6.0);
                    match p {
                        BackupProgress::Running {
                            current_object,
                            completed_objects,
                            total_objects,
                            rows_exported,
                        } => {
                            let frac = if *total_objects == 0 {
                                0.0
                            } else {
                                *completed_objects as f32 / *total_objects as f32
                            };
                            ui.add(ProgressBar::new(frac).text(msg!(
                                "Dumping {current_object} ({completed_objects}/{total_objects}, {rows_exported} rows)…",
                                "正在导出 {current_object}（{completed_objects}/{total_objects}，{rows_exported} 行）…"
                            )));
                        }
                        BackupProgress::Done {
                            objects,
                            rows,
                            path,
                            cancelled,
                        } => {
                            let label = if *cancelled {
                                tr("Backup cancelled.").to_owned()
                            } else {
                                msg!(
                                    "Backup complete: {objects} objects, {rows} rows -> {}",
                                    "备份完成：{objects} 个对象，{rows} 行 -> {}",
                                    path.display()
                                )
                            };
                            ui.label(text(label, 12.5, palette().accent).strong());
                        }
                        BackupProgress::Error(e) => {
                            ui.label(text(e, 12.0, palette().error));
                        }
                    }
                }
            }
            BackupMode::RestoreScript => {
                if read_only {
                    ui.label(text(
                        tr("Read-only connection: SQL script restore is disabled."),
                        12.5,
                        palette().error,
                    ));
                } else if env == Environment::Production {
                    frame(palette().error_bg, 8, 6).corner_radius(6).show(ui, |ui| {
                        ui.label(text(
                            tr("WARNING: Target is a PRODUCTION connection. Verify the SQL script carefully before running."),
                            12.0,
                            palette().error,
                        ));
                    });
                    ui.add_space(4.0);
                }
                ui.add_enabled_ui(!is_busy, |ui| {
                    ui.horizontal(|ui| {
                        if button(ui, Some(Icon::Open), tr("Choose .sql file…"), ButtonKind::Outline)
                            .clicked()
                            && let Some(p) = rfd::FileDialog::new()
                                .add_filter(tr("SQL files"), &["sql", "txt"])
                                .pick_file()
                        {
                            state.restore_path = Some(p);
                            state.restore_progress = None;
                        }
                        if let Some(p) = &state.restore_path {
                            let size_mb = std::fs::metadata(p)
                                .map(|m| m.len() as f64 / (1024.0 * 1024.0))
                                .unwrap_or(0.0);
                            ui.label(text(
                                format!("{} ({size_mb:.2} MiB)", p.display()),
                                12.0,
                                palette().ink,
                            ));
                        } else {
                            ui.label(text(
                                tr("Streams large .sql dump files directly to MySQL without loading into memory."),
                                12.0,
                                palette().muted,
                            ));
                        }
                    });
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.checkbox(
                            &mut state.restore_use_tx,
                            tr("Wrap in transaction (for pure DML scripts)"),
                        );
                        ui.checkbox(
                            &mut state.restore_continue_on_error,
                            tr("Continue on statement errors"),
                        );
                    });
                });

                if let Some(p) = &state.restore_progress {
                    ui.add_space(6.0);
                    match p {
                        RestoreProgress::Running {
                            bytes_read,
                            total_bytes,
                            statements_ok,
                            statements_failed,
                        } => {
                            let frac = if *total_bytes == 0 {
                                0.0
                            } else {
                                (*bytes_read as f64 / *total_bytes as f64).clamp(0.0, 1.0) as f32
                            };
                            ui.add(ProgressBar::new(frac).text(msg!(
                                "Executed {statements_ok} ok, {statements_failed} failed ({:.1}%)…",
                                "已执行 {statements_ok} 成功，{statements_failed} 失败（{:.1}%）…",
                                frac * 100.0
                            )));
                        }
                        RestoreProgress::Done {
                            statements_ok,
                            statements_failed,
                            rolled_back,
                            cancelled,
                            errors,
                        } => {
                            let summary = if *cancelled {
                                msg!(
                                    "Script cancelled ({statements_ok} ok, {statements_failed} failed).",
                                    "脚本执行已取消（成功 {statements_ok}，失败 {statements_failed}）。"
                                )
                            } else if *rolled_back {
                                msg!(
                                    "Script failed and rolled back ({statements_failed} errors).",
                                    "脚本执行失败并已回滚（{statements_failed} 处错误）。"
                                )
                            } else {
                                msg!(
                                    "Script finished: {statements_ok} statements succeeded, {statements_failed} failed.",
                                    "脚本执行完成：成功 {statements_ok} 条，失败 {statements_failed} 条。"
                                )
                            };
                            ui.label(
                                text(
                                    summary,
                                    12.5,
                                    if *statements_failed == 0 && !*cancelled && !*rolled_back {
                                        palette().accent
                                    } else {
                                        palette().error
                                    },
                                )
                                .strong(),
                            );
                            for e in errors.iter().take(6) {
                                ui.label(text(e, 11.5, palette().error));
                            }
                        }
                        RestoreProgress::Fatal(e) => {
                            ui.label(text(e, 12.0, palette().error));
                        }
                    }
                }
            }
        }

        if let Some(err) = &state.error {
            ui.add_space(4.0);
            ui.label(text(err, 12.0, palette().error));
        }
        ui.add_space(10.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if is_busy {
                if button(ui, Some(Icon::Stop), tr("Cancel"), ButtonKind::Danger).clicked() {
                    if let Some((_, c)) = &state.backup_running {
                        c.store(true, Ordering::Relaxed);
                    }
                    if let Some((_, c)) = &state.restore_running {
                        c.store(true, Ordering::Relaxed);
                    }
                }
            } else {
                match state.mode {
                    BackupMode::ExportSql => {
                        let ready = !state.profile_id.is_empty()
                            && !state.schema.is_empty()
                            && (!state.selected_tables.is_empty()
                                || state.include_views
                                || state.include_routines
                                || state.include_triggers
                                || state.include_events);
                        if ui
                            .add_enabled_ui(ready, |ui| {
                                button(ui, Some(Icon::Export), tr("Export SQL…"), ButtonKind::Primary)
                            })
                            .inner
                            .clicked()
                        {
                            start_backup = true;
                        }
                    }
                    BackupMode::RestoreScript => {
                        let ready = !read_only
                            && !state.profile_id.is_empty()
                            && state.restore_path.is_some();
                        let kind = if env == Environment::Production {
                            ButtonKind::Danger
                        } else {
                            ButtonKind::Primary
                        };
                        if ui
                            .add_enabled_ui(ready, |ui| {
                                button(ui, Some(Icon::Play), tr("Execute script"), kind)
                            })
                            .inner
                            .clicked()
                        {
                            start_restore = true;
                        }
                    }
                }
            }
            if button(ui, None, tr("Close"), ButtonKind::Ghost).clicked() {
                if let Some((_, c)) = &state.backup_running {
                    c.store(true, Ordering::Relaxed);
                }
                if let Some((_, c)) = &state.restore_running {
                    c.store(true, Ordering::Relaxed);
                }
                close = true;
            }
        });
    });

    if start_backup {
        state.error = None;
        if let Some(path) = rfd::FileDialog::new()
            .add_filter(tr("SQL files"), &["sql"])
            .set_file_name(format!("{}_backup.sql", state.schema))
            .save_file()
            && let Some(session) = app.sessions.get(&state.profile_id)
        {
            let cancel = Arc::new(AtomicBool::new(false));
            let job = BackupJob {
                schema: state.schema.clone(),
                tables: state.selected_tables.iter().cloned().collect(),
                include_views: state.include_views,
                include_routines: state.include_routines,
                include_triggers: state.include_triggers,
                include_events: state.include_events,
                include_structure: state.include_structure,
                include_data: state.include_data,
                drop_if_exists: state.drop_if_exists,
                disable_fk_checks: state.disable_fk_checks,
                batch_rows: state.batch_rows,
                path,
            };
            match session.workers.start_backup(job, Arc::clone(&cancel)) {
                Ok(rx) => {
                    state.backup_progress = None;
                    state.backup_running = Some((rx, cancel));
                }
                Err(e) => state.error = Some(e),
            }
        }
    }

    if start_restore
        && let Some(path) = state.restore_path.clone()
        && let Some(session) = app.sessions.get(&state.profile_id)
    {
        state.error = None;
        let cancel = Arc::new(AtomicBool::new(false));
        let job = RestoreJob {
            path,
            default_schema: (!state.schema.is_empty()).then(|| state.schema.clone()),
            use_transaction: state.restore_use_tx,
            continue_on_error: state.restore_continue_on_error,
        };
        match session.workers.start_restore(job, Arc::clone(&cancel)) {
            Ok(rx) => {
                state.restore_progress = None;
                state.restore_running = Some((rx, cancel));
            }
            Err(e) => state.error = Some(e),
        }
    }

    // Trigger loading tables for the selected schema if needed
    if tables.is_empty()
        && !state.profile_id.is_empty()
        && !state.schema.is_empty()
        && let Some(session) = app.sessions.get_mut(&state.profile_id)
    {
        let group = session
            .groups
            .entry(state.schema.clone())
            .or_default()
            .entry(db::ObjectKind::Table)
            .or_default();
        if group.objects.is_none() {
            super::request_objects(
                &session.workers,
                &state.schema,
                db::ObjectKind::Table,
                group,
            );
        }
    }

    !(close || resp.should_close())
}
