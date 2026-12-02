use super::grid::sql_literal;
use crate::db;
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Clone, Debug, Default)]
pub(super) struct TableEdits {
    pub updates: HashMap<(usize, usize), Option<String>>,
    pub deleted_rows: BTreeSet<usize>,
    pub inserted_rows: Vec<Vec<Option<String>>>,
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
    }

    pub fn stage_cell(&mut self, row: usize, col: usize, value: Option<String>, grid: &db::Grid) {
        let same_as_original =
            grid.rows
                .get(row)
                .and_then(|r| r.get(col))
                .is_some_and(|orig| match (orig, &value) {
                    (db::Cell::Null, None) => true,
                    (db::Cell::Text(t), Some(v)) => t == v,
                    _ => false,
                });
        if same_as_original {
            self.updates.remove(&(row, col));
        } else {
            self.updates.insert((row, col), value);
        }
    }

    pub fn toggle_delete(&mut self, row: usize) {
        if !self.deleted_rows.remove(&row) {
            self.deleted_rows.insert(row);
        }
    }

    pub fn primary_key_cols(grid: &db::Grid) -> Vec<usize> {
        grid.column_meta
            .iter()
            .enumerate()
            .filter(|(_, meta)| meta.is_primary_key)
            .map(|(idx, _)| idx)
            .collect()
    }

    pub fn generate_sql(
        &self,
        object: &db::SchemaObject,
        grid: &db::Grid,
    ) -> Result<String, &'static str> {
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
            let mut parts = Vec::with_capacity(pk_cols.len());
            for &pk in &pk_cols {
                let col_name = db::identifier(&grid.columns[pk]);
                let is_num = grid.column_meta.get(pk).is_some_and(|m| m.is_numeric);
                let cell = row.get(pk);
                if matches!(cell, None | Some(db::Cell::Null)) {
                    parts.push(format!("{col_name} IS NULL"));
                } else {
                    parts.push(format!("{col_name} = {}", sql_literal(cell, is_num)));
                }
            }
            Ok(parts.join(" AND "))
        };

        let mut stmts = Vec::new();

        // 1. Deletes
        for &row_idx in &self.deleted_rows {
            let cond = where_clause(row_idx)?;
            stmts.push(format!("DELETE FROM {table} WHERE {cond} LIMIT 1;"));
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
                let col_name = db::identifier(&grid.columns[col_idx]);
                let is_num = grid.column_meta.get(col_idx).is_some_and(|m| m.is_numeric);
                let lit = match val {
                    None => "NULL".to_owned(),
                    Some(text) => sql_literal(Some(&db::Cell::Text(text.clone())), is_num),
                };
                sets.push(format!("{col_name} = {lit}"));
            }
            let cond = where_clause(row_idx)?;
            stmts.push(format!(
                "UPDATE {table} SET {} WHERE {cond} LIMIT 1;",
                sets.join(", ")
            ));
        }

        // 3. Inserts
        for new_row in &self.inserted_rows {
            let mut cols = Vec::new();
            let mut vals = Vec::new();
            for (col_idx, val) in new_row.iter().enumerate() {
                if col_idx >= grid.columns.len() {
                    break;
                }
                if let Some(text) = val {
                    let is_num = grid.column_meta.get(col_idx).is_some_and(|m| m.is_numeric);
                    cols.push(db::identifier(&grid.columns[col_idx]));
                    vals.push(sql_literal(Some(&db::Cell::Text(text.clone())), is_num));
                }
            }
            if cols.is_empty() {
                stmts.push(format!("INSERT INTO {table} () VALUES ();"));
            } else {
                stmts.push(format!(
                    "INSERT INTO {table} ({}) VALUES ({});",
                    cols.join(", "),
                    vals.join(", ")
                ));
            }
        }

        if stmts.is_empty() {
            return Err("No pending changes.");
        }
        if stmts.len() > 1 {
            Ok(format!("START TRANSACTION;\n{}\nCOMMIT;", stmts.join("\n")))
        } else {
            Ok(stmts.pop().unwrap())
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
        edits.stage_cell(0, 1, Some("O'Hara".into()), &grid);
        edits.stage_cell(0, 2, None, &grid);
        edits.toggle_delete(1);
        edits
            .inserted_rows
            .push(vec![None, Some("Gamma".into()), Some("5".into())]);
        let sql = edits.generate_sql(&object, &grid).unwrap();
        assert!(sql.starts_with("START TRANSACTION;"));
        assert!(sql.contains("DELETE FROM `shop`.`items` WHERE `id` = 2 LIMIT 1;"));
        assert!(sql.contains(
            "UPDATE `shop`.`items` SET `name` = 'O''Hara', `qty` = NULL WHERE `id` = 1 LIMIT 1;"
        ));
        assert!(sql.contains("INSERT INTO `shop`.`items` (`name`, `qty`) VALUES ('Gamma', 5);"));
        assert!(sql.ends_with("COMMIT;"));
    }
}
