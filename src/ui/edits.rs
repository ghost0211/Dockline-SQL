use super::grid::sql_literal_typed;
use crate::db;
use std::collections::{BTreeMap, BTreeSet, HashMap};

type PkSnapshot = Vec<Option<String>>;

#[derive(Clone, Debug, Default)]
pub(super) struct TableEdits {
    pub updates: HashMap<(usize, usize), Option<String>>,
    pub deleted_rows: BTreeSet<usize>,
    pub inserted_rows: Vec<Vec<Option<String>>>,
    /// Original primary-key values captured at stage time to guard against grid drift.
    row_pk_snapshots: HashMap<usize, PkSnapshot>,
}

fn capture_pk_snapshot(row_idx: usize, grid: &db::Grid, pk_cols: &[usize]) -> Option<PkSnapshot> {
    let row = grid.rows.get(row_idx)?;
    let mut snap = Vec::with_capacity(pk_cols.len());
    for &pk in pk_cols {
        let val = match row.get(pk) {
            None | Some(db::Cell::Null) => None,
            Some(db::Cell::Text(t)) => Some(t.clone()),
            Some(db::Cell::Truncated(_)) => return None,
        };
        snap.push(val);
    }
    Some(snap)
}

impl TableEdits {
    pub fn is_empty(&self) -> bool {
        self.updates.is_empty() && self.deleted_rows.is_empty() && self.inserted_rows.is_empty()
    }

    pub fn change_count(&self) -> usize {
        self.updates.len() + self.deleted_rows.len() + self.inserted_rows.len()
    }

    pub fn clear(&mut self) {
        self.updates.clear();
        self.deleted_rows.clear();
        self.inserted_rows.clear();
        self.row_pk_snapshots.clear();
    }

    fn cleanup_snapshot_if_unused(&mut self, row: usize) {
        if !self.deleted_rows.contains(&row) && !self.updates.keys().any(|&(r, _)| r == row) {
            self.row_pk_snapshots.remove(&row);
        }
    }

    pub fn stage_cell(
        &mut self,
        row: usize,
        col: usize,
        value: Option<String>,
        grid: &db::Grid,
    ) -> Result<(), &'static str> {
        let Some(orig_cell) = grid.rows.get(row).and_then(|r| r.get(col)) else {
            return Err("Target cell is no longer present in the loaded grid.");
        };
        if matches!(orig_cell, db::Cell::Truncated(_)) {
            return Err(
                "Cannot edit a truncated value (> 64 KiB) inline without risking data loss.",
            );
        }
        if grid.column_meta.get(col).is_some_and(|m| m.is_binary) {
            return Err("Binary / BLOB columns cannot be edited inline.");
        }
        let pk_cols = Self::primary_key_cols(grid);
        if pk_cols.is_empty() {
            return Err("This table has no primary key; inline updates require a primary key.");
        }
        let Some(snap) = capture_pk_snapshot(row, grid, &pk_cols) else {
            return Err("Row primary key is truncated or unavailable; cannot stage edit safely.");
        };
        let same_as_original = match (orig_cell, &value) {
            (db::Cell::Null, None) => true,
            (db::Cell::Text(t), Some(v)) => t == v,
            _ => false,
        };
        if same_as_original {
            self.updates.remove(&(row, col));
            self.cleanup_snapshot_if_unused(row);
        } else {
            self.row_pk_snapshots.entry(row).or_insert(snap);
            self.updates.insert((row, col), value);
        }
        Ok(())
    }

    pub fn revert_cell(&mut self, row: usize, col: usize) -> bool {
        let removed = self.updates.remove(&(row, col)).is_some();
        if removed {
            self.cleanup_snapshot_if_unused(row);
        }
        removed
    }

    pub fn toggle_delete(&mut self, row: usize, grid: &db::Grid) -> Result<(), &'static str> {
        if self.deleted_rows.remove(&row) {
            self.cleanup_snapshot_if_unused(row);
            return Ok(());
        }
        let pk_cols = Self::primary_key_cols(grid);
        if pk_cols.is_empty() {
            return Err("This table has no primary key; deletes require a primary key.");
        }
        let Some(snap) = capture_pk_snapshot(row, grid, &pk_cols) else {
            return Err("Row primary key is truncated or unavailable; cannot stage delete safely.");
        };
        self.row_pk_snapshots.entry(row).or_insert(snap);
        self.deleted_rows.insert(row);
        Ok(())
    }

    pub fn primary_key_cols(grid: &db::Grid) -> Vec<usize> {
        grid.column_meta
            .iter()
            .enumerate()
            .filter(|(_, meta)| meta.is_primary_key)
            .map(|(idx, _)| idx)
            .collect()
    }

    pub fn generate_statements(
        &self,
        object: &db::SchemaObject,
        grid: &db::Grid,
        no_backslash_escapes: bool,
    ) -> Result<Vec<db::TableEditStmt>, &'static str> {
        if self.is_empty() {
            return Err("No pending changes.");
        }
        let table = object.qualified();
        let pk_cols = Self::primary_key_cols(grid);
        if (!self.updates.is_empty() || !self.deleted_rows.is_empty()) && pk_cols.is_empty() {
            return Err(
                "This table has no primary key in the result set; updates and deletes require a primary key.",
            );
        }

        let where_clause = |row_idx: usize| -> Result<String, &'static str> {
            let row = grid
                .rows
                .get(row_idx)
                .ok_or("Original row is no longer present.")?;
            if let Some(expected_pk) = self.row_pk_snapshots.get(&row_idx) {
                let current_pk = capture_pk_snapshot(row_idx, grid, &pk_cols)
                    .ok_or("Original row primary key is no longer valid.")?;
                if &current_pk != expected_pk {
                    return Err(
                        "Loaded rows changed after staging edits; discard and re-apply to avoid updating the wrong row.",
                    );
                }
            }
            let mut parts = Vec::with_capacity(pk_cols.len());
            for &pk in &pk_cols {
                let raw_col = grid
                    .columns
                    .get(pk)
                    .ok_or("Primary key column is no longer present in the result set.")?;
                let col_name = db::identifier(raw_col);
                let meta = grid.column_meta.get(pk);
                let is_num = meta.is_some_and(|m| m.is_numeric);
                let is_bin = meta.is_some_and(|m| m.is_binary);
                let cell = row.get(pk);
                if matches!(cell, Some(db::Cell::Truncated(_))) {
                    return Err("Cannot match a truncated primary key value safely.");
                }
                if matches!(cell, None | Some(db::Cell::Null)) {
                    parts.push(format!("{col_name} IS NULL"));
                } else {
                    parts.push(format!(
                        "{col_name} = {}",
                        sql_literal_typed(cell, is_num, is_bin, no_backslash_escapes)
                    ));
                }
            }
            Ok(parts.join(" AND "))
        };

        let mut stmts = Vec::new();

        // 1. Deletes
        for &row_idx in &self.deleted_rows {
            let cond = where_clause(row_idx)?;
            stmts.push(db::TableEditStmt {
                sql: format!("DELETE FROM {table} WHERE {cond} LIMIT 1;"),
                expect_one_row: true,
            });
        }

        // 2. Updates grouped by row (skip deleted rows)
        let mut by_row: BTreeMap<usize, Vec<(usize, &Option<String>)>> = BTreeMap::new();
        for (&(row_idx, col_idx), val) in &self.updates {
            if !self.deleted_rows.contains(&row_idx) {
                by_row.entry(row_idx).or_default().push((col_idx, val));
            }
        }
        for (row_idx, mut cols) in by_row {
            cols.sort_by_key(|(c, _)| *c);
            let mut sets = Vec::with_capacity(cols.len());
            for (col_idx, val) in cols {
                let raw_col = grid
                    .columns
                    .get(col_idx)
                    .ok_or("Edited column is no longer present in the result set.")?;
                let col_name = db::identifier(raw_col);
                let meta = grid.column_meta.get(col_idx);
                let is_num = meta.is_some_and(|m| m.is_numeric);
                let is_bin = meta.is_some_and(|m| m.is_binary);
                let lit = match val {
                    None => "NULL".to_owned(),
                    Some(text) => sql_literal_typed(
                        Some(&db::Cell::Text(text.clone())),
                        is_num,
                        is_bin,
                        no_backslash_escapes,
                    ),
                };
                sets.push(format!("{col_name} = {lit}"));
            }
            let cond = where_clause(row_idx)?;
            stmts.push(db::TableEditStmt {
                sql: format!(
                    "UPDATE {table} SET {} WHERE {cond} LIMIT 1;",
                    sets.join(", ")
                ),
                expect_one_row: true,
            });
        }

        // 3. Inserts
        for new_row in &self.inserted_rows {
            let mut cols = Vec::new();
            let mut vals = Vec::new();
            for (col_idx, val) in new_row.iter().enumerate() {
                let Some(raw_col) = grid.columns.get(col_idx) else {
                    break;
                };
                if let Some(text) = val {
                    let meta = grid.column_meta.get(col_idx);
                    let is_num = meta.is_some_and(|m| m.is_numeric);
                    let is_bin = meta.is_some_and(|m| m.is_binary);
                    cols.push(db::identifier(raw_col));
                    vals.push(sql_literal_typed(
                        Some(&db::Cell::Text(text.clone())),
                        is_num,
                        is_bin,
                        no_backslash_escapes,
                    ));
                }
            }
            if cols.is_empty() {
                stmts.push(db::TableEditStmt {
                    sql: format!("INSERT INTO {table} () VALUES ();"),
                    expect_one_row: false,
                });
            } else {
                stmts.push(db::TableEditStmt {
                    sql: format!(
                        "INSERT INTO {table} ({}) VALUES ({});",
                        cols.join(", "),
                        vals.join(", ")
                    ),
                    expect_one_row: false,
                });
            }
        }

        if stmts.is_empty() {
            return Err("No pending changes.");
        }
        Ok(stmts)
    }

    #[cfg(test)]
    pub fn generate_sql(
        &self,
        object: &db::SchemaObject,
        grid: &db::Grid,
        no_backslash_escapes: bool,
    ) -> Result<String, &'static str> {
        let stmts = self.generate_statements(object, grid, no_backslash_escapes)?;
        let lines: Vec<&str> = stmts.iter().map(|s| s.sql.as_str()).collect();
        if lines.len() > 1 {
            Ok(format!("START TRANSACTION;\n{}\nCOMMIT;", lines.join("\n")))
        } else {
            Ok(lines[0].to_owned())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_grid() -> db::Grid {
        db::Grid {
            columns: vec!["id".into(), "name".into(), "qty".into()],
            column_meta: vec![
                db::ColumnMeta {
                    name: "id".into(),
                    is_numeric: true,
                    is_primary_key: true,
                    ..Default::default()
                },
                db::ColumnMeta {
                    name: "name".into(),
                    ..Default::default()
                },
                db::ColumnMeta {
                    name: "qty".into(),
                    is_numeric: true,
                    ..Default::default()
                },
            ],
            rows: vec![
                vec![
                    db::Cell::Text("1".into()),
                    db::Cell::Text("Alpha".into()),
                    db::Cell::Text("10".into()),
                ],
                vec![
                    db::Cell::Text("2".into()),
                    db::Cell::Text("Beta".into()),
                    db::Cell::Null,
                ],
            ],
            total_rows: 2,
            truncated_cells: false,
            more_rows: false,
        }
    }

    #[test]
    fn generates_safe_dml_statements_for_updates_deletes_and_inserts() {
        let grid = sample_grid();
        let object = db::SchemaObject {
            schema: "shop".into(),
            name: "items".into(),
            kind: db::ObjectKind::Table,
        };
        let mut edits = TableEdits::default();
        edits
            .stage_cell(0, 1, Some("O'Hara".into()), &grid)
            .unwrap();
        edits.stage_cell(0, 2, None, &grid).unwrap();
        edits.toggle_delete(1, &grid).unwrap();
        edits
            .inserted_rows
            .push(vec![None, Some("Gamma".into()), Some("5".into())]);
        let sql = edits.generate_sql(&object, &grid, false).unwrap();
        assert!(sql.starts_with("START TRANSACTION;"));
        assert!(sql.contains("DELETE FROM `shop`.`items` WHERE `id` = 2 LIMIT 1;"));
        assert!(sql.contains(
            "UPDATE `shop`.`items` SET `name` = 'O''Hara', `qty` = NULL WHERE `id` = 1 LIMIT 1;"
        ));
        assert!(sql.contains("INSERT INTO `shop`.`items` (`name`, `qty`) VALUES ('Gamma', 5);"));
        assert!(sql.ends_with("COMMIT;"));
    }

    #[test]
    fn rejects_truncated_binary_and_drifted_rows_and_formats_binary_pk() {
        let mut grid = sample_grid();
        grid.column_meta[0].is_numeric = false;
        grid.column_meta[0].is_binary = true;
        grid.rows[0][0] = db::Cell::Text("0xDEADBEEF".into());
        grid.rows[0][1] = db::Cell::Truncated("too long…".into());
        let object = db::SchemaObject {
            schema: "shop".into(),
            name: "items".into(),
            kind: db::ObjectKind::Table,
        };
        let mut edits = TableEdits::default();
        assert!(edits.stage_cell(0, 1, Some("x".into()), &grid).is_err());
        assert!(edits.stage_cell(0, 0, Some("0x00".into()), &grid).is_err());
        edits.stage_cell(0, 2, Some("99".into()), &grid).unwrap();
        let sql = edits.generate_sql(&object, &grid, false).unwrap();
        assert!(
            sql.contains("WHERE `id` = X'DEADBEEF' LIMIT 1;"),
            "binary PK must use hex literal: {sql}"
        );
        // Simulate grid refresh shuffling row 0 to a different PK.
        grid.rows[0][0] = db::Cell::Text("0xCAFEBABE".into());
        assert!(edits.generate_sql(&object, &grid, false).is_err());
    }
}
