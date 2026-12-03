use crate::db::{self, TableColumnDef, TableIndexDef, TableStructure};

#[derive(Clone, Debug)]
pub struct SchemaEditState {
    pub profile_id: String,
    pub schema: String,
    pub original_charset: String,
    pub original_collation: String,
    pub charset: String,
    pub collation: String,
}

impl SchemaEditState {
    pub fn from_meta(profile_id: String, meta: db::SchemaMeta) -> Self {
        Self {
            profile_id,
            schema: meta.name,
            original_charset: meta.charset.clone(),
            original_collation: meta.collation.clone(),
            charset: meta.charset,
            collation: meta.collation,
        }
    }

    pub fn generate_sql(&self) -> Option<String> {
        let cs = self.charset.trim();
        let col = self.collation.trim();
        if cs == self.original_charset && col == self.original_collation {
            return None;
        }
        let mut parts = Vec::new();
        if !cs.is_empty() {
            parts.push(format!("CHARACTER SET {cs}"));
        }
        if !col.is_empty() {
            parts.push(format!("COLLATE {col}"));
        }
        if parts.is_empty() {
            return None;
        }
        Some(format!(
            "ALTER DATABASE {} {};\n",
            db::identifier(&self.schema),
            parts.join(" ")
        ))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableEditTab {
    Columns,
    Indexes,
    Options,
    SqlPreview,
}

#[derive(Clone, Debug)]
pub struct ColumnDraft {
    pub original_name: Option<String>,
    pub orig: Option<TableColumnDef>,
    pub name: String,
    pub column_type: String,
    pub nullable: bool,
    pub has_default: bool,
    pub default_value: String,
    pub auto_increment: bool,
    pub comment: String,
    pub deleted: bool,
}

impl ColumnDraft {
    fn from_def(def: &TableColumnDef) -> Self {
        let has_default = def.default_value.is_some();
        let auto_increment = def.extra.to_ascii_lowercase().contains("auto_increment");
        Self {
            original_name: Some(def.name.clone()),
            orig: Some(def.clone()),
            name: def.name.clone(),
            column_type: def.column_type.clone(),
            nullable: def.nullable,
            has_default,
            default_value: def.default_value.clone().unwrap_or_default(),
            auto_increment,
            comment: def.comment.clone(),
            deleted: false,
        }
    }

    pub fn new_empty() -> Self {
        Self {
            original_name: None,
            orig: None,
            name: String::new(),
            column_type: "VARCHAR(255)".into(),
            nullable: true,
            has_default: false,
            default_value: String::new(),
            auto_increment: false,
            comment: String::new(),
            deleted: false,
        }
    }

    fn is_modified(&self) -> bool {
        let Some(orig) = &self.orig else {
            return true;
        };
        let orig_ai = orig.extra.to_ascii_lowercase().contains("auto_increment");
        let cur_def = self.has_default.then_some(self.default_value.as_str());
        self.name.trim() != orig.name
            || self.column_type.trim() != orig.column_type
            || self.nullable != orig.nullable
            || cur_def != orig.default_value.as_deref()
            || self.auto_increment != orig_ai
            || self.comment != orig.comment
    }

    fn is_generated(&self) -> bool {
        let Some(orig) = &self.orig else {
            return false;
        };
        let extra = orig.extra.to_ascii_lowercase();
        !orig.generation_expression.trim().is_empty()
            || extra.contains("virtual generated")
            || extra.contains("stored generated")
    }

    fn preserved_on_update(&self) -> Option<&str> {
        let orig = self.orig.as_ref()?;
        let lower = orig.extra.to_ascii_lowercase();
        let pos = lower.find("on update ")?;
        Some(orig.extra[pos..].trim())
    }

    fn default_is_expression(&self) -> bool {
        self.orig
            .as_ref()
            .is_some_and(|o| o.extra.to_ascii_lowercase().contains("default_generated"))
    }

    fn definition_clause(&self, table_collation: &str) -> Result<String, &'static str> {
        let name = self.name.trim();
        let ty = self.column_type.trim();
        if name.is_empty() || ty.is_empty() {
            return Err("Column name and data type are required.");
        }
        if self.is_generated() {
            return Err(
                "Generated columns cannot be modified safely in the visual editor; use ALTER TABLE in the SQL editor.",
            );
        }
        let mut s = String::new();
        s.push_str(ty);
        // Preserve explicit column-level charset/collation when it differs from the table default.
        if let Some(orig) = &self.orig
            && !orig.collation.is_empty()
            && orig.collation != table_collation
        {
            if !orig.charset.is_empty() {
                s.push_str(" CHARACTER SET ");
                s.push_str(&orig.charset);
            }
            s.push_str(" COLLATE ");
            s.push_str(&orig.collation);
        }
        s.push_str(if self.nullable { " NULL" } else { " NOT NULL" });
        if self.has_default {
            s.push_str(" DEFAULT ");
            s.push_str(&format_default_expr(
                &self.default_value,
                self.default_is_expression(),
            ));
        }
        if let Some(on_update) = self.preserved_on_update() {
            s.push(' ');
            s.push_str(on_update);
        }
        if self.auto_increment {
            s.push_str(" AUTO_INCREMENT");
        }
        if !self.comment.is_empty() {
            s.push_str(" COMMENT ");
            s.push_str(&sql_quote(&self.comment));
        }
        Ok(s)
    }
}

#[derive(Clone, Debug)]
pub struct IndexDraft {
    pub original_name: Option<String>,
    pub orig: Option<TableIndexDef>,
    pub name: String,
    pub unique: bool,
    pub columns_csv: String,
    pub deleted: bool,
}

impl IndexDraft {
    fn from_def(def: &TableIndexDef) -> Self {
        let cols: Vec<String> = def
            .columns
            .iter()
            .enumerate()
            .map(|(i, c)| match def.sub_parts.get(i).copied().flatten() {
                Some(len) => format!("{c}({len})"),
                None => c.clone(),
            })
            .collect();
        Self {
            original_name: Some(def.name.clone()),
            orig: Some(def.clone()),
            name: def.name.clone(),
            unique: def.unique,
            columns_csv: cols.join(", "),
            deleted: false,
        }
    }

    pub fn new_empty() -> Self {
        Self {
            original_name: None,
            orig: None,
            name: String::new(),
            unique: false,
            columns_csv: String::new(),
            deleted: false,
        }
    }

    fn parsed_column_specs(&self) -> Vec<(String, Option<u32>)> {
        self.columns_csv
            .split(',')
            .filter_map(|part| {
                let trimmed = part.trim();
                if trimmed.is_empty() {
                    return None;
                }
                if let Some(open) = trimmed.rfind('(')
                    && trimmed.ends_with(')')
                    && let Ok(len) = trimmed[open + 1..trimmed.len() - 1].trim().parse::<u32>()
                {
                    let name = trimmed[..open].trim().trim_matches('`').to_owned();
                    return (!name.is_empty()).then_some((name, Some(len)));
                }
                let name = trimmed.trim_matches('`').to_owned();
                (!name.is_empty()).then_some((name, None))
            })
            .collect()
    }

    fn is_modified(&self) -> bool {
        let Some(orig) = &self.orig else {
            return true;
        };
        let orig_specs: Vec<(String, Option<u32>)> = orig
            .columns
            .iter()
            .enumerate()
            .map(|(i, c)| (c.clone(), orig.sub_parts.get(i).copied().flatten()))
            .collect();
        self.name.trim() != orig.name
            || self.unique != orig.unique
            || self.parsed_column_specs() != orig_specs
    }
}

#[derive(Clone, Debug)]
pub struct TableEditState {
    pub profile_id: String,
    pub schema: String,
    pub original: TableStructure,
    pub name: String,
    pub engine: String,
    pub collation: String,
    pub comment: String,
    pub columns: Vec<ColumnDraft>,
    pub indexes: Vec<IndexDraft>,
    pub active_tab: TableEditTab,
}

impl TableEditState {
    pub fn from_structure(profile_id: String, structure: TableStructure) -> Self {
        let columns = structure
            .columns
            .iter()
            .map(ColumnDraft::from_def)
            .collect();
        let indexes = structure.indexes.iter().map(IndexDraft::from_def).collect();
        Self {
            profile_id,
            schema: structure.schema.clone(),
            name: structure.name.clone(),
            engine: structure.engine.clone(),
            collation: structure.collation.clone(),
            comment: structure.comment.clone(),
            original: structure,
            columns,
            indexes,
            active_tab: TableEditTab::Columns,
        }
    }

    pub fn generate_sql(&self) -> Result<String, &'static str> {
        let mut ops: Vec<String> = Vec::new();

        for col in &self.columns {
            if col.deleted {
                if let Some(orig_name) = &col.original_name {
                    ops.push(format!("DROP COLUMN {}", db::identifier(orig_name)));
                }
                continue;
            }
            if let Some(orig_name) = &col.original_name {
                if col.is_modified() {
                    let def = col.definition_clause(&self.original.collation)?;
                    let new_name = col.name.trim();
                    if new_name != orig_name {
                        ops.push(format!(
                            "CHANGE COLUMN {} {} {def}",
                            db::identifier(orig_name),
                            db::identifier(new_name),
                        ));
                    } else {
                        ops.push(format!("MODIFY COLUMN {} {def}", db::identifier(new_name)));
                    }
                }
            } else {
                let def = col.definition_clause(&self.original.collation)?;
                ops.push(format!(
                    "ADD COLUMN {} {def}",
                    db::identifier(col.name.trim())
                ));
            }
        }

        for idx in &self.indexes {
            let is_primary = idx
                .original_name
                .as_deref()
                .is_some_and(|n| n.eq_ignore_ascii_case("PRIMARY"));
            if idx.deleted {
                if let Some(orig_name) = &idx.original_name {
                    if is_primary {
                        ops.push("DROP PRIMARY KEY".into());
                    } else {
                        ops.push(format!("DROP INDEX {}", db::identifier(orig_name)));
                    }
                }
                continue;
            }
            if idx.original_name.is_some() && !idx.is_modified() {
                continue;
            }
            if idx.orig.as_ref().is_some_and(|o| o.has_expression) {
                return Err(
                    "Functional/expression indexes cannot be rebuilt safely in the visual editor; edit them via SQL.",
                );
            }
            let cols = idx.parsed_column_specs();
            if cols.is_empty() {
                return Err("Index columns cannot be empty.");
            }
            let col_sql: Vec<String> = cols
                .iter()
                .map(|(c, sub)| match sub {
                    Some(len) => format!("{}({len})", db::identifier(c)),
                    None => db::identifier(c),
                })
                .collect();
            if let Some(orig_name) = &idx.original_name {
                if is_primary {
                    ops.push("DROP PRIMARY KEY".into());
                } else {
                    ops.push(format!("DROP INDEX {}", db::identifier(orig_name)));
                }
            }
            let idx_name = idx.name.trim();
            if is_primary || idx_name.eq_ignore_ascii_case("PRIMARY") {
                ops.push(format!("ADD PRIMARY KEY ({})", col_sql.join(", ")));
            } else {
                if idx_name.is_empty() {
                    return Err("Index name is required.");
                }
                let orig_type = idx
                    .orig
                    .as_ref()
                    .map(|o| o.index_type.to_ascii_uppercase())
                    .unwrap_or_default();
                let kind = if orig_type == "FULLTEXT" {
                    "FULLTEXT INDEX"
                } else if orig_type == "SPATIAL" {
                    "SPATIAL INDEX"
                } else if idx.unique {
                    "UNIQUE INDEX"
                } else {
                    "INDEX"
                };
                ops.push(format!(
                    "ADD {kind} {} ({})",
                    db::identifier(idx_name),
                    col_sql.join(", ")
                ));
            }
        }

        let engine = self.engine.trim();
        if !engine.is_empty() && engine != self.original.engine {
            ops.push(format!("ENGINE = {engine}"));
        }
        let collation = self.collation.trim();
        if !collation.is_empty() && collation != self.original.collation {
            ops.push(format!("COLLATE = {collation}"));
        }
        if self.comment != self.original.comment {
            ops.push(format!("COMMENT = {}", sql_quote(&self.comment)));
        }
        let new_table = self.name.trim();
        if new_table.is_empty() {
            return Err("Table name cannot be empty.");
        }
        if new_table != self.original.name {
            ops.push(format!(
                "RENAME TO {}.{}",
                db::identifier(&self.schema),
                db::identifier(new_table)
            ));
        }

        if ops.is_empty() {
            return Ok(String::new());
        }
        Ok(format!(
            "ALTER TABLE {}.{}\n    {};\n",
            db::identifier(&self.schema),
            db::identifier(&self.original.name),
            ops.join(",\n    ")
        ))
    }
}

fn sql_quote(value: &str) -> String {
    format!("'{}'", value.replace('\\', "\\\\").replace('\'', "''"))
}

fn format_default_expr(raw: &str, default_generated: bool) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "''".into();
    }
    let upper = trimmed.to_ascii_uppercase();
    let is_ts_fn = (upper.starts_with("CURRENT_TIMESTAMP(") || upper.starts_with("NOW("))
        && upper.ends_with(')');
    if matches!(
        upper.as_str(),
        "NULL" | "CURRENT_TIMESTAMP" | "CURRENT_TIMESTAMP()" | "NOW()" | "TRUE" | "FALSE"
    ) || is_ts_fn
        || (trimmed.starts_with('(') && trimmed.ends_with(')'))
        || db::is_sql_decimal_literal(trimmed)
    {
        trimmed.to_owned()
    } else if default_generated {
        format!("({trimmed})")
    } else {
        sql_quote(trimmed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_alter_table_for_columns_indexes_and_options() {
        let orig = TableStructure {
            schema: "shop".into(),
            name: "users".into(),
            engine: "InnoDB".into(),
            collation: "utf8mb4_0900_ai_ci".into(),
            comment: "Old".into(),
            columns: vec![
                TableColumnDef {
                    name: "id".into(),
                    column_type: "bigint".into(),
                    nullable: false,
                    default_value: None,
                    extra: "auto_increment".into(),
                    comment: "Primary key".into(),
                    ..Default::default()
                },
                TableColumnDef {
                    name: "nick".into(),
                    column_type: "varchar(32)".into(),
                    nullable: true,
                    default_value: None,
                    extra: String::new(),
                    comment: String::new(),
                    ..Default::default()
                },
            ],
            indexes: vec![TableIndexDef {
                name: "idx_nick".into(),
                unique: false,
                columns: vec!["nick".into()],
                ..Default::default()
            }],
        };

        let mut state = TableEditState::from_structure("p1".into(), orig);
        assert_eq!(state.generate_sql().unwrap(), "");

        state.columns[1].name = "nickname".into();
        state.columns[1].column_type = "varchar(64)".into();
        state.columns[1].comment = "Display name".into();
        let mut added = ColumnDraft::new_empty();
        added.name = "created_at".into();
        added.column_type = "datetime".into();
        added.nullable = false;
        added.has_default = true;
        added.default_value = "CURRENT_TIMESTAMP".into();
        state.columns.push(added);

        state.indexes[0].deleted = true;
        let mut idx = IndexDraft::new_empty();
        idx.name = "uk_nickname".into();
        idx.unique = true;
        idx.columns_csv = "nickname".into();
        state.indexes.push(idx);
        state.comment = "Users table".into();

        let sql = state.generate_sql().unwrap();
        assert!(sql.contains("ALTER TABLE `shop`.`users`"));
        assert!(
            sql.contains("CHANGE COLUMN `nick` `nickname` varchar(64) NULL COMMENT 'Display name'")
        );
        assert!(
            sql.contains("ADD COLUMN `created_at` datetime NOT NULL DEFAULT CURRENT_TIMESTAMP")
        );
        assert!(sql.contains("DROP INDEX `idx_nick`"));
        assert!(sql.contains("ADD UNIQUE INDEX `uk_nickname` (`nickname`)"));
        assert!(sql.contains("COMMENT = 'Users table'"));
    }

    #[test]
    fn preserves_collation_on_update_prefix_indexes_and_blocks_generated_columns() {
        let orig = TableStructure {
            schema: "shop".into(),
            name: "articles".into(),
            engine: "InnoDB".into(),
            collation: "utf8mb4_0900_ai_ci".into(),
            comment: String::new(),
            columns: vec![
                TableColumnDef {
                    name: "id".into(),
                    column_type: "bigint".into(),
                    nullable: false,
                    default_value: None,
                    extra: "auto_increment".into(),
                    comment: String::new(),
                    ..Default::default()
                },
                TableColumnDef {
                    name: "updated_at".into(),
                    column_type: "datetime(3)".into(),
                    nullable: false,
                    default_value: Some("CURRENT_TIMESTAMP(3)".into()),
                    extra: "DEFAULT_GENERATED on update CURRENT_TIMESTAMP(3)".into(),
                    comment: String::new(),
                    ..Default::default()
                },
                TableColumnDef {
                    name: "slug".into(),
                    column_type: "varchar(128)".into(),
                    nullable: false,
                    default_value: None,
                    extra: String::new(),
                    comment: String::new(),
                    charset: "ascii".into(),
                    collation: "ascii_bin".into(),
                    generation_expression: String::new(),
                },
                TableColumnDef {
                    name: "full_label".into(),
                    column_type: "varchar(255)".into(),
                    nullable: true,
                    default_value: None,
                    extra: "VIRTUAL GENERATED".into(),
                    comment: String::new(),
                    charset: String::new(),
                    collation: String::new(),
                    generation_expression: "concat(`slug`,'-',`id`)".into(),
                },
            ],
            indexes: vec![
                TableIndexDef {
                    name: "ft_slug".into(),
                    unique: false,
                    columns: vec!["slug".into()],
                    sub_parts: vec![Some(32)],
                    index_type: "FULLTEXT".into(),
                    has_expression: false,
                },
                TableIndexDef {
                    name: "idx_expr".into(),
                    unique: false,
                    columns: vec![],
                    sub_parts: vec![],
                    index_type: "BTREE".into(),
                    has_expression: true,
                },
            ],
        };

        let mut state = TableEditState::from_structure("p1".into(), orig.clone());
        // Modify updated_at comment & slug type -> ON UPDATE, DEFAULT CURRENT_TIMESTAMP(3), and CHARACTER SET/COLLATE must be preserved
        state.columns[1].comment = "Last touched".into();
        state.columns[2].column_type = "varchar(255)".into();
        state.indexes[0].columns_csv = "slug(64)".into();
        let sql = state.generate_sql().unwrap();
        assert!(
            sql.contains("DEFAULT CURRENT_TIMESTAMP(3) on update CURRENT_TIMESTAMP(3)"),
            "{sql}"
        );
        assert!(
            sql.contains("CHARACTER SET ascii COLLATE ascii_bin"),
            "{sql}"
        );
        assert!(
            sql.contains("ADD FULLTEXT INDEX `ft_slug` (`slug`(64))"),
            "{sql}"
        );

        // Trying to modify a generated column visually must return an error
        let mut gen_state = TableEditState::from_structure("p1".into(), orig.clone());
        gen_state.columns[3].comment = "should fail".into();
        assert!(gen_state.generate_sql().is_err());

        // Trying to modify an expression index visually must return an error
        let mut expr_state = TableEditState::from_structure("p1".into(), orig);
        expr_state.indexes[1].name = "idx_expr_renamed".into();
        assert!(expr_state.generate_sql().is_err());
    }
}
