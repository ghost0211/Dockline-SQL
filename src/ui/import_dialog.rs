use super::locale::{msg, tr};
use super::{App, Load, style::*, suggestions};
use crate::{
    db,
    import::{
        self, CsvDelimiter, CsvEncoding, ExistingColumnMapping, ImportJob, ImportMode,
        ImportProgress, LoadedFile, NewColumnSpec, TargetMode,
    },
};
use eframe::egui::*;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
    thread,
};

const COMMON_TYPES: &[&str] = &[
    "INT",
    "BIGINT",
    "DECIMAL(18, 4)",
    "DOUBLE",
    "VARCHAR(64)",
    "VARCHAR(128)",
    "VARCHAR(255)",
    "VARCHAR(1024)",
    "TEXT",
    "DATE",
    "DATETIME",
    "TINYINT(1)",
    "JSON",
];

pub(super) struct ImportDialog {
    pub profile_id: String,
    pub schema: String,
    pub target_mode: TargetMode,
    pub existing_table: String,
    pub new_table_name: String,
    pub add_auto_id: bool,
    pub import_mode: ImportMode,
    pub delimiter: CsvDelimiter,
    pub encoding: CsvEncoding,
    pub first_row_header: bool,
    pub empty_as_null: bool,
    pub literal_null_as_null: bool,
    pub continue_on_error: bool,
    pub use_transaction: bool,
    pub loaded: Option<Arc<LoadedFile>>,
    pub cached_headers: Vec<String>,
    pub loading_file: Option<(PathBuf, Receiver<Result<LoadedFile, String>>)>,
    pub selected_sheet: usize,
    pub new_columns: Vec<NewColumnSpec>,
    pub existing_mappings: Vec<ExistingColumnMapping>,
    pub mapped_for_table: Option<(String, String)>,
    pub error: Option<String>,
    pub running: Option<(Receiver<ImportProgress>, Arc<AtomicBool>)>,
    pub last_progress: Option<ImportProgress>,
}

impl ImportDialog {
    pub(super) fn new(profile_id: String, schema: String, table: Option<String>) -> Self {
        let (target_mode, existing_table) = match table {
            Some(t) if !t.is_empty() => (TargetMode::ExistingTable, t),
            _ => (TargetMode::NewTable, String::new()),
        };
        Self {
            profile_id,
            schema,
            target_mode,
            existing_table,
            new_table_name: String::new(),
            add_auto_id: false,
            import_mode: ImportMode::Insert,
            delimiter: CsvDelimiter::Auto,
            encoding: CsvEncoding::Auto,
            first_row_header: true,
            empty_as_null: true,
            literal_null_as_null: true,
            continue_on_error: false,
            use_transaction: true,
            loaded: None,
            cached_headers: Vec::new(),
            loading_file: None,
            selected_sheet: 0,
            new_columns: Vec::new(),
            existing_mappings: Vec::new(),
            mapped_for_table: None,
            error: None,
            running: None,
            last_progress: None,
        }
    }

    pub(super) fn load_file_path(
        &mut self,
        path: &std::path::Path,
        _target_cols: Option<&[db::ColumnInfo]>,
    ) {
        self.start_load_file(path.to_path_buf(), None);
    }

    fn start_load_file(&mut self, path: PathBuf, wake: Option<Context>) {
        self.error = None;
        self.last_progress = None;
        self.new_table_name.clear();
        self.loaded = None;
        self.cached_headers.clear();
        self.new_columns.clear();
        self.existing_mappings.clear();
        self.mapped_for_table = None;
        let delim = self.delimiter;
        let encoding = self.encoding;
        let (tx, rx) = mpsc::channel();
        let p = path.clone();
        thread::spawn(move || {
            let res = import::load_file_with_encoding(&p, delim, encoding);
            let _ = tx.send(res);
            if let Some(ctx) = wake {
                ctx.request_repaint();
            }
        });
        self.loading_file = Some((path, rx));
    }

    fn poll_loading(&mut self, target_cols: Option<&[db::ColumnInfo]>) {
        let Some((_, rx)) = &self.loading_file else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(file)) => {
                self.loading_file = None;
                self.loaded = Some(Arc::new(file));
                self.selected_sheet = 0;
                self.reload_sheet_specs(target_cols);
            }
            Ok(Err(err)) => {
                self.loading_file = None;
                self.loaded = None;
                self.error = Some(err);
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                self.loading_file = None;
                self.error = Some(tr("Failed to load file in background.").into());
            }
        }
    }

    fn reload_sheet_specs(&mut self, target_cols: Option<&[db::ColumnInfo]>) {
        let Some(loaded) = self.loaded.as_ref().map(Arc::clone) else {
            self.cached_headers.clear();
            self.new_columns.clear();
            self.existing_mappings.clear();
            return;
        };
        let sheet_idx = self
            .selected_sheet
            .min(loaded.sheets.len().saturating_sub(1));
        self.selected_sheet = sheet_idx;
        let Some(sheet) = loaded.sheets.get(sheet_idx) else {
            return;
        };
        let (headers, data_rows) = import::extract_headers_and_rows(sheet, self.first_row_header);
        self.new_columns = import::infer_new_columns(&headers, data_rows);
        if self.new_table_name.trim().is_empty() {
            let suggested = if loaded.is_excel && loaded.sheets.len() > 1 {
                import::sanitize_identifier(&sheet.name, "imported_table")
            } else {
                let stem = loaded
                    .path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("imported_table");
                import::sanitize_identifier(stem, "imported_table")
            };
            self.new_table_name = suggested;
        }
        if let Some(cols) = target_cols {
            self.existing_mappings = import::auto_map_existing_columns(&headers, cols);
            self.mapped_for_table = Some((self.schema.clone(), self.existing_table.clone()));
        } else {
            self.existing_mappings = headers
                .iter()
                .enumerate()
                .map(|(source_idx, source_name)| ExistingColumnMapping {
                    source_idx,
                    source_name: source_name.clone(),
                    target_column: None,
                })
                .collect();
            self.mapped_for_table = None;
        }
        self.cached_headers = headers;
    }

    fn poll_progress(&mut self) -> Option<bool> {
        let (rx, _) = self.running.as_ref()?;
        let mut finished_new_table = None;
        loop {
            match rx.try_recv() {
                Ok(prog) => {
                    let is_terminal =
                        matches!(prog, ImportProgress::Done { .. } | ImportProgress::Fatal(_));
                    self.last_progress = Some(prog);
                    if is_terminal {
                        self.running = None;
                        finished_new_table = Some(self.target_mode == TargetMode::NewTable);
                        break;
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.running = None;
                    if self.last_progress.is_none() {
                        self.last_progress = Some(ImportProgress::Fatal(
                            tr("Import task stopped unexpectedly.").into(),
                        ));
                    }
                    break;
                }
            }
        }
        finished_new_table
    }
}

pub(super) fn show(ctx: &Context, app: &mut App, state: &mut ImportDialog) -> bool {
    if let Some(created_new) = state.poll_progress()
        && created_new
        && let Some(session) = app.sessions.get_mut(&state.profile_id)
    {
        // Refresh sidebar tables list after creating a new table via import.
        let group = session
            .groups
            .entry(state.schema.clone())
            .or_default()
            .entry(db::ObjectKind::Table)
            .or_default();
        super::request_objects(
            &session.workers,
            &state.schema,
            db::ObjectKind::Table,
            group,
        );
    }

    let read_only = app
        .get_profile(&state.profile_id)
        .is_some_and(|p| p.read_only);

    // Fetch available schemas, tables in selected schema, and columns in selected existing table.
    let schemas: Vec<String> = app
        .sessions
        .get(&state.profile_id)
        .and_then(|s| match &s.schemas {
            Load::Ready(list) => Some(list.clone()),
            _ => None,
        })
        .unwrap_or_default();
    if state.schema.is_empty() && !schemas.is_empty() {
        state.schema = schemas[0].clone();
    }

    let tables: Vec<String> = {
        let mut list = Vec::new();
        if let Some(session) = app.sessions.get_mut(&state.profile_id)
            && !state.schema.is_empty()
        {
            let group = session
                .groups
                .entry(state.schema.clone())
                .or_default()
                .entry(db::ObjectKind::Table)
                .or_default();
            match &group.objects {
                Some(Load::Ready(objs)) => {
                    list = objs.iter().map(|o| o.name.clone()).collect();
                }
                None => {
                    super::request_objects(
                        &session.workers,
                        &state.schema,
                        db::ObjectKind::Table,
                        group,
                    );
                }
                _ => {}
            }
        }
        list
    };
    if state.target_mode == TargetMode::ExistingTable
        && state.existing_table.is_empty()
        && !tables.is_empty()
    {
        state.existing_table = tables[0].clone();
    }

    let target_cols: Option<Vec<db::ColumnInfo>> = if state.target_mode == TargetMode::ExistingTable
        && !state.schema.is_empty()
        && !state.existing_table.is_empty()
    {
        let key = (state.schema.clone(), state.existing_table.clone());
        if let Some(session) = app.sessions.get_mut(&state.profile_id) {
            match session.columns.get(&key) {
                Some(Load::Ready(cols)) => Some(cols.clone()),
                Some(Load::Loading) => None,
                _ => {
                    suggestions::load(
                        session,
                        suggestions::Need::Columns(
                            state.schema.clone(),
                            state.existing_table.clone(),
                        ),
                    );
                    None
                }
            }
        } else {
            None
        }
    } else {
        None
    };

    // Poll background file loading once target_cols is known.
    state.poll_loading(target_cols.as_deref());
    if state.loading_file.is_some() {
        ctx.request_repaint_after(std::time::Duration::from_millis(60));
    }

    // Re-run auto column mapping once target table columns finish loading.
    if state.target_mode == TargetMode::ExistingTable
        && let Some(cols) = target_cols.as_deref()
        && state.loaded.is_some()
        && state.mapped_for_table.as_ref()
            != Some(&(state.schema.clone(), state.existing_table.clone()))
    {
        state.existing_mappings = import::auto_map_existing_columns(&state.cached_headers, cols);
        state.mapped_for_table = Some((state.schema.clone(), state.existing_table.clone()));
    }

    let is_running = state.running.is_some();
    let is_loading_file = state.loading_file.is_some();
    let modal_w = (ctx.content_rect().width() - 64.0).clamp(620.0, 840.0);
    let body_h = (ctx.content_rect().height() - 175.0).clamp(320.0, 520.0);
    let mut start_import = false;
    let mut cancel_import = false;
    let mut close_dialog = false;

    let response = modal("data import wizard").show(ctx, |ui| {
        ui.set_width(modal_w);
        ui.horizontal(|ui| {
            icon(ui, Icon::Import, 19.0, palette().accent);
            ui.label(text(tr("Import data"), 19.0, palette().ink).strong());
            if let Some(p) = app.get_profile(&state.profile_id) {
                pill(ui, &p.name, palette().soft, palette().accent);
            }
        });
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(6.0);

        ScrollArea::vertical()
            .id_salt("import_wizard_body")
            .max_height(body_h)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 10.0;

                // 1. Source File Card.
                import_card(ui, tr("1. Source file (Excel / CSV)"), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let pick_enabled = !is_running && !is_loading_file;
                        if ui
                            .add_enabled_ui(pick_enabled, |ui| {
                                button(ui, Some(Icon::Open), tr("Choose file…"), ButtonKind::Outline)
                            })
                            .inner
                            .clicked()
                            && let Some(path) = rfd::FileDialog::new()
                                .add_filter(
                                    tr("Excel & CSV files"),
                                    &["xlsx", "xls", "csv", "tsv", "txt"],
                                )
                                .pick_file()
                        {
                            state.start_load_file(path, Some(ctx.clone()));
                        }

                        if let Some((loading_path, _)) = &state.loading_file {
                            ui.add(Spinner::new().size(13.0).color(palette().accent));
                            let fname = loading_path
                                .file_name()
                                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                            ui.label(text(
                                msg!("Reading {fname}…", "正在读取 {fname}…"),
                                12.0,
                                palette().muted,
                            ));
                        } else if let Some(loaded) = &state.loaded {
                            let fname = loaded
                                .path
                                .file_name()
                                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                            ui.label(text(fname, 12.5, palette().ink).strong());
                            if let Some(sheet) = loaded.sheets.get(state.selected_sheet) {
                                let row_count = if state.first_row_header {
                                    sheet.rows.len().saturating_sub(1)
                                } else {
                                    sheet.rows.len()
                                };
                                pill(
                                    ui,
                                    &msg!("{row_count} rows", "{row_count} 行数据"),
                                    palette().soft,
                                    palette().accent,
                                );
                            }
                            if let Some(enc) = loaded.detected_encoding {
                                pill(ui, enc, palette().surface, palette().muted);
                            }
                        } else {
                            ui.label(text(
                                tr("Supports .xlsx, .xls, .csv, and .tsv files."),
                                12.0,
                                palette().muted,
                            ));
                        }
                    });

                    if let Some(loaded) = state.loaded.as_ref().map(Arc::clone) {
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            if loaded.is_excel && loaded.sheets.len() > 1 {
                                ui.label(text(tr("Worksheet"), 12.0, palette().muted));
                                let current_name = loaded
                                    .sheets
                                    .get(state.selected_sheet)
                                    .map_or("", |s| s.name.as_str());
                                let prev_sheet = state.selected_sheet;
                                ComboBox::from_id_salt("import_sheet_select")
                                    .width(160.0)
                                    .selected_text(current_name)
                                    .show_ui(ui, |ui| {
                                        for (idx, s) in loaded.sheets.iter().enumerate() {
                                            ui.selectable_value(
                                                &mut state.selected_sheet,
                                                idx,
                                                &s.name,
                                            );
                                        }
                                    });
                                if state.selected_sheet != prev_sheet {
                                    state.new_table_name.clear();
                                    state.reload_sheet_specs(target_cols.as_deref());
                                }
                            }
                            if !loaded.is_excel {
                                ui.label(text(tr("Delimiter"), 12.0, palette().muted));
                                let prev_delim = state.delimiter;
                                ComboBox::from_id_salt("import_csv_delim")
                                    .width(120.0)
                                    .selected_text(tr(state.delimiter.label()))
                                    .show_ui(ui, |ui| {
                                        for d in CsvDelimiter::ALL {
                                            ui.selectable_value(
                                                &mut state.delimiter,
                                                d,
                                                tr(d.label()),
                                            );
                                        }
                                    });
                                ui.label(text(tr("Encoding"), 12.0, palette().muted));
                                let prev_enc = state.encoding;
                                ComboBox::from_id_salt("import_csv_encoding")
                                    .width(145.0)
                                    .selected_text(tr(state.encoding.label()))
                                    .show_ui(ui, |ui| {
                                        for e in CsvEncoding::ALL {
                                            ui.selectable_value(
                                                &mut state.encoding,
                                                e,
                                                tr(e.label()),
                                            );
                                        }
                                    });
                                if state.delimiter != prev_delim || state.encoding != prev_enc {
                                    state.start_load_file(loaded.path.clone(), Some(ctx.clone()));
                                }
                            }
                            if ui
                                .checkbox(&mut state.first_row_header, tr("First row is header"))
                                .changed()
                            {
                                state.reload_sheet_specs(target_cols.as_deref());
                            }
                            ui.checkbox(&mut state.empty_as_null, tr("Empty cells as NULL"));
                            ui.checkbox(&mut state.literal_null_as_null, tr("\"NULL\" as NULL"));
                        });
                    }
                });

                // 2. Target Table Card.
                import_card(ui, tr("2. Target table"), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(text(tr("Database"), 12.0, palette().muted));
                        let prev_schema = state.schema.clone();
                        ComboBox::from_id_salt("import_schema_select")
                            .width(160.0)
                            .selected_text(&state.schema)
                            .show_ui(ui, |ui| {
                                for s in &schemas {
                                    ui.selectable_value(&mut state.schema, s.clone(), s);
                                }
                            });
                        if state.schema != prev_schema {
                            state.existing_table.clear();
                            state.mapped_for_table = None;
                        }
                        ui.separator();
                        ui.selectable_value(
                            &mut state.target_mode,
                            TargetMode::ExistingTable,
                            tr("Import into existing table"),
                        );
                        ui.selectable_value(
                            &mut state.target_mode,
                            TargetMode::NewTable,
                            tr("Create new table"),
                        );
                    });

                    ui.add_space(4.0);
                    match state.target_mode {
                        TargetMode::ExistingTable => {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(text(tr("Target table"), 12.0, palette().muted));
                                let prev_tbl = state.existing_table.clone();
                                ComboBox::from_id_salt("import_existing_table")
                                    .width(200.0)
                                    .selected_text(&state.existing_table)
                                    .show_ui(ui, |ui| {
                                        for t in &tables {
                                            ui.selectable_value(
                                                &mut state.existing_table,
                                                t.clone(),
                                                t,
                                            );
                                        }
                                    });
                                if state.existing_table != prev_tbl {
                                    state.mapped_for_table = None;
                                }

                                ui.label(text(tr("Mode"), 12.0, palette().muted));
                                ComboBox::from_id_salt("import_mode_select")
                                    .width(220.0)
                                    .selected_text(tr(state.import_mode.label()))
                                    .show_ui(ui, |ui| {
                                        for mode in ImportMode::ALL {
                                            ui.selectable_value(
                                                &mut state.import_mode,
                                                mode,
                                                tr(mode.label()),
                                            );
                                        }
                                    });
                            });
                            if state.import_mode == ImportMode::TruncateThenInsert {
                                ui.label(text(
                                    tr("Warning: existing rows in the target table will be cleared before importing (wrapped in a transaction when enabled)."),
                                    11.5,
                                    palette().error,
                                ));
                            }
                            ui.horizontal_wrapped(|ui| {
                                ui.checkbox(
                                    &mut state.use_transaction,
                                    tr("Wrap in transaction (roll back on failure or cancel)"),
                                );
                                ui.checkbox(
                                    &mut state.continue_on_error,
                                    tr("Continue on row errors (skip failed rows and report summary)"),
                                );
                            });
                        }
                        TargetMode::NewTable => {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(text(tr("New table name"), 12.0, palette().muted));
                                ui.add(
                                    TextEdit::singleline(&mut state.new_table_name)
                                        .hint_text("imported_table")
                                        .desired_width(220.0),
                                );
                                ui.checkbox(
                                    &mut state.add_auto_id,
                                    tr("Add AUTO_INCREMENT primary key (id)"),
                                );
                                ui.checkbox(
                                    &mut state.use_transaction,
                                    tr("Wrap in transaction"),
                                );
                                ui.checkbox(
                                    &mut state.continue_on_error,
                                    tr("Continue on row errors"),
                                );
                            });
                        }
                    }
                });

                // 3. Column Mapping / New Table Schema Card.
                if let Some(loaded) = &state.loaded
                    && let Some(sheet) = loaded.sheets.get(state.selected_sheet)
                {
                    let sample_rows: &[Vec<String>] = if state.first_row_header {
                        sheet.rows.get(1..).unwrap_or(&[])
                    } else {
                        sheet.rows.as_slice()
                    };
                    let first_row = sample_rows.first();

                    match state.target_mode {
                        TargetMode::ExistingTable => {
                            import_card(ui, tr("3. Column mapping"), |ui| {
                                if let Some(cols) = &target_cols {
                                    Grid::new("import_existing_map_grid")
                                        .num_columns(3)
                                        .spacing([12.0, 4.0])
                                        .striped(true)
                                        .show(ui, |ui| {
                                            ui.label(text(tr("Source column"), 11.5, palette().muted).strong());
                                            ui.label(text(tr("Sample value"), 11.5, palette().muted).strong());
                                            ui.label(text(tr("Target column"), 11.5, palette().muted).strong());
                                            ui.end_row();

                                            for map in &mut state.existing_mappings {
                                                ui.label(
                                                    RichText::new(&map.source_name)
                                                        .monospace()
                                                        .size(12.0),
                                                );
                                                let sample: String = first_row
                                                    .and_then(|r| r.get(map.source_idx))
                                                    .map_or("", String::as_str)
                                                    .chars()
                                                    .take(36)
                                                    .collect();
                                                ui.label(text(sample, 11.5, palette().muted));
                                                let sel_label = map
                                                    .target_column
                                                    .as_deref()
                                                    .unwrap_or(tr("(Ignore)"));
                                                ComboBox::from_id_salt((
                                                    "map_col",
                                                    map.source_idx,
                                                ))
                                                .width(190.0)
                                                .selected_text(sel_label)
                                                .show_ui(ui, |ui| {
                                                    ui.selectable_value(
                                                        &mut map.target_column,
                                                        None,
                                                        tr("(Ignore)"),
                                                    );
                                                    for c in cols {
                                                        let lbl = if c.column_type.is_empty() {
                                                            c.name.clone()
                                                        } else {
                                                            format!("{} ({})", c.name, c.column_type)
                                                        };
                                                        ui.selectable_value(
                                                            &mut map.target_column,
                                                            Some(c.name.clone()),
                                                            lbl,
                                                        );
                                                    }
                                                });
                                                ui.end_row();
                                            }
                                        });
                                } else if state.existing_table.is_empty() {
                                    ui.label(text(
                                        tr("Select a target table to map columns."),
                                        12.0,
                                        palette().muted,
                                    ));
                                } else {
                                    ui.horizontal(|ui| {
                                        ui.add(Spinner::new().size(13.0).color(palette().accent));
                                        ui.label(text(
                                            tr("Loading target table columns…"),
                                            12.0,
                                            palette().muted,
                                        ));
                                    });
                                }
                            });
                        }
                        TargetMode::NewTable => {
                            import_card(ui, tr("3. New table columns (auto-inferred)"), |ui| {
                                Grid::new("import_new_cols_grid")
                                    .num_columns(5)
                                    .spacing([10.0, 4.0])
                                    .striped(true)
                                    .show(ui, |ui| {
                                        ui.label(text(tr("Use"), 11.5, palette().muted).strong());
                                        ui.label(text(tr("Column name"), 11.5, palette().muted).strong());
                                        ui.label(text(tr("MySQL type"), 11.5, palette().muted).strong());
                                        ui.label(text(tr("Nullable"), 11.5, palette().muted).strong());
                                        ui.label(text(tr("Sample value"), 11.5, palette().muted).strong());
                                        ui.end_row();

                                        for col in &mut state.new_columns {
                                            ui.checkbox(&mut col.include, "");
                                            ui.add(
                                                TextEdit::singleline(&mut col.name)
                                                    .font(TextStyle::Monospace)
                                                    .desired_width(150.0),
                                            );
                                            ui.horizontal(|ui| {
                                                ui.add(
                                                    TextEdit::singleline(&mut col.sql_type)
                                                        .font(TextStyle::Monospace)
                                                        .desired_width(120.0),
                                                );
                                                ComboBox::from_id_salt(("type_preset", col.source_idx))
                                                    .width(24.0)
                                                    .selected_text("")
                                                    .show_ui(ui, |ui| {
                                                        for &ty in COMMON_TYPES {
                                                            ui.selectable_value(
                                                                &mut col.sql_type,
                                                                ty.to_owned(),
                                                                ty,
                                                            );
                                                        }
                                                    });
                                            });
                                            ui.checkbox(&mut col.nullable, "NULL");
                                            let sample: String = first_row
                                                .and_then(|r| r.get(col.source_idx))
                                                .map_or("", String::as_str)
                                                .chars()
                                                .take(30)
                                                .collect();
                                            ui.label(text(sample, 11.5, palette().muted));
                                            ui.end_row();
                                        }
                                    });

                                if let Ok(ddl) = import::build_create_table_sql(
                                    &state.schema,
                                    &state.new_table_name,
                                    &state.new_columns,
                                    state.add_auto_id,
                                ) {
                                    ui.add_space(4.0);
                                    let mut ddl_ro = ddl.as_str();
                                    frame(palette().surface, 8, 6)
                                        .corner_radius(5)
                                        .stroke(Stroke::new(1.0_f32, palette().border))
                                        .show(ui, |ui| {
                                            ui.add(
                                                TextEdit::multiline(&mut ddl_ro)
                                                    .font(results_font_id(ui.ctx(), 11.5))
                                                    .frame(false)
                                                    .desired_rows(3)
                                                    .desired_width(ui.available_width()),
                                            );
                                        });
                                }
                            });
                        }
                    }

                    // 4. Data Preview Strip (first 5 rows).
                    if !sample_rows.is_empty() {
                        import_card(ui, tr("Data preview (first 5 rows)"), |ui| {
                            let col_count = state.cached_headers.len().min(10);
                            ScrollArea::horizontal()
                                .id_salt("import_preview_h")
                                .show(ui, |ui| {
                                    Grid::new("import_preview_grid")
                                        .num_columns(col_count)
                                        .spacing([12.0, 3.0])
                                        .striped(true)
                                        .show(ui, |ui| {
                                            for h in state.cached_headers.iter().take(col_count) {
                                                ui.label(text(h, 11.5, palette().accent).strong());
                                            }
                                            ui.end_row();
                                            for row in sample_rows.iter().take(5) {
                                                for c in 0..col_count {
                                                    let cell: String = row
                                                        .get(c)
                                                        .map_or("", String::as_str)
                                                        .chars()
                                                        .take(32)
                                                        .collect();
                                                    ui.label(
                                                        RichText::new(cell)
                                                            .font(results_font_id(ui.ctx(), 11.5))
                                                            .color(palette().ink),
                                                    );
                                                }
                                                ui.end_row();
                                            }
                                        });
                                });
                        });
                    }
                }

                // Error or live import progress panel.
                if let Some(err) = &state.error {
                    frame(palette().error_bg, 10, 8)
                        .corner_radius(6)
                        .show(ui, |ui| {
                            ui.label(text(err, 12.0, palette().error));
                        });
                }
                if let Some(progress) = &state.last_progress {
                    match progress {
                        ImportProgress::Running {
                            imported,
                            failed,
                            total,
                        } => {
                            let frac = if *total == 0 {
                                1.0
                            } else {
                                ((*imported + *failed) as f32 / *total as f32).clamp(0.0, 1.0)
                            };
                            ui.add(
                                ProgressBar::new(frac).text(msg!(
                                    "Importing {imported} / {total} rows ({failed} failed)…",
                                    "正在导入 {imported} / {total} 行（失败 {failed} 行）…"
                                )),
                            );
                        }
                        ImportProgress::Done {
                            imported,
                            failed,
                            total,
                            rolled_back,
                            cancelled,
                            errors,
                        } => {
                            let ok_clean = *failed == 0 && !*rolled_back && !*cancelled;
                            let bg = if ok_clean {
                                palette().soft
                            } else {
                                palette().error_bg
                            };
                            let fg = if ok_clean {
                                palette().accent
                            } else {
                                palette().error
                            };
                            frame(bg, 10, 8).corner_radius(6).show(ui, |ui| {
                                let summary = if *cancelled && *rolled_back {
                                    msg!(
                                        "Import cancelled and rolled back (0 / {total} rows committed).",
                                        "导入已取消并回滚（已提交 0 / {total} 行）。"
                                    )
                                } else if *cancelled {
                                    msg!(
                                        "Import cancelled: {imported} / {total} rows imported before stop.",
                                        "导入已取消：停止前已导入 {imported} / {total} 行。"
                                    )
                                } else if *rolled_back {
                                    msg!(
                                        "Import failed and rolled back all changes (0 / {total} rows committed).",
                                        "导入失败并已全部回滚（已提交 0 / {total} 行）。"
                                    )
                                } else {
                                    msg!(
                                        "Import finished: {imported} / {total} rows imported, {failed} failed.",
                                        "导入完成：成功 {imported} / {total} 行，失败 {failed} 行。"
                                    )
                                };
                                ui.label(text(summary, 12.5, fg).strong());
                                for e in errors.iter().take(6) {
                                    ui.label(text(e, 11.5, palette().error));
                                }
                            });
                        }
                        ImportProgress::Fatal(msg) => {
                            frame(palette().error_bg, 10, 8)
                                .corner_radius(6)
                                .show(ui, |ui| {
                                    ui.label(text(msg, 12.0, palette().error));
                                });
                        }
                    }
                }
            });

        ui.add_space(8.0);
        ui.separator();
        ui.add_space(6.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let can_start = !is_running && !is_loading_file && !read_only && state.loaded.is_some();
            if is_running {
                if button(ui, Some(Icon::Stop), tr("Cancel import"), ButtonKind::Outline).clicked()
                {
                    cancel_import = true;
                }
            } else if ui
                .add_enabled_ui(can_start, |ui| {
                    button(ui, Some(Icon::Import), tr("Start import"), ButtonKind::Primary)
                })
                .inner
                .clicked()
            {
                start_import = true;
            }
            if button(ui, None, tr("Close"), ButtonKind::Ghost).clicked() {
                if is_running {
                    cancel_import = true;
                }
                close_dialog = true;
            }
            if read_only {
                ui.label(text(
                    tr("Disabled on read-only connections"),
                    12.0,
                    palette().error,
                ));
            }
        });
    });

    if cancel_import && let Some((_, flag)) = &state.running {
        flag.store(true, Ordering::Relaxed);
    }

    if start_import && let Some(loaded) = &state.loaded {
        state.error = None;
        state.last_progress = None;
        let sheet = &loaded.sheets[state.selected_sheet];
        let (_, data_rows) = import::extract_headers_and_rows(sheet, state.first_row_header);
        let shared_rows: Arc<[Vec<String>]> = Arc::from(data_rows);

        let build_result: Result<ImportJob, String> = match state.target_mode {
            TargetMode::ExistingTable => {
                if state.schema.trim().is_empty() || state.existing_table.trim().is_empty() {
                    Err(tr("Select a target database and table.").into())
                } else {
                    let mappings: Vec<(usize, String)> = state
                        .existing_mappings
                        .iter()
                        .filter_map(|m| {
                            m.target_column
                                .as_ref()
                                .map(|col| (m.source_idx, col.clone()))
                        })
                        .collect();
                    if mappings.is_empty() {
                        Err(tr("Map at least one source column to a target column.").into())
                    } else {
                        Ok(ImportJob {
                            schema: state.schema.clone(),
                            table: state.existing_table.clone(),
                            target_mode: TargetMode::ExistingTable,
                            import_mode: state.import_mode,
                            create_table_sql: None,
                            mappings,
                            rows: shared_rows,
                            empty_as_null: state.empty_as_null,
                            literal_null_as_null: state.literal_null_as_null,
                            continue_on_error: state.continue_on_error,
                            use_transaction: state.use_transaction,
                        })
                    }
                }
            }
            TargetMode::NewTable => import::build_create_table_sql(
                &state.schema,
                &state.new_table_name,
                &state.new_columns,
                state.add_auto_id,
            )
            .map(|ddl| {
                let mappings: Vec<(usize, String)> = state
                    .new_columns
                    .iter()
                    .filter(|c| c.include)
                    .map(|c| (c.source_idx, c.name.trim().to_owned()))
                    .collect();
                ImportJob {
                    schema: state.schema.clone(),
                    table: state.new_table_name.trim().to_owned(),
                    target_mode: TargetMode::NewTable,
                    import_mode: ImportMode::Insert,
                    create_table_sql: Some(ddl),
                    mappings,
                    rows: shared_rows,
                    empty_as_null: state.empty_as_null,
                    literal_null_as_null: state.literal_null_as_null,
                    continue_on_error: state.continue_on_error,
                    use_transaction: state.use_transaction,
                }
            }),
        };

        match build_result {
            Ok(job) => {
                if let Some(session) = app.sessions.get(&state.profile_id) {
                    let cancel_flag = Arc::new(AtomicBool::new(false));
                    match session.workers.start_import(job, Arc::clone(&cancel_flag)) {
                        Ok(rx) => state.running = Some((rx, cancel_flag)),
                        Err(err) => state.error = Some(err),
                    }
                } else {
                    state.error = Some(tr("Connection is offline").into());
                }
            }
            Err(err) => state.error = Some(err),
        }
    }

    !(close_dialog || (!is_running && response.should_close()))
}

fn import_card(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui)) {
    frame(palette().canvas, 12, 10)
        .corner_radius(8)
        .stroke(Stroke::new(1.0_f32, palette().border))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.label(text(title, 13.0, palette().ink).strong());
            body(ui);
        });
}
