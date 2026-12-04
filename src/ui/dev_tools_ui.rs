use super::locale::{msg, tr};
use super::{Action, Load, Session, style::*};
use crate::{
    db::{self, TableForeignKeyDef, TableStructure},
    dev_tools::{
        self, CodegenOptions, CodegenTarget, DictionaryFormat, DictionaryOptions, MockColumnRule,
        MockPlan, MockProgress,
    },
    profiles::{Environment, Profile},
    schema_diff::SchemaSnapshot,
};
use eframe::egui::*;
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, TryRecvError},
    },
};

type LoadedTableBundle = (
    TableStructure,
    Vec<TableForeignKeyDef>,
    HashMap<String, Vec<String>>,
);

// ============================================================================
// #12 Data Dictionary Export View
// ============================================================================

pub(super) struct DataDictionaryView {
    pub profile_id: String,
    pub schema: String,
    pub format: DictionaryFormat,
    pub options: DictionaryOptions,
    pub selected_tables: HashSet<String>,
    pub table_filter: String,
    pub loading: bool,
    pub rx: Option<Receiver<Result<SchemaSnapshot, db::Failure>>>,
    pub snapshot: Option<SchemaSnapshot>,
    pub preview_md: String,
    pub feedback: Option<(String, bool)>,
}

impl DataDictionaryView {
    pub fn new(profile_id: String, schema: String) -> Self {
        Self {
            profile_id,
            schema,
            format: DictionaryFormat::Markdown,
            options: DictionaryOptions::default(),
            selected_tables: HashSet::new(),
            table_filter: String::new(),
            loading: false,
            rx: None,
            snapshot: None,
            preview_md: String::new(),
            feedback: None,
        }
    }

    pub fn refresh_preview(&mut self) {
        if let Some(snap) = &self.snapshot {
            self.preview_md =
                dev_tools::render_dictionary_markdown(snap, &self.selected_tables, &self.options);
        }
    }

    pub fn poll(&mut self) {
        let Some(rx) = &self.rx else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(snap)) => {
                self.selected_tables = snap
                    .tables
                    .iter()
                    .map(|t| t.structure.name.clone())
                    .collect();
                self.snapshot = Some(snap);
                self.loading = false;
                self.rx = None;
                self.feedback = None;
                self.refresh_preview();
            }
            Ok(Err(err)) => {
                self.loading = false;
                self.rx = None;
                self.feedback = Some((err.display_text(), true));
            }
            Err(TryRecvError::Disconnected) => {
                self.loading = false;
                self.rx = None;
            }
            Err(TryRecvError::Empty) => {}
        }
    }
}

pub(super) fn show_data_dictionary(
    ui: &mut Ui,
    tab_id: u64,
    profiles: &[Profile],
    sessions: &HashMap<String, Session>,
    view: &mut DataDictionaryView,
) {
    view.poll();

    let online: Vec<(String, String, Vec<String>)> = profiles
        .iter()
        .filter_map(|p| {
            let s = sessions.get(&p.id)?;
            s.info.as_ref()?;
            let schemas = match &s.schemas {
                Load::Ready(list) => list.clone(),
                _ => Vec::new(),
            };
            Some((p.id.clone(), p.name.clone(), schemas))
        })
        .collect();
    if !online.iter().any(|(id, ..)| id == &view.profile_id)
        && let Some((id, _, sc)) = online.first()
    {
        view.profile_id = id.clone();
        if view.schema.is_empty() {
            view.schema = sc.first().cloned().unwrap_or_default();
        }
    }
    let schemas = online
        .iter()
        .find(|(id, ..)| id == &view.profile_id)
        .map(|(_, _, sc)| sc.clone())
        .unwrap_or_default();

    let bar = frame(palette().canvas, 12, 8).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(text(tr("Data dictionary export"), 14.5, palette().ink).strong());
            ui.separator();
            ComboBox::from_id_salt(("dict_conn", tab_id))
                .width(145.0)
                .selected_text(
                    online
                        .iter()
                        .find(|(id, ..)| id == &view.profile_id)
                        .map_or(tr("Select connection"), |(_, n, _)| n.as_str()),
                )
                .show_ui(ui, |ui| {
                    for (id, name, _) in &online {
                        if ui.selectable_label(&view.profile_id == id, name).clicked() {
                            view.profile_id = id.clone();
                            view.snapshot = None;
                        }
                    }
                });
            ComboBox::from_id_salt(("dict_schema", tab_id))
                .width(140.0)
                .selected_text(if view.schema.is_empty() {
                    tr("Select schema")
                } else {
                    view.schema.as_str()
                })
                .show_ui(ui, |ui| {
                    for sc in &schemas {
                        if ui.selectable_label(&view.schema == sc, sc).clicked() {
                            view.schema = sc.clone();
                            view.snapshot = None;
                        }
                    }
                });
            if ui
                .add_enabled_ui(
                    !view.loading
                        && !view.schema.is_empty()
                        && sessions.contains_key(&view.profile_id),
                    |ui| {
                        button(
                            ui,
                            Some(Icon::Refresh),
                            tr("Load schema"),
                            ButtonKind::Outline,
                        )
                    },
                )
                .inner
                .clicked()
                && let Some(sess) = sessions.get(&view.profile_id)
            {
                match sess.workers.load_schema_snapshot_async(view.schema.clone()) {
                    Ok(rx) => {
                        view.loading = true;
                        view.rx = Some(rx);
                        view.feedback = None;
                    }
                    Err(e) => view.feedback = Some((e, true)),
                }
            }
            if view.loading {
                ui.spinner();
            }

            ui.separator();
            ComboBox::from_id_salt(("dict_fmt", tab_id))
                .width(135.0)
                .selected_text(tr(view.format.label()))
                .show_ui(ui, |ui| {
                    for fmt in DictionaryFormat::ALL {
                        ui.selectable_value(&mut view.format, fmt, tr(fmt.label()));
                    }
                });

            let mut changed = false;
            changed |= ui
                .checkbox(&mut view.options.include_indexes, tr("Indexes"))
                .changed();
            changed |= ui
                .checkbox(&mut view.options.include_foreign_keys, tr("Foreign keys"))
                .changed();
            changed |= ui
                .checkbox(&mut view.options.include_ddl, tr("DDL"))
                .changed();
            changed |= ui
                .checkbox(
                    &mut view.options.include_other_objects,
                    tr("Views & routines"),
                )
                .changed();
            if changed {
                view.refresh_preview();
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let ready = view.snapshot.is_some();
                if ui
                    .add_enabled_ui(ready, |ui| {
                        button(
                            ui,
                            Some(Icon::Export),
                            tr("Export file…"),
                            ButtonKind::Primary,
                        )
                    })
                    .inner
                    .clicked()
                    && let Some(snap) = &view.snapshot
                {
                    let ext = view.format.extension();
                    let default_name = format!("{}_data_dictionary.{ext}", snap.schema);
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter(view.format.label(), &[ext])
                        .set_file_name(default_name)
                        .save_file()
                    {
                        match dev_tools::export_dictionary_to_file(
                            &path,
                            view.format,
                            snap,
                            &view.selected_tables,
                            &view.options,
                        ) {
                            Ok(()) => {
                                view.feedback = Some((
                                    msg!(
                                        "Exported dictionary to {}",
                                        "已导出数据字典到 {}",
                                        path.display()
                                    ),
                                    false,
                                ));
                            }
                            Err(err) => view.feedback = Some((err, true)),
                        }
                    }
                }
                if ui
                    .add_enabled_ui(ready, |ui| {
                        button(
                            ui,
                            Some(Icon::Copy),
                            tr("Copy Markdown"),
                            ButtonKind::Outline,
                        )
                    })
                    .inner
                    .clicked()
                {
                    ui.ctx().copy_text(view.preview_md.clone());
                    view.feedback = Some((tr("Copied Markdown to clipboard").into(), false));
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

    let Some(snap) = view.snapshot.clone() else {
        empty(
            ui,
            Icon::Database,
            tr("Export schema data dictionary"),
            tr(
                "Choose a connection and schema, click Load schema, then export to Markdown, HTML, or Word (.docx).",
            ),
        );
        return;
    };

    SidePanel::left(Id::new(("dict_tables_panel", tab_id)))
        .default_width(230.0)
        .min_width(170.0)
        .frame(frame(palette().canvas, 10, 8))
        .show_inside(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add(
                    TextEdit::singleline(&mut view.table_filter)
                        .hint_text(tr("Filter tables…"))
                        .desired_width(130.0),
                );
                if button(ui, None, tr("All"), ButtonKind::Ghost).clicked() {
                    view.selected_tables = snap
                        .tables
                        .iter()
                        .map(|t| t.structure.name.clone())
                        .collect();
                    view.refresh_preview();
                }
                if button(ui, None, tr("None"), ButtonKind::Ghost).clicked() {
                    view.selected_tables.clear();
                    view.refresh_preview();
                }
            });
            ui.add_space(4.0);
            let needle = view.table_filter.trim().to_ascii_lowercase();
            ScrollArea::vertical()
                .id_salt(("dict_table_list", tab_id))
                .show(ui, |ui| {
                    let mut dirty = false;
                    for t in &snap.tables {
                        let name = &t.structure.name;
                        if !needle.is_empty() && !name.to_ascii_lowercase().contains(&needle) {
                            continue;
                        }
                        let mut checked = view.selected_tables.contains(name);
                        if ui
                            .checkbox(&mut checked, text(name, 12.0, palette().ink).monospace())
                            .changed()
                        {
                            if checked {
                                view.selected_tables.insert(name.clone());
                            } else {
                                view.selected_tables.remove(name);
                            }
                            dirty = true;
                        }
                    }
                    if dirty {
                        view.refresh_preview();
                    }
                });
        });

    CentralPanel::default()
        .frame(frame(palette().surface, 12, 8))
        .show_inside(ui, |ui| {
            ScrollArea::vertical()
                .id_salt(("dict_preview", tab_id))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let mut ro = view.preview_md.as_str();
                    ui.add(
                        TextEdit::multiline(&mut ro)
                            .font(TextStyle::Monospace)
                            .desired_width(ui.available_width()),
                    );
                });
        });
}

// ============================================================================
// #13 Code Generator View
// ============================================================================

pub(super) struct CodegenView {
    pub profile_id: String,
    pub schema: String,
    pub table: String,
    pub options: CodegenOptions,
    pub loading: bool,
    pub rx: Option<Receiver<Result<LoadedTableBundle, db::Failure>>>,
    pub structure: Option<TableStructure>,
    pub output: String,
    pub feedback: Option<(String, bool)>,
}

impl CodegenView {
    pub fn new(profile_id: String, schema: String, table: String) -> Self {
        Self {
            profile_id,
            schema,
            table,
            options: CodegenOptions::default(),
            loading: false,
            rx: None,
            structure: None,
            output: String::new(),
            feedback: None,
        }
    }

    pub fn regenerate(&mut self) {
        if let Some(s) = &self.structure {
            self.output = dev_tools::generate_code(s, &self.options);
        }
    }

    pub fn poll(&mut self) {
        let Some(rx) = &self.rx else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok((structure, _, _))) => {
                self.structure = Some(structure);
                self.loading = false;
                self.rx = None;
                self.feedback = None;
                self.regenerate();
            }
            Ok(Err(err)) => {
                self.loading = false;
                self.rx = None;
                self.feedback = Some((err.display_text(), true));
            }
            Err(TryRecvError::Disconnected) => {
                self.loading = false;
                self.rx = None;
            }
            Err(TryRecvError::Empty) => {}
        }
    }
}

pub(super) fn show_codegen(
    ui: &mut Ui,
    tab_id: u64,
    profiles: &[Profile],
    sessions: &HashMap<String, Session>,
    view: &mut CodegenView,
    actions: &mut Vec<Action>,
) {
    view.poll();

    let online: Vec<(String, String, Vec<String>)> = profiles
        .iter()
        .filter_map(|p| {
            let s = sessions.get(&p.id)?;
            s.info.as_ref()?;
            let schemas = match &s.schemas {
                Load::Ready(list) => list.clone(),
                _ => Vec::new(),
            };
            Some((p.id.clone(), p.name.clone(), schemas))
        })
        .collect();
    if !online.iter().any(|(id, ..)| id == &view.profile_id)
        && let Some((id, _, _)) = online.first()
    {
        view.profile_id = id.clone();
    }
    let schemas = online
        .iter()
        .find(|(id, ..)| id == &view.profile_id)
        .map(|(_, _, sc)| sc.clone())
        .unwrap_or_default();
    let loaded_tables: Vec<String> = sessions
        .get(&view.profile_id)
        .and_then(|s| s.groups.get(&view.schema))
        .and_then(|g| g.get(&db::ObjectKind::Table))
        .and_then(|og| match &og.objects {
            Some(Load::Ready(objs)) => Some(objs.iter().map(|o| o.name.clone()).collect()),
            _ => None,
        })
        .unwrap_or_default();

    let bar = frame(palette().canvas, 12, 8).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(text(tr("Code generator"), 14.5, palette().ink).strong());
            ui.separator();
            ComboBox::from_id_salt(("cg_conn", tab_id))
                .width(135.0)
                .selected_text(
                    online
                        .iter()
                        .find(|(id, ..)| id == &view.profile_id)
                        .map_or(tr("Select…"), |(_, n, _)| n.as_str()),
                )
                .show_ui(ui, |ui| {
                    for (id, name, _) in &online {
                        if ui.selectable_label(&view.profile_id == id, name).clicked() {
                            view.profile_id = id.clone();
                        }
                    }
                });
            ComboBox::from_id_salt(("cg_schema", tab_id))
                .width(125.0)
                .selected_text(if view.schema.is_empty() {
                    tr("Schema")
                } else {
                    view.schema.as_str()
                })
                .show_ui(ui, |ui| {
                    for sc in &schemas {
                        ui.selectable_value(&mut view.schema, sc.clone(), sc);
                    }
                });
            ui.add(
                TextEdit::singleline(&mut view.table)
                    .hint_text(tr("Table name"))
                    .desired_width(140.0),
            );
            if !loaded_tables.is_empty() {
                ComboBox::from_id_salt(("cg_tbl_pick", tab_id))
                    .width(22.0)
                    .selected_text("")
                    .show_ui(ui, |ui| {
                        for t in &loaded_tables {
                            ui.selectable_value(&mut view.table, t.clone(), t);
                        }
                    });
            }
            if ui
                .add_enabled_ui(
                    !view.loading
                        && !view.schema.is_empty()
                        && !view.table.trim().is_empty()
                        && sessions.contains_key(&view.profile_id),
                    |ui| {
                        button(
                            ui,
                            Some(Icon::Refresh),
                            tr("Load table"),
                            ButtonKind::Primary,
                        )
                    },
                )
                .inner
                .clicked()
                && let Some(sess) = sessions.get(&view.profile_id)
            {
                match sess.workers.load_table_structure_with_fk_samples_async(
                    view.schema.clone(),
                    view.table.trim().to_owned(),
                ) {
                    Ok(rx) => {
                        view.loading = true;
                        view.rx = Some(rx);
                        view.feedback = None;
                    }
                    Err(e) => view.feedback = Some((e, true)),
                }
            }
            if view.loading {
                ui.spinner();
            }
        });
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            let mut changed = false;
            for tgt in CodegenTarget::ALL {
                if ui
                    .selectable_label(view.options.target == tgt, tr(tgt.label()))
                    .clicked()
                {
                    view.options.target = tgt;
                    changed = true;
                }
            }
            ui.separator();
            ui.label(text(tr("Package"), 12.0, palette().muted));
            changed |= ui
                .add(TextEdit::singleline(&mut view.options.package_name).desired_width(150.0))
                .changed();
            ui.label(text(tr("Strip prefix"), 12.0, palette().muted));
            changed |= ui
                .add(
                    TextEdit::singleline(&mut view.options.strip_table_prefix)
                        .hint_text("t_")
                        .desired_width(60.0),
                )
                .changed();
            changed |= ui
                .checkbox(&mut view.options.camel_case_fields, "camelCase")
                .changed();
            if view.options.target == CodegenTarget::JavaEntity {
                changed |= ui
                    .checkbox(&mut view.options.use_lombok, "Lombok")
                    .changed();
                changed |= ui
                    .checkbox(&mut view.options.use_mybatis_plus, "MyBatis-Plus")
                    .changed();
            }
            if changed {
                view.regenerate();
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let has_out = !view.output.is_empty();
                if ui
                    .add_enabled_ui(has_out, |ui| {
                        button(ui, Some(Icon::Save), tr("Save file…"), ButtonKind::Outline)
                    })
                    .inner
                    .clicked()
                {
                    let ext = view.options.target.extension();
                    let base = dev_tools::to_pascal_case(
                        view.table
                            .strip_prefix(view.options.strip_table_prefix.as_str())
                            .unwrap_or(&view.table),
                    );
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter(view.options.target.label(), &[ext])
                        .set_file_name(format!("{base}.{ext}"))
                        .save_file()
                    {
                        match std::fs::write(&path, &view.output) {
                            Ok(()) => {
                                view.feedback =
                                    Some((msg!("Saved {}", "已保存 {}", path.display()), false));
                            }
                            Err(e) => view.feedback = Some((e.to_string(), true)),
                        }
                    }
                }
                if view.options.target == CodegenTarget::SqlCrudTemplates
                    && has_out
                    && button(
                        ui,
                        Some(Icon::Open),
                        tr("Open in Query"),
                        ButtonKind::Primary,
                    )
                    .clicked()
                {
                    actions.push(Action::OpenMigrationSql {
                        profile_id: view.profile_id.clone(),
                        schema: view.schema.clone(),
                        sql: view.output.clone(),
                    });
                }
                if ui
                    .add_enabled_ui(has_out, |ui| {
                        button(ui, Some(Icon::Copy), tr("Copy"), ButtonKind::Outline)
                    })
                    .inner
                    .clicked()
                {
                    ui.ctx().copy_text(view.output.clone());
                    view.feedback = Some((tr("Copied generated code").into(), false));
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

    if view.output.is_empty() {
        empty(
            ui,
            Icon::Query,
            tr("Generate entities, MyBatis mappers, and SQL templates"),
            tr(
                "Pick a table and click Load table to generate Java, MyBatis XML, Rust, TypeScript, Go, or SQL CRUD templates.",
            ),
        );
        return;
    }

    CentralPanel::default()
        .frame(frame(palette().surface, 12, 8))
        .show_inside(ui, |ui| {
            ScrollArea::vertical()
                .id_salt(("cg_out", tab_id))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let mut ro = view.output.as_str();
                    ui.add(
                        TextEdit::multiline(&mut ro)
                            .font(TextStyle::Monospace)
                            .desired_width(ui.available_width()),
                    );
                });
        });
}

// ============================================================================
// #11 Mock / Test Data Generator View
// ============================================================================

pub(super) struct MockDataView {
    pub profile_id: String,
    pub schema: String,
    pub table: String,
    pub loading: bool,
    pub load_rx: Option<Receiver<Result<LoadedTableBundle, db::Failure>>>,
    pub plan: Option<MockPlan>,
    pub preview_sql: String,
    pub running: bool,
    pub progress_frac: f32,
    pub status_text: String,
    pub error: Option<String>,
    pub run_rx: Option<Receiver<MockProgress>>,
    pub cancel: Option<Arc<AtomicBool>>,
}

impl MockDataView {
    pub fn new(profile_id: String, schema: String, table: String) -> Self {
        Self {
            profile_id,
            schema,
            table,
            loading: false,
            load_rx: None,
            plan: None,
            preview_sql: String::new(),
            running: false,
            progress_frac: 0.0,
            status_text: String::new(),
            error: None,
            run_rx: None,
            cancel: None,
        }
    }

    pub fn refresh_preview(&mut self) {
        if let Some(plan) = &self.plan {
            self.preview_sql = dev_tools::generate_mock_insert_sql(plan, 15);
        }
    }

    pub fn poll(&mut self) {
        if let Some(rx) = &self.load_rx {
            match rx.try_recv() {
                Ok(Ok((structure, fks, samples))) => {
                    self.plan = Some(dev_tools::infer_mock_plan(&structure, &fks, &samples));
                    self.loading = false;
                    self.load_rx = None;
                    self.error = None;
                    self.refresh_preview();
                }
                Ok(Err(err)) => {
                    self.loading = false;
                    self.load_rx = None;
                    self.error = Some(err.display_text());
                }
                Err(TryRecvError::Disconnected) => {
                    self.loading = false;
                    self.load_rx = None;
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        let Some(rx) = &self.run_rx else {
            return;
        };
        let mut done = false;
        loop {
            match rx.try_recv() {
                Ok(MockProgress::Running { inserted, total }) => {
                    self.progress_frac = (inserted as f32 / total.max(1) as f32).clamp(0.0, 1.0);
                    self.status_text = msg!(
                        "Inserted {inserted} / {total} rows…",
                        "已写入 {inserted} / {total} 行测试数据…"
                    );
                }
                Ok(MockProgress::Done {
                    inserted,
                    cancelled,
                }) => {
                    done = true;
                    self.progress_frac = 1.0;
                    self.status_text = if cancelled {
                        msg!(
                            "Cancelled after inserting {inserted} rows",
                            "已取消，共写入 {inserted} 行"
                        )
                    } else {
                        msg!(
                            "Inserted {inserted} mock rows successfully",
                            "成功写入 {inserted} 行测试数据"
                        )
                    };
                    break;
                }
                Ok(MockProgress::Error(e)) => {
                    done = true;
                    self.error = Some(e);
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    done = true;
                    break;
                }
            }
        }
        if done {
            self.running = false;
            self.run_rx = None;
            self.cancel = None;
        }
    }
}

pub(super) fn show_mock_data(
    ui: &mut Ui,
    tab_id: u64,
    profiles: &[Profile],
    sessions: &HashMap<String, Session>,
    view: &mut MockDataView,
    actions: &mut Vec<Action>,
) {
    view.poll();

    let online: Vec<(String, String, Vec<String>, bool, Environment)> = profiles
        .iter()
        .filter_map(|p| {
            let s = sessions.get(&p.id)?;
            s.info.as_ref()?;
            let schemas = match &s.schemas {
                Load::Ready(list) => list.clone(),
                _ => Vec::new(),
            };
            Some((
                p.id.clone(),
                p.name.clone(),
                schemas,
                p.read_only,
                p.environment,
            ))
        })
        .collect();
    if !online.iter().any(|(id, ..)| id == &view.profile_id)
        && let Some((id, ..)) = online.first()
    {
        view.profile_id = id.clone();
    }
    let current_conn = online
        .iter()
        .find(|(id, ..)| id == &view.profile_id)
        .cloned();
    let schemas = current_conn
        .as_ref()
        .map(|(_, _, sc, ..)| sc.clone())
        .unwrap_or_default();
    let read_only = current_conn.as_ref().is_some_and(|(_, _, _, ro, _)| *ro);
    let is_prod = current_conn
        .as_ref()
        .is_some_and(|(_, _, _, _, env)| *env == Environment::Production);
    let loaded_tables: Vec<String> = sessions
        .get(&view.profile_id)
        .and_then(|s| s.groups.get(&view.schema))
        .and_then(|g| g.get(&db::ObjectKind::Table))
        .and_then(|og| match &og.objects {
            Some(Load::Ready(objs)) => Some(objs.iter().map(|o| o.name.clone()).collect()),
            _ => None,
        })
        .unwrap_or_default();

    let bar = frame(palette().canvas, 12, 8).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(text(tr("Mock data generator"), 14.5, palette().ink).strong());
            if is_prod {
                pill(ui, tr("PRODUCTION"), palette().error_bg, palette().error);
            }
            if read_only {
                pill(ui, tr("Read-only"), palette().warn_bg, palette().warn);
            }
            ui.separator();
            ComboBox::from_id_salt(("mk_conn", tab_id))
                .width(135.0)
                .selected_text(
                    current_conn
                        .as_ref()
                        .map_or(tr("Select…"), |(_, n, ..)| n.as_str()),
                )
                .show_ui(ui, |ui| {
                    for (id, name, ..) in &online {
                        if ui.selectable_label(&view.profile_id == id, name).clicked() {
                            view.profile_id = id.clone();
                        }
                    }
                });
            ComboBox::from_id_salt(("mk_schema", tab_id))
                .width(125.0)
                .selected_text(if view.schema.is_empty() {
                    tr("Schema")
                } else {
                    view.schema.as_str()
                })
                .show_ui(ui, |ui| {
                    for sc in &schemas {
                        ui.selectable_value(&mut view.schema, sc.clone(), sc);
                    }
                });
            ui.add(
                TextEdit::singleline(&mut view.table)
                    .hint_text(tr("Table name"))
                    .desired_width(140.0),
            );
            if !loaded_tables.is_empty() {
                ComboBox::from_id_salt(("mk_tbl_pick", tab_id))
                    .width(22.0)
                    .selected_text("")
                    .show_ui(ui, |ui| {
                        for t in &loaded_tables {
                            ui.selectable_value(&mut view.table, t.clone(), t);
                        }
                    });
            }
            if ui
                .add_enabled_ui(
                    !view.loading
                        && !view.running
                        && !view.schema.is_empty()
                        && !view.table.trim().is_empty()
                        && sessions.contains_key(&view.profile_id),
                    |ui| {
                        button(
                            ui,
                            Some(Icon::Refresh),
                            tr("Load table & FKs"),
                            ButtonKind::Outline,
                        )
                    },
                )
                .inner
                .clicked()
                && let Some(sess) = sessions.get(&view.profile_id)
            {
                match sess.workers.load_table_structure_with_fk_samples_async(
                    view.schema.clone(),
                    view.table.trim().to_owned(),
                ) {
                    Ok(rx) => {
                        view.loading = true;
                        view.load_rx = Some(rx);
                        view.error = None;
                    }
                    Err(e) => view.error = Some(e),
                }
            }
            if view.loading {
                ui.spinner();
            }
        });

        let mut need_refresh = false;
        if let Some(plan) = &mut view.plan {
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(text(tr("Rows"), 12.0, palette().muted));
                need_refresh |= ui
                    .add(
                        DragValue::new(&mut plan.row_count)
                            .range(1..=100_000)
                            .speed(10),
                    )
                    .changed();
                ui.label(text(tr("Batch"), 12.0, palette().muted));
                ui.add(
                    DragValue::new(&mut plan.batch_size)
                        .range(1..=2000)
                        .speed(10),
                );
                ui.label(text(tr("Seed"), 12.0, palette().muted));
                need_refresh |= ui.add(DragValue::new(&mut plan.seed).speed(1)).changed();

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if view.running {
                        if button(ui, Some(Icon::Stop), tr("Cancel"), ButtonKind::Danger).clicked()
                            && let Some(c) = &view.cancel
                        {
                            c.store(true, Ordering::Relaxed);
                        }
                    } else {
                        let can_insert = !read_only && sessions.contains_key(&view.profile_id);
                        if ui
                            .add_enabled_ui(can_insert, |ui| {
                                button(
                                    ui,
                                    Some(Icon::Play),
                                    tr("Insert into MySQL"),
                                    if is_prod {
                                        ButtonKind::Danger
                                    } else {
                                        ButtonKind::Primary
                                    },
                                )
                            })
                            .inner
                            .clicked()
                            && let Some(sess) = sessions.get(&view.profile_id)
                        {
                            let cancel = Arc::new(AtomicBool::new(false));
                            match sess
                                .workers
                                .start_mock_insert(plan.clone(), Arc::clone(&cancel))
                            {
                                Ok(rx) => {
                                    view.running = true;
                                    view.progress_frac = 0.0;
                                    view.status_text = tr("Inserting mock data…").into();
                                    view.error = None;
                                    view.run_rx = Some(rx);
                                    view.cancel = Some(cancel);
                                }
                                Err(e) => view.error = Some(e),
                            }
                        }
                        if button(
                            ui,
                            Some(Icon::Open),
                            tr("Open SQL in Query"),
                            ButtonKind::Outline,
                        )
                        .clicked()
                        {
                            let sql = dev_tools::generate_mock_insert_sql(plan, 2_000);
                            actions.push(Action::OpenMigrationSql {
                                profile_id: view.profile_id.clone(),
                                schema: plan.schema.clone(),
                                sql,
                            });
                        }
                        if button(ui, Some(Icon::Save), tr("Export .sql…"), ButtonKind::Ghost)
                            .clicked()
                            && let Some(path) = rfd::FileDialog::new()
                                .add_filter("SQL", &["sql"])
                                .set_file_name(format!("mock_{}.sql", plan.table))
                                .save_file()
                        {
                            let sql = dev_tools::generate_mock_insert_sql(plan, plan.row_count);
                            match std::fs::write(&path, sql) {
                                Ok(()) => {
                                    view.status_text = msg!(
                                        "Saved mock SQL to {}",
                                        "已导出测试数据 SQL 到 {}",
                                        path.display()
                                    );
                                }
                                Err(e) => view.error = Some(e.to_string()),
                            }
                        }
                    }
                });
            });
        }
        if need_refresh {
            view.refresh_preview();
        }
        if view.running {
            ui.add_space(4.0);
            ui.add(ProgressBar::new(view.progress_frac).text(&view.status_text));
        } else if !view.status_text.is_empty() {
            ui.add_space(4.0);
            ui.label(text(&view.status_text, 12.0, palette().accent));
        }
        if let Some(err) = &view.error {
            ui.add_space(4.0);
            ui.label(text(err, 12.0, palette().error));
        }
    });
    ui.painter().hline(
        bar.response.rect.x_range(),
        bar.response.rect.bottom() - 0.5,
        Stroke::new(1.0_f32, palette().border),
    );

    if view.plan.is_none() {
        empty(
            ui,
            Icon::Sparkles,
            tr("Generate realistic mock test data"),
            tr(
                "Pick a table and click Load table & FKs to auto-infer column generators (names, phones, dates, enums, and live foreign key values).",
            ),
        );
        return;
    }

    // Bottom SQL preview drawer
    TopBottomPanel::bottom(Id::new(("mk_preview", tab_id)))
        .exact_height(165.0)
        .frame(frame(palette().canvas, 12, 6))
        .show_inside(ui, |ui| {
            ui.label(text(
                tr("Sample SQL preview (first 15 rows)"),
                11.5,
                palette().muted,
            ));
            ScrollArea::vertical()
                .id_salt(("mk_preview_scroll", tab_id))
                .show(ui, |ui| {
                    let mut ro = view.preview_sql.as_str();
                    ui.add(
                        TextEdit::multiline(&mut ro)
                            .font(TextStyle::Monospace)
                            .desired_width(ui.available_width()),
                    );
                });
        });

    // Main column rules table
    let mut rules_changed = false;
    if let Some(plan) = &mut view.plan {
        ScrollArea::vertical()
            .id_salt(("mk_cols", tab_id))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                frame(palette().surface, 12, 8).show(ui, |ui| {
                    Grid::new(("mk_rules_grid", tab_id))
                        .striped(true)
                        .spacing(vec2(12.0, 6.0))
                        .show(ui, |ui| {
                            ui.label(text(tr("Column"), 11.5, palette().muted).strong());
                            ui.label(text(tr("Type"), 11.5, palette().muted).strong());
                            ui.label(text(tr("Generator"), 11.5, palette().muted).strong());
                            ui.label(text(tr("Parameters"), 11.5, palette().muted).strong());
                            ui.label(text(tr("NULL %"), 11.5, palette().muted).strong());
                            ui.end_row();

                            for (ci, col) in plan.columns.iter_mut().enumerate() {
                                ui.label(text(&col.column_name, 12.0, palette().ink).monospace());
                                ui.label(text(&col.column_type, 11.5, palette().muted).monospace());

                                ComboBox::from_id_salt(("mk_rule", tab_id, ci))
                                    .width(165.0)
                                    .selected_text(tr(col.rule.kind_label()))
                                    .show_ui(ui, |ui| {
                                        let presets: Vec<(&str, MockColumnRule)> = vec![
                                            (
                                                "Auto-increment (skip)",
                                                MockColumnRule::SkipAutoIncrement,
                                            ),
                                            (
                                                "Sequence integer",
                                                MockColumnRule::SequenceInt { start: 1, step: 1 },
                                            ),
                                            (
                                                "Random integer range",
                                                MockColumnRule::IntRange { min: 1, max: 1000 },
                                            ),
                                            (
                                                "Random decimal range",
                                                MockColumnRule::DecimalRange {
                                                    min: 1,
                                                    max: 9999,
                                                    scale: 2,
                                                },
                                            ),
                                            ("Chinese full name", MockColumnRule::ChineseName),
                                            ("English full name", MockColumnRule::EnglishName),
                                            ("Mobile phone (CN)", MockColumnRule::PhoneCn),
                                            ("Email address", MockColumnRule::Email),
                                            ("UUID v4", MockColumnRule::UuidV4),
                                            (
                                                "Date range",
                                                MockColumnRule::DateRange {
                                                    start_year: 2024,
                                                    end_year: 2026,
                                                },
                                            ),
                                            (
                                                "DateTime range",
                                                MockColumnRule::DateTimeRange {
                                                    start_year: 2024,
                                                    end_year: 2026,
                                                },
                                            ),
                                            ("Boolean (0 / 1)", MockColumnRule::Bool),
                                            (
                                                "Choice list (CSV)",
                                                MockColumnRule::ChoiceList {
                                                    choices: "A, B, C".into(),
                                                },
                                            ),
                                            (
                                                "Random text",
                                                MockColumnRule::ShortText {
                                                    prefix: col.column_name.clone(),
                                                },
                                            ),
                                            ("JSON object", MockColumnRule::JsonObject),
                                            (
                                                "Constant value",
                                                MockColumnRule::Constant {
                                                    value: "demo".into(),
                                                },
                                            ),
                                        ];
                                        for (lbl, preset) in presets {
                                            if ui
                                                .selectable_label(
                                                    col.rule.kind_label() == lbl,
                                                    tr(lbl),
                                                )
                                                .clicked()
                                            {
                                                col.rule = preset;
                                                rules_changed = true;
                                            }
                                        }
                                    });

                                ui.horizontal(|ui| match &mut col.rule {
                                    MockColumnRule::SequenceInt { start, step } => {
                                        ui.label(text("start", 11.0, palette().muted));
                                        rules_changed |= ui.add(DragValue::new(start)).changed();
                                        ui.label(text("step", 11.0, palette().muted));
                                        rules_changed |= ui.add(DragValue::new(step)).changed();
                                    }
                                    MockColumnRule::IntRange { min, max } => {
                                        rules_changed |= ui.add(DragValue::new(min)).changed();
                                        ui.label("~");
                                        rules_changed |= ui.add(DragValue::new(max)).changed();
                                    }
                                    MockColumnRule::DecimalRange { min, max, scale } => {
                                        rules_changed |= ui.add(DragValue::new(min)).changed();
                                        ui.label("~");
                                        rules_changed |= ui.add(DragValue::new(max)).changed();
                                        ui.label(text("dp", 11.0, palette().muted));
                                        rules_changed |=
                                            ui.add(DragValue::new(scale).range(0..=6)).changed();
                                    }
                                    MockColumnRule::DateRange {
                                        start_year,
                                        end_year,
                                    }
                                    | MockColumnRule::DateTimeRange {
                                        start_year,
                                        end_year,
                                    } => {
                                        rules_changed |= ui
                                            .add(DragValue::new(start_year).range(1970..=2100))
                                            .changed();
                                        ui.label("~");
                                        rules_changed |= ui
                                            .add(DragValue::new(end_year).range(1970..=2100))
                                            .changed();
                                    }
                                    MockColumnRule::ChoiceList { choices } => {
                                        rules_changed |= ui
                                            .add(TextEdit::singleline(choices).desired_width(180.0))
                                            .changed();
                                    }
                                    MockColumnRule::ShortText { prefix } => {
                                        rules_changed |= ui
                                            .add(TextEdit::singleline(prefix).desired_width(140.0))
                                            .changed();
                                    }
                                    MockColumnRule::Constant { value } => {
                                        rules_changed |= ui
                                            .add(TextEdit::singleline(value).desired_width(140.0))
                                            .changed();
                                    }
                                    MockColumnRule::ForeignKeySample { parent_label } => {
                                        ui.label(text(
                                            msg!(
                                                "FK -> {parent_label} ({} values)",
                                                "外键 -> {parent_label}（{} 个父表值）",
                                                col.fk_values.len()
                                            ),
                                            11.5,
                                            palette().accent,
                                        ));
                                    }
                                    _ => {
                                        ui.label(text("-", 11.5, palette().muted));
                                    }
                                });

                                if col.nullable {
                                    rules_changed |= ui
                                        .add(
                                            DragValue::new(&mut col.null_percent)
                                                .range(0..=100)
                                                .suffix("%"),
                                        )
                                        .changed();
                                } else {
                                    ui.label(text("NOT NULL", 11.0, palette().muted));
                                }
                                ui.end_row();
                            }
                        });
                });
            });
    }
    if rules_changed {
        view.refresh_preview();
    }
}
