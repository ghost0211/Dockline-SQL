use super::edits::TableEdits;
use super::grid::{Selection, sql_literal_typed};
use super::locale::tr;
use super::{Action, style::*};
use crate::{db, preferences::MaskingSettings};
use eframe::egui::*;

pub(super) struct RecordViewParams<'a> {
    pub id_salt: u64,
    pub grid: &'a db::Grid,
    pub selection: &'a mut Selection,
    pub field_filter: &'a mut String,
    pub edits: Option<&'a TableEdits>,
    pub editable: bool,
    pub table_name: Option<&'a str>,
    pub masking: Option<(&'a MaskingSettings, bool)>,
    pub no_backslash_escapes: bool,
}

/// Formats a single row from a grid as a pretty JSON object string.
pub(super) fn format_row_json(
    grid: &db::Grid,
    source_row: usize,
    edits: Option<&TableEdits>,
    masking: Option<(&MaskingSettings, bool)>,
) -> String {
    let mut map = serde_json::Map::new();
    let Some(row) = grid.rows.get(source_row) else {
        return "{}".to_owned();
    };
    for (col_idx, col_name) in grid.columns.iter().enumerate() {
        let masked = masking.is_some_and(|(m, active)| active && m.matches_column(col_name));
        let val = if let Some(staged) = edits.and_then(|e| e.updates.get(&(source_row, col_idx))) {
            match staged {
                None => serde_json::Value::Null,
                Some(v) => {
                    if masked {
                        serde_json::Value::String(MaskingSettings::mask_value(col_name, v))
                    } else {
                        cell_json_value(v, grid.column_meta.get(col_idx))
                    }
                }
            }
        } else {
            match row.get(col_idx) {
                None | Some(db::Cell::Null) => serde_json::Value::Null,
                Some(cell) => {
                    let raw = cell.text();
                    if masked {
                        serde_json::Value::String(MaskingSettings::mask_value(col_name, raw))
                    } else {
                        cell_json_value(raw, grid.column_meta.get(col_idx))
                    }
                }
            }
        };
        map.insert(col_name.clone(), val);
    }
    serde_json::to_string_pretty(&serde_json::Value::Object(map))
        .unwrap_or_else(|_| "{}".to_owned())
}

fn cell_json_value(raw: &str, meta: Option<&db::ColumnMeta>) -> serde_json::Value {
    if meta.is_some_and(|m| m.is_json)
        && let Ok(parsed) = serde_json::from_str::<serde_json::Value>(raw)
    {
        return parsed;
    }
    if meta.is_some_and(|m| m.is_numeric) {
        if let Ok(i) = raw.parse::<i64>() {
            return serde_json::Value::Number(i.into());
        }
        if let Ok(u) = raw.parse::<u64>() {
            return serde_json::Value::Number(u.into());
        }
    }
    serde_json::Value::String(raw.to_owned())
}

/// Formats a single row as a vertical MySQL `\G`-style text block.
pub(super) fn format_row_vertical(
    grid: &db::Grid,
    source_row: usize,
    edits: Option<&TableEdits>,
    masking: Option<(&MaskingSettings, bool)>,
) -> String {
    let Some(row) = grid.rows.get(source_row) else {
        return String::new();
    };
    let max_name = grid
        .columns
        .iter()
        .map(|c| c.chars().count())
        .max()
        .unwrap_or(0);
    let mut out = format!(
        "*************************** {}. row ***************************\n",
        source_row + 1
    );
    for (col_idx, col_name) in grid.columns.iter().enumerate() {
        let masked = masking.is_some_and(|(m, active)| active && m.matches_column(col_name));
        let display =
            if let Some(staged) = edits.and_then(|e| e.updates.get(&(source_row, col_idx))) {
                match staged {
                    None => "NULL".to_owned(),
                    Some(v) => {
                        if masked {
                            MaskingSettings::mask_value(col_name, v)
                        } else {
                            v.clone()
                        }
                    }
                }
            } else {
                match row.get(col_idx) {
                    None | Some(db::Cell::Null) => "NULL".to_owned(),
                    Some(cell) => {
                        let raw = cell.text();
                        if masked {
                            MaskingSettings::mask_value(col_name, raw)
                        } else {
                            raw.to_owned()
                        }
                    }
                }
            };
        let pad = max_name.saturating_sub(col_name.chars().count());
        out.push_str(&" ".repeat(pad));
        out.push_str(col_name);
        out.push_str(": ");
        out.push_str(&display);
        out.push('\n');
    }
    out
}

/// Formats a single row as a SQL `INSERT` statement.
pub(super) fn format_row_insert(
    grid: &db::Grid,
    source_row: usize,
    table_name: &str,
    edits: Option<&TableEdits>,
    no_backslash_escapes: bool,
) -> String {
    let Some(row) = grid.rows.get(source_row) else {
        return String::new();
    };
    let cols: Vec<String> = grid.columns.iter().map(|c| db::identifier(c)).collect();
    let vals: Vec<String> = grid
        .columns
        .iter()
        .enumerate()
        .map(|(col_idx, _)| {
            let meta = grid.column_meta.get(col_idx);
            let is_num = meta.is_some_and(|m| m.is_numeric);
            let is_bin = meta.is_some_and(|m| m.is_binary);
            if let Some(staged) = edits.and_then(|e| e.updates.get(&(source_row, col_idx))) {
                match staged {
                    None => "NULL".to_owned(),
                    Some(v) => {
                        let tmp = db::Cell::Text(v.clone());
                        sql_literal_typed(Some(&tmp), is_num, is_bin, no_backslash_escapes)
                    }
                }
            } else {
                sql_literal_typed(row.get(col_idx), is_num, is_bin, no_backslash_escapes)
            }
        })
        .collect();
    format!(
        "INSERT INTO {} ({}) VALUES ({});",
        table_name,
        cols.join(", "),
        vals.join(", ")
    )
}

fn try_pretty_json(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if !(trimmed.starts_with('{') || trimmed.starts_with('[')) {
        return None;
    }
    let val: serde_json::Value = serde_json::from_str(trimmed).ok()?;
    serde_json::to_string_pretty(&val).ok()
}

pub(super) fn show(ui: &mut Ui, params: RecordViewParams<'_>, actions: &mut Vec<Action>) {
    let RecordViewParams {
        id_salt,
        grid,
        selection,
        field_filter,
        edits,
        editable,
        table_name,
        masking,
        no_backslash_escapes,
    } = params;

    let ordered = selection.ordered_rows(grid).to_vec();
    if ordered.is_empty() || grid.columns.is_empty() {
        empty(
            ui,
            Icon::Table,
            tr("No rows to display"),
            tr("Execute a query or adjust filters to inspect records in form view."),
        );
        return;
    }
    if selection.form_row >= ordered.len() {
        selection.form_row = ordered.len().saturating_sub(1);
    }
    let current_pos = selection.form_row;
    let source_row = ordered[current_pos];
    let total = ordered.len();
    let is_deleted = edits.is_some_and(|e| e.deleted_rows.contains(&source_row));

    // Top navigation bar
    let bar = frame(palette().canvas, 10, 4).show(ui, |ui| {
        ui.horizontal(|ui| {
            let can_prev = current_pos > 0;
            let can_next = current_pos + 1 < total;
            if ui
                .add_enabled_ui(can_prev, |ui| button(ui, None, "|<", ButtonKind::Ghost))
                .inner
                .on_hover_text(tr("First record"))
                .clicked()
            {
                selection.form_row = 0;
            }
            if ui
                .add_enabled_ui(can_prev, |ui| {
                    button(ui, None, tr("Prev"), ButtonKind::Ghost)
                })
                .inner
                .clicked()
            {
                selection.form_row = current_pos.saturating_sub(1);
            }
            let mut row_num_1based = current_pos + 1;
            let drag = ui.add(
                DragValue::new(&mut row_num_1based)
                    .range(1..=total)
                    .speed(0.2),
            );
            if drag.changed() {
                selection.form_row = row_num_1based.saturating_sub(1).min(total - 1);
            }
            ui.label(text(format!("/ {total}"), 12.0, palette().muted));
            if ui
                .add_enabled_ui(can_next, |ui| {
                    button(ui, None, tr("Next"), ButtonKind::Ghost)
                })
                .inner
                .clicked()
            {
                selection.form_row = (current_pos + 1).min(total - 1);
            }
            if ui
                .add_enabled_ui(can_next, |ui| button(ui, None, ">|", ButtonKind::Ghost))
                .inner
                .on_hover_text(tr("Last record"))
                .clicked()
            {
                selection.form_row = total - 1;
            }

            if is_deleted {
                ui.separator();
                pill(
                    ui,
                    tr("Marked for DELETE"),
                    palette().error_bg,
                    palette().error,
                );
            }

            ui.separator();
            icon(ui, Icon::Search, 12.5, palette().muted);
            ui.add(
                TextEdit::singleline(field_filter)
                    .hint_text(tr("Filter fields…"))
                    .desired_width(140.0),
            );
            if !field_filter.is_empty()
                && button(ui, Some(Icon::Close), "", ButtonKind::Ghost)
                    .on_hover_text(tr("Clear filter"))
                    .clicked()
            {
                field_filter.clear();
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.menu_button(text(tr("Copy record"), 12.0, palette().ink), |ui| {
                    if ui.button(tr("Copy as JSON")).clicked() {
                        ui.ctx()
                            .copy_text(format_row_json(grid, source_row, edits, masking));
                        ui.close();
                    }
                    if ui.button(tr("Copy as \\G vertical text")).clicked() {
                        ui.ctx()
                            .copy_text(format_row_vertical(grid, source_row, edits, masking));
                        ui.close();
                    }
                    if ui.button(tr("Copy as SQL INSERT")).clicked() {
                        let tbl = table_name.unwrap_or("`table_name`");
                        ui.ctx().copy_text(format_row_insert(
                            grid,
                            source_row,
                            tbl,
                            edits,
                            no_backslash_escapes,
                        ));
                        ui.close();
                    }
                });

                if editable {
                    if button(
                        ui,
                        None,
                        if is_deleted {
                            tr("Undo delete")
                        } else {
                            tr("Delete row")
                        },
                        if is_deleted {
                            ButtonKind::Outline
                        } else {
                            ButtonKind::Ghost
                        },
                    )
                    .clicked()
                    {
                        actions.push(Action::ToggleDeleteRow(source_row));
                    }
                    if button(ui, Some(Icon::Plus), tr("Add row"), ButtonKind::Ghost).clicked() {
                        actions.push(Action::AddTableRow);
                    }
                }
            });
        });
    });
    ui.painter().hline(
        bar.response.rect.x_range(),
        bar.response.rect.bottom() - 0.5,
        Stroke::new(1.0_f32, palette().border),
    );

    let row = &grid.rows[source_row];
    let needle = field_filter.trim().to_lowercase();
    let pk_cols = TableEdits::primary_key_cols(grid);
    let can_edit_row = editable && !pk_cols.is_empty() && !is_deleted;

    ScrollArea::vertical()
        .id_salt(("record_form", id_salt))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let total_w = ui.available_width();
            let name_col_w = (total_w * 0.28).clamp(160.0, 280.0);
            let mut visible_idx = 0usize;
            for (col_idx, col_name) in grid.columns.iter().enumerate() {
                let meta = grid.column_meta.get(col_idx);
                let masked =
                    masking.is_some_and(|(m, active)| active && m.matches_column(col_name));
                let staged = edits.and_then(|e| e.updates.get(&(source_row, col_idx)));
                let raw_cell = row.get(col_idx);

                let (is_null, is_truncated, display_value) = if let Some(staged_val) = staged {
                    match staged_val {
                        None => (true, false, String::new()),
                        Some(v) => {
                            let shown = if masked {
                                MaskingSettings::mask_value(col_name, v)
                            } else {
                                v.clone()
                            };
                            (false, false, shown)
                        }
                    }
                } else {
                    match raw_cell {
                        None | Some(db::Cell::Null) => (true, false, String::new()),
                        Some(db::Cell::Truncated(s)) => {
                            let shown = if masked {
                                MaskingSettings::mask_value(col_name, s)
                            } else {
                                s.clone()
                            };
                            (false, true, shown)
                        }
                        Some(db::Cell::Text(s)) => {
                            let shown = if masked {
                                MaskingSettings::mask_value(col_name, s)
                            } else {
                                s.clone()
                            };
                            (false, false, shown)
                        }
                    }
                };

                if !needle.is_empty() {
                    let name_hit = col_name.to_lowercase().contains(&needle);
                    let val_hit = display_value.to_lowercase().contains(&needle);
                    let comment_hit =
                        meta.is_some_and(|m| m.comment.to_lowercase().contains(&needle));
                    if !name_hit && !val_hit && !comment_hit {
                        continue;
                    }
                }

                let bg = if staged.is_some() {
                    palette().warn_bg
                } else if is_deleted {
                    palette().error_bg
                } else if visible_idx.is_multiple_of(2) {
                    palette().surface
                } else {
                    palette().stripe
                };
                visible_idx += 1;

                ui.push_id((source_row, col_idx), |ui| {
                    let row_resp = frame(bg, 12, 6).show(ui, |ui| {
                        ui.horizontal_top(|ui| {
                            // Left column: field name, PK badge, SQL type, comment
                            ui.allocate_ui_with_layout(
                                vec2(name_col_w, 0.0),
                                Layout::top_down(Align::LEFT),
                                |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            text(col_name, 12.5, palette().ink)
                                                .strong()
                                                .monospace(),
                                        );
                                        if meta.is_some_and(|m| m.is_primary_key) {
                                            pill(ui, "PK", palette().soft, palette().accent);
                                        }
                                        if staged.is_some() {
                                            pill(
                                                ui,
                                                tr("Edited"),
                                                palette().warn_bg,
                                                palette().warn,
                                            );
                                        }
                                    });
                                    let mut sub = String::new();
                                    if let Some(m) = meta {
                                        if !m.type_name.is_empty() {
                                            sub.push_str(&m.type_name);
                                        }
                                        if !m.comment.is_empty() {
                                            if !sub.is_empty() {
                                                sub.push_str(" · ");
                                            }
                                            sub.push_str(&m.comment);
                                        }
                                    }
                                    if !sub.is_empty() {
                                        ui.label(text(sub, 11.0, palette().muted));
                                    }
                                },
                            );

                            // Right column: value + actions
                            let action_reserve = if can_edit_row { 130.0 } else { 56.0 };
                            let value_w = (ui.available_width() - action_reserve).max(120.0);
                            ui.allocate_ui_with_layout(
                                vec2(value_w, 0.0),
                                Layout::top_down(Align::LEFT),
                                |ui| {
                                    if is_null {
                                        ui.label(
                                            text("NULL", 12.5, palette().muted)
                                                .italics()
                                                .monospace(),
                                        );
                                    } else {
                                        let is_json_like = !masked
                                            && (meta.is_some_and(|m| m.is_json)
                                                || display_value.trim_start().starts_with('{')
                                                || display_value.trim_start().starts_with('['));
                                        let pretty_key = ui.id().with("pretty_json");
                                        let mut show_pretty = ui
                                            .ctx()
                                            .data(|d| d.get_temp::<bool>(pretty_key))
                                            .unwrap_or(false);
                                        let shown_text = if show_pretty {
                                            try_pretty_json(&display_value)
                                                .unwrap_or_else(|| display_value.clone())
                                        } else {
                                            display_value.clone()
                                        };
                                        let multiline =
                                            shown_text.contains('\n') || shown_text.len() > 140;
                                        if multiline {
                                            let mut ro = shown_text.as_str();
                                            ui.add(
                                                TextEdit::multiline(&mut ro)
                                                    .font(TextStyle::Monospace)
                                                    .desired_width(value_w)
                                                    .desired_rows(
                                                        shown_text.lines().count().clamp(2, 10),
                                                    ),
                                            );
                                        } else {
                                            ui.add(
                                                Label::new(
                                                    text(&shown_text, 12.5, palette().ink)
                                                        .monospace(),
                                                )
                                                .wrap(),
                                            );
                                        }
                                        ui.horizontal(|ui| {
                                            if is_truncated {
                                                pill(
                                                    ui,
                                                    tr("Truncated (>64 KiB)"),
                                                    palette().warn_bg,
                                                    palette().warn,
                                                );
                                            }
                                            if is_json_like
                                                && try_pretty_json(&display_value).is_some()
                                                && button(
                                                    ui,
                                                    None,
                                                    if show_pretty {
                                                        tr("Compact JSON")
                                                    } else {
                                                        tr("Format JSON")
                                                    },
                                                    ButtonKind::Ghost,
                                                )
                                                .clicked()
                                            {
                                                show_pretty = !show_pretty;
                                                ui.ctx().data_mut(|d| {
                                                    d.insert_temp(pretty_key, show_pretty);
                                                });
                                            }
                                        });
                                    }
                                },
                            );

                            // Trailing controls
                            ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
                                if button(ui, Some(Icon::Copy), "", ButtonKind::Ghost)
                                    .on_hover_text(tr("Copy value"))
                                    .clicked()
                                {
                                    ui.ctx().copy_text(if is_null {
                                        "NULL".to_owned()
                                    } else {
                                        display_value.clone()
                                    });
                                }
                                if can_edit_row {
                                    let is_binary = meta.is_some_and(|m| m.is_binary);
                                    if staged.is_some()
                                        && button(ui, None, tr("Revert"), ButtonKind::Ghost)
                                            .clicked()
                                    {
                                        actions.push(Action::RevertCellEdit(source_row, col_idx));
                                    }
                                    if !is_truncated
                                        && !is_binary
                                        && button(ui, None, tr("Edit"), ButtonKind::Outline)
                                            .clicked()
                                    {
                                        actions.push(Action::EditCell(source_row, col_idx));
                                    }
                                }
                            });
                        });
                    });
                    ui.painter().hline(
                        row_resp.response.rect.x_range(),
                        row_resp.response.rect.bottom() - 0.5,
                        Stroke::new(0.5_f32, palette().border),
                    );
                });
            }

            if visible_idx == 0 {
                empty(
                    ui,
                    Icon::Search,
                    tr("No matching fields"),
                    tr("Try clearing the field filter."),
                );
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_grid() -> db::Grid {
        db::Grid {
            columns: vec!["id".into(), "name".into(), "payload".into(), "note".into()],
            column_meta: vec![
                db::ColumnMeta {
                    name: "id".into(),
                    type_name: "BIGINT".into(),
                    is_numeric: true,
                    is_primary_key: true,
                    ..Default::default()
                },
                db::ColumnMeta {
                    name: "name".into(),
                    type_name: "VARCHAR(64)".into(),
                    ..Default::default()
                },
                db::ColumnMeta {
                    name: "payload".into(),
                    type_name: "JSON".into(),
                    is_json: true,
                    ..Default::default()
                },
                db::ColumnMeta {
                    name: "note".into(),
                    type_name: "TEXT".into(),
                    ..Default::default()
                },
            ],
            rows: vec![vec![
                db::Cell::Text("42".into()),
                db::Cell::Text("Alice".into()),
                db::Cell::Text(r#"{"role":"admin"}"#.into()),
                db::Cell::Null,
            ]],
            total_rows: 1,
            truncated_cells: false,
            more_rows: false,
        }
    }

    #[test]
    fn formats_record_as_json_vertical_and_insert() {
        let grid = sample_grid();
        let json = format_row_json(&grid, 0, None, None);
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed["id"], 42);
        assert_eq!(parsed["name"], "Alice");
        assert_eq!(parsed["payload"]["role"], "admin");
        assert!(parsed["note"].is_null());

        let vert = format_row_vertical(&grid, 0, None, None);
        assert!(vert.contains("1. row"));
        assert!(vert.contains("name: Alice"));
        assert!(vert.contains("note: NULL"));

        let ins = format_row_insert(&grid, 0, "`users`", None, false);
        assert_eq!(
            ins,
            "INSERT INTO `users` (`id`, `name`, `payload`, `note`) VALUES (42, 'Alice', '{\"role\":\"admin\"}', NULL);"
        );
    }
}
