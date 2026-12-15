use super::locale::{msg, tr};
use super::{
    App, Content, Dialog, Load, SQL_VIEW_FILE_LIMIT, backup_dialog, encode_sql_file, grid,
    import_dialog, style,
};
use crate::{db, profiles};
use eframe::egui::*;
use std::{fs, path::PathBuf, sync::mpsc};

impl App {
    pub(super) fn open_file(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter(tr("SQL files"), &["sql"])
            .pick_file()
        else {
            return;
        };
        self.open_sql_path(path);
    }

    pub(super) fn open_sql_path(&mut self, path: PathBuf) {
        let canonical = fs::canonicalize(&path).ok();
        if let Some(existing_id) = self.tabs.iter().find_map(|tab| match &tab.content {
            Content::Query(q) => {
                let open_path = q.path.as_ref()?;
                let same = open_path == &path
                    || canonical
                        .as_ref()
                        .is_some_and(|c| fs::canonicalize(open_path).ok().as_ref() == Some(c));
                same.then_some(tab.id)
            }
            _ => None,
        }) {
            self.activate_tab(existing_id);
            self.focus_editor = Some(existing_id);
            return;
        }
        match fs::metadata(&path) {
            Ok(meta) if meta.len() > SQL_VIEW_FILE_LIMIT => {
                self.open_stream_runner_with_path(path);
                self.notice(
                    tr("SQL file exceeds 32 MiB; opened in the streaming Large Script Runner instead."),
                    false,
                );
                return;
            }
            Ok(_) => {}
            Err(error) => {
                self.notice(
                    msg!(
                        "Could not open SQL file: {error}",
                        "无法打开 SQL 文件：{error}"
                    ),
                    true,
                );
                return;
            }
        }
        match fs::read(&path) {
            Ok(bytes) => {
                let has_bom = bytes.starts_with(b"\xEF\xBB\xBF");
                let body = if has_bom { &bytes[3..] } else { &bytes[..] };
                match std::str::from_utf8(body) {
                    Ok(sql) => {
                        let crlf = sql.contains("\r\n");
                        let normalized = if crlf {
                            sql.replace("\r\n", "\n")
                        } else if has_bom {
                            sql.to_owned()
                        } else {
                            // Reuse the validated Vec<u8> allocation without a second copy.
                            String::from_utf8(bytes).expect("already validated as UTF-8")
                        };
                        self.new_query_with_format(
                            None,
                            normalized,
                            self.preferred.clone(),
                            None,
                            Some(path),
                            crlf,
                            has_bom,
                        );
                    }
                    Err(_) => {
                        self.notice(tr("Could not open SQL file. Save it in UTF-8 first."), true)
                    }
                }
            }
            Err(error) => self.notice(
                msg!(
                    "Could not open SQL file: {error}",
                    "无法打开 SQL 文件：{error}"
                ),
                true,
            ),
        }
    }

    pub(super) fn open_stream_runner_with_path(&mut self, path: PathBuf) {
        let pid = self
            .active_tab()
            .and_then(|t| t.profile.clone())
            .or_else(|| self.preferred.clone())
            .unwrap_or_default();
        let schema = self
            .active_tab()
            .and_then(|t| match &t.content {
                Content::Query(q) => q.schema.clone(),
                Content::Object(i) => Some(i.object.schema.clone()),
                _ => None,
            })
            .or_else(|| {
                self.sessions
                    .get(&pid)
                    .and_then(|s| s.default_schema.clone())
            })
            .unwrap_or_default();
        let mut dlg = backup_dialog::BackupRestoreDialog::new(
            pid,
            schema,
            backup_dialog::BackupMode::RestoreScript,
        );
        dlg.restore_path = Some(path);
        self.dialog = Some(Dialog::BackupRestore(Box::new(dlg)));
    }

    pub(super) fn open_stream_runner_for_tab(&mut self, tab_id: u64) {
        let info = self.tabs.iter().find(|t| t.id == tab_id).and_then(|t| {
            let Content::Query(q) = &t.content else {
                return None;
            };
            Some((t.profile.clone(), q.schema.clone(), q.path.clone(), q.dirty))
        });
        let Some((tab_profile, tab_schema, path, dirty)) = info else {
            return;
        };
        let Some(path) = path else {
            self.notice(
                tr("Save this script to a .sql file first (Ctrl+S) to run it in streaming mode."),
                true,
            );
            return;
        };
        let pid = tab_profile
            .or_else(|| self.preferred.clone())
            .unwrap_or_default();
        let schema = tab_schema
            .or_else(|| {
                self.sessions
                    .get(&pid)
                    .and_then(|s| s.default_schema.clone())
            })
            .unwrap_or_default();
        let mut dlg = backup_dialog::BackupRestoreDialog::new(
            pid,
            schema,
            backup_dialog::BackupMode::RestoreScript,
        );
        dlg.restore_path = Some(path);
        self.dialog = Some(Dialog::BackupRestore(Box::new(dlg)));
        if dirty {
            self.notice(
                tr("Unsaved changes exist; streaming runner will execute the saved file on disk."),
                false,
            );
        }
    }

    pub(super) fn open_dropped_import_file(&mut self, path: PathBuf) {
        if let Some(Dialog::Import(state)) = &mut self.dialog {
            let target_cols = if state.target_mode == crate::import::TargetMode::ExistingTable
                && !state.schema.is_empty()
                && !state.existing_table.is_empty()
            {
                self.sessions
                    .get(&state.profile_id)
                    .and_then(|s| {
                        s.columns
                            .get(&(state.schema.clone(), state.existing_table.clone()))
                    })
                    .and_then(|load| match load {
                        Load::Ready(cols) => Some(cols.clone()),
                        _ => None,
                    })
            } else {
                None
            };
            state.load_file_path(&path, target_cols.as_deref());
            return;
        }

        let online_profile = self
            .active_tab()
            .and_then(|t| t.profile.as_deref())
            .filter(|id| self.sessions.get(*id).is_some_and(|s| s.info.is_some()))
            .or_else(|| {
                self.preferred
                    .as_deref()
                    .filter(|id| self.sessions.get(*id).is_some_and(|s| s.info.is_some()))
            })
            .or_else(|| {
                self.profiles
                    .iter()
                    .map(|p| p.id.as_str())
                    .find(|id| self.sessions.get(*id).is_some_and(|s| s.info.is_some()))
            })
            .map(str::to_owned);

        let Some(profile_id) = online_profile else {
            self.notice(
                tr("Connect to MySQL before dropping Excel/CSV files to import."),
                true,
            );
            return;
        };
        if self.get_profile(&profile_id).is_some_and(|p| p.read_only) {
            self.notice(tr("Read-only connection: write statement blocked."), true);
            return;
        }
        let schema = self
            .active_tab()
            .filter(|t| t.profile.as_deref() == Some(profile_id.as_str()))
            .and_then(|t| match &t.content {
                Content::Query(q) => q.schema.clone(),
                Content::Object(i) => Some(i.object.schema.clone()),
                _ => None,
            })
            .or_else(|| {
                self.sessions
                    .get(&profile_id)
                    .and_then(|s| s.default_schema.clone())
            })
            .or_else(|| {
                self.sessions
                    .get(&profile_id)
                    .and_then(|s| match &s.schemas {
                        Load::Ready(list) => list
                            .iter()
                            .find(|name| {
                                !matches!(
                                    name.as_str(),
                                    "information_schema" | "mysql" | "performance_schema" | "sys"
                                )
                            })
                            .or_else(|| list.first())
                            .cloned(),
                        _ => None,
                    })
            })
            .unwrap_or_default();
        let mut dlg = import_dialog::ImportDialog::new(profile_id, schema, None);
        dlg.load_file_path(&path, None);
        self.dialog = Some(Dialog::Import(Box::new(dlg)));
    }

    pub(super) fn handle_dropped_files(&mut self, ctx: &Context) {
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        if dropped.is_empty() {
            return;
        }
        for file in dropped {
            let Some(path) = file.path else {
                continue;
            };
            if path.is_dir() {
                self.notice(
                    tr("Folders cannot be dropped directly. Drop .sql, .csv, or Excel files."),
                    true,
                );
                continue;
            }
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            match ext.as_str() {
                "csv" | "tsv" | "xlsx" | "xls" | "xlsm" => {
                    self.open_dropped_import_file(path);
                }
                "sql" | "ddl" | "dml" | "txt" | "md" | "" => {
                    self.open_sql_path(path);
                }
                _ => {
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.display().to_string());
                    self.notice(
                        msg!(
                            "Unsupported file type: {name} (supports .sql, .csv, .tsv, .xlsx, .xls)",
                            "不支持的文件类型：{name}（支持 .sql、.csv、.tsv、.xlsx、.xls）"
                        ),
                        true,
                    );
                }
            }
        }
    }

    pub(super) fn paint_drop_overlay(&self, ctx: &Context) {
        let hovered = ctx.input(|i| i.raw.hovered_files.clone());
        if hovered.is_empty() {
            return;
        }
        let rect = ctx.content_rect();
        let painter = ctx.layer_painter(LayerId::new(
            Order::Foreground,
            Id::new("file_drop_overlay"),
        ));
        painter.rect_filled(rect, 0.0, Color32::from_black_alpha(150));

        let card_size = vec2(400.0_f32.min(rect.width() - 48.0), 146.0);
        let card = Rect::from_center_size(rect.center(), card_size);
        let p = style::palette();
        painter.rect_filled(card, 12.0, p.surface);
        painter.rect_stroke(
            card,
            12.0,
            Stroke::new(2.0_f32, p.accent),
            StrokeKind::Inside,
        );
        style::Icon::Import.paint(
            &painter,
            pos2(card.center().x, card.top() + 36.0),
            26.0,
            p.accent,
        );
        painter.text(
            pos2(card.center().x, card.top() + 74.0),
            Align2::CENTER_CENTER,
            tr("Drop files to open"),
            FontId::proportional(15.0),
            p.ink,
        );
        let sub = if hovered.len() == 1
            && let Some(name) = hovered[0]
                .path
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
        {
            name
        } else if hovered.len() > 1 {
            msg!("{} files ready to open", "已拖入 {} 个文件", hovered.len())
        } else {
            tr("Supports .sql scripts and .csv / .tsv / .xlsx / .xls import").to_owned()
        };
        painter.text(
            pos2(card.center().x, card.top() + 104.0),
            Align2::CENTER_CENTER,
            sub,
            FontId::proportional(12.0),
            p.muted,
        );
    }

    pub(super) fn save_file(&mut self, as_new: bool) {
        let trim_trailing = self.settings.editor.trim_trailing_whitespace_on_save;
        let name = self
            .active_tab()
            .map(|t| t.name.clone())
            .unwrap_or_default();
        let Some(query) = self.active_query() else {
            return;
        };
        let path = if as_new { None } else { query.path.clone() }.or_else(|| {
            let filename = if name.ends_with(".sql") {
                name
            } else {
                format!("{name}.sql")
            };
            rfd::FileDialog::new()
                .add_filter(tr("SQL files"), &["sql"])
                .set_file_name(filename)
                .save_file()
        });
        let Some(path) = path else {
            return;
        };
        if trim_trailing
            && !query.assist.is_large_readonly()
            && query.sql.lines().any(|line| line.ends_with([' ', '\t']))
        {
            let ended_newline = query.sql.ends_with('\n');
            let mut trimmed: String = query
                .sql
                .lines()
                .map(|line| line.trim_end_matches([' ', '\t']))
                .collect::<Vec<_>>()
                .join("\n");
            if ended_newline {
                trimmed.push('\n');
            }
            if trimmed != query.sql {
                query.sql = trimmed;
                query.assist.changed();
            }
        }
        let encoded = encode_sql_file(&query.sql, query.crlf, query.has_bom);
        match profiles::write_atomic(&path, &encoded) {
            Ok(()) => {
                query.path = Some(path.clone());
                query.dirty = false;
                if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == self.active) {
                    tab.name = path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                }
                self.workspace_dirty = true;
                self.notice(msg!("Saved {}", "已保存 {}", path.display()), false);
            }
            Err(error) => self.notice(
                msg!(
                    "Could not save SQL file: {error}",
                    "无法保存 SQL 文件：{error}"
                ),
                true,
            ),
        }
    }

    pub(super) fn open_export_dialog(&mut self) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let online = tab
            .profile
            .as_deref()
            .and_then(|id| self.sessions.get(id))
            .is_some_and(|s| s.info.is_some());
        let (has_grid, can_stream) = match &tab.content {
            Content::Query(q) => {
                if let Some(pin_id) = q.active_pinned
                    && q.pinned_results.iter().any(|p| p.id == pin_id)
                {
                    (true, false)
                } else {
                    (
                        q.report
                            .as_ref()
                            .and_then(|r| r.outputs.get(q.selected_output))
                            .is_some_and(|o| matches!(o, db::Output::Grid(_))),
                        online && q.last_executed_sql.is_some(),
                    )
                }
            }
            Content::Object(i) => (
                i.kind != db::Inspection::Definition
                    && matches!(i.results.get(&i.kind), Some(Load::Ready(_))),
                online && i.kind == db::Inspection::Data,
            ),
            Content::Monitor(m) => (m.active_grid().is_some(), false),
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
            | Content::Scheduler(_) => (false, false),
        };
        if !has_grid {
            return;
        }
        self.dialog = Some(Dialog::Export {
            format: self.settings.results.default_export,
            full_query: false,
            can_stream,
        });
    }

    pub(super) fn perform_export(
        &mut self,
        ctx: &Context,
        format: db::ExportFormat,
        full_query: bool,
    ) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let ext = format.extension();
        let default_name = match &tab.content {
            Content::Object(i) => format!("{}.{ext}", i.object.name),
            Content::Monitor(m) => format!("{}.{ext}", m.kind.export_stem()),
            Content::Query(_)
            | Content::Console(_)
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
            | Content::Scheduler(_) => {
                format!("results.{ext}")
            }
        };
        let Some(path) = rfd::FileDialog::new()
            .add_filter(format.label(), &[ext])
            .set_file_name(default_name)
            .save_file()
        else {
            return;
        };
        let table_name = match &tab.content {
            Content::Object(i) => Some(i.object.qualified()),
            Content::Query(_)
            | Content::Console(_)
            | Content::Monitor(_)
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
            | Content::Scheduler(_) => None,
        };
        let cfg = db::ExportOptions {
            format,
            csv_bom: self.settings.results.csv_bom,
            csv_null_literal: self.settings.results.csv_null_literal,
            table_name,
        };
        if full_query
            && let Some(profile_id) = tab.profile.as_deref()
            && let Some(session) = self.sessions.get(profile_id).filter(|s| s.info.is_some())
        {
            let sql_res = match &tab.content {
                Content::Query(q) => Ok(q.last_executed_sql.clone()),
                Content::Object(i) if i.kind == db::Inspection::Data => {
                    let filter = i.data_filter.trim();
                    let order = i.data_order.trim();
                    if let Err(err) = crate::sql::validate_clause_fragment(filter) {
                        Err(format!("Invalid WHERE filter: {err}"))
                    } else if let Err(err) = crate::sql::validate_clause_fragment(order) {
                        Err(format!("Invalid ORDER BY clause: {err}"))
                    } else {
                        let mut s = format!("SELECT * FROM {}", i.object.qualified());
                        if !filter.is_empty() {
                            s.push_str(" WHERE ");
                            s.push_str(filter);
                        }
                        if !order.is_empty() {
                            s.push_str(" ORDER BY ");
                            s.push_str(order);
                        }
                        Ok(Some(s))
                    }
                }
                _ => Ok(None),
            };
            match sql_res {
                Err(err) => {
                    self.notice(err, true);
                    return;
                }
                Ok(Some(sql)) => {
                    let export_schema = match &tab.content {
                        Content::Query(q) => q.schema.clone(),
                        _ => None,
                    }
                    .or_else(|| session.default_schema.clone());
                    session.workers.stream_export(sql, export_schema, path, cfg);
                    self.notice(tr("Exporting full query in background…"), false);
                    return;
                }
                Ok(None) => {}
            }
        }
        let grid_owned = match &tab.content {
            Content::Query(query) => {
                if let Some(pin_id) = query.active_pinned
                    && let Some(pinned) = query.pinned_results.iter().find(|p| p.id == pin_id)
                {
                    let order = pinned.selection.column_order();
                    if order.len() == pinned.grid.columns.len()
                        && order.iter().enumerate().any(|(i, &src)| i != src)
                    {
                        pinned.grid.reordered(order)
                    } else {
                        pinned.grid.clone()
                    }
                } else {
                    match query
                        .report
                        .as_ref()
                        .and_then(|report| report.outputs.get(query.selected_output))
                    {
                        Some(db::Output::Grid(grid)) => {
                            let order = query
                                .selections
                                .get(&query.selected_output)
                                .map(grid::Selection::column_order)
                                .unwrap_or(&[]);
                            if order.len() == grid.columns.len()
                                && order.iter().enumerate().any(|(i, &src)| i != src)
                            {
                                grid.reordered(order)
                            } else {
                                grid.clone()
                            }
                        }
                        _ => return,
                    }
                }
            }
            Content::Object(inspector) => match inspector.results.get(&inspector.kind) {
                Some(Load::Ready(grid)) => {
                    let order = inspector
                        .selections
                        .get(&inspector.kind)
                        .map(grid::Selection::column_order)
                        .unwrap_or(&[]);
                    if order.len() == grid.columns.len()
                        && order.iter().enumerate().any(|(i, &src)| i != src)
                    {
                        grid.reordered(order)
                    } else {
                        grid.clone()
                    }
                }
                _ => return,
            },
            Content::Monitor(monitor) => match monitor.active_grid() {
                Some(grid) => grid.clone(),
                None => return,
            },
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
            | Content::Scheduler(_) => return,
        };
        let had_truncated = grid_owned.truncated_cells;
        let active_session = tab
            .profile
            .as_deref()
            .and_then(|pid| self.sessions.get(pid))
            .filter(|s| s.info.is_some());
        if let Some(session) = active_session {
            session.workers.export_grid_async(grid_owned, path, cfg);
        } else {
            let (tx, rx) = mpsc::channel();
            let wake = ctx.clone();
            std::thread::spawn(move || {
                let res = db::export_grid(&grid_owned, &path, &cfg).map(|rows| (rows, path));
                let _ = tx.send(res);
                wake.request_repaint();
            });
            self.offline_export_rx = Some(rx);
        }
        if had_truncated {
            self.notice(
                tr("Exporting loaded view in background… Note: cells > 64 KiB are truncated (use Full query export for complete values)."),
                false,
            );
        } else {
            self.notice(tr("Exporting results in background…"), false);
        }
    }
}
