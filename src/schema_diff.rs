use crate::db::{
    self, ObjectKind, TableColumnDef, TableForeignKeyDef, TableIndexDef, TableStructure,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Default)]
pub struct TableSnapshot {
    pub structure: TableStructure,
    pub foreign_keys: Vec<TableForeignKeyDef>,
    pub create_sql: String,
}

#[derive(Clone, Debug)]
pub struct ObjectDdl {
    pub kind: ObjectKind,
    pub name: String,
    pub create_sql: String,
}

#[derive(Clone, Debug, Default)]
pub struct SchemaSnapshot {
    pub schema: String,
    pub tables: Vec<TableSnapshot>,
    pub objects: Vec<ObjectDdl>,
}

#[derive(Clone, Debug)]
pub struct DiffOptions {
    pub ignore_definer: bool,
    pub ignore_auto_increment: bool,
    pub ignore_table_comments: bool,
    pub include_drops: bool,
}

impl Default for DiffOptions {
    fn default() -> Self {
        Self {
            ignore_definer: true,
            ignore_auto_increment: true,
            ignore_table_comments: false,
            include_drops: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffKind {
    Added,
    Modified,
    Dropped,
}

#[derive(Clone, Debug)]
pub struct DiffItem {
    pub kind: ObjectKind,
    pub name: String,
    pub change: DiffKind,
    pub summary: String,
    pub source_ddl: String,
    pub target_ddl: String,
    pub migration_sql: String,
    pub selected: bool,
}

#[derive(Clone, Debug, Default)]
pub struct SchemaDiffReport {
    pub source_label: String,
    pub target_label: String,
    pub target_schema: String,
    pub items: Vec<DiffItem>,
}

impl SchemaDiffReport {
    pub fn combined_sql(&self) -> String {
        let mut parts = Vec::new();
        for item in &self.items {
            if item.selected && !item.migration_sql.trim().is_empty() {
                parts.push(item.migration_sql.trim().to_owned());
            }
        }
        if parts.is_empty() {
            String::new()
        } else if self.target_schema.is_empty() {
            format!("{}\n", parts.join("\n\n"))
        } else {
            format!(
                "USE {};\n\n{}\n",
                crate::db::identifier(&self.target_schema),
                parts.join("\n\n")
            )
        }
    }
}

fn normalize_ddl(raw: &str, opts: &DiffOptions) -> String {
    let mut s = raw.replace("\r\n", "\n");
    if opts.ignore_definer {
        // Strip `DEFINER=`...`@`...` ` segments commonly emitted by SHOW CREATE VIEW/PROCEDURE/TRIGGER/EVENT
        while let Some(pos) = s.find("DEFINER=") {
            let rest = &s[pos + 8..];
            let mut end_rel = 0usize;
            let mut in_tick = false;
            let mut seen_at = false;
            for (i, ch) in rest.char_indices() {
                if ch == '`' {
                    in_tick = !in_tick;
                    end_rel = i + 1;
                } else if !in_tick && ch == '@' {
                    seen_at = true;
                    end_rel = i + 1;
                } else if !in_tick && ch.is_whitespace() && seen_at {
                    end_rel = i + 1;
                    break;
                } else {
                    end_rel = i + ch.len_utf8();
                }
            }
            s.replace_range(pos..pos + 8 + end_rel, "");
        }
    }
    if opts.ignore_auto_increment {
        while let Some(pos) = s.find(" AUTO_INCREMENT=") {
            let rest = &s[pos + 16..];
            let digits = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
            s.replace_range(pos..pos + 16 + digits, "");
        }
    }
    s.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn sql_quote(s: &str) -> String {
    db::format_sql_string(s, false)
}

fn format_column_def(col: &TableColumnDef, table_collation: &str) -> String {
    let mut s = col.column_type.clone();
    if !col.collation.is_empty() && col.collation != table_collation {
        if !col.charset.is_empty() {
            s.push_str(" CHARACTER SET ");
            s.push_str(&col.charset);
        }
        s.push_str(" COLLATE ");
        s.push_str(&col.collation);
    }
    if !col.generation_expression.trim().is_empty() {
        let storage = if col.extra.to_ascii_lowercase().contains("stored") {
            "STORED"
        } else {
            "VIRTUAL"
        };
        s.push_str(&format!(
            " GENERATED ALWAYS AS ({}) {storage}",
            col.generation_expression.trim()
        ));
        if !col.nullable {
            s.push_str(" NOT NULL");
        }
        if !col.comment.is_empty() {
            s.push_str(" COMMENT ");
            s.push_str(&sql_quote(&col.comment));
        }
        return s;
    }
    s.push_str(if col.nullable { " NULL" } else { " NOT NULL" });
    if let Some(def) = &col.default_value {
        let lower_extra = col.extra.to_ascii_lowercase();
        let trimmed = def.trim();
        let upper = trimmed.to_ascii_uppercase();
        let is_expr = lower_extra.contains("default_generated")
            || upper == "CURRENT_TIMESTAMP"
            || upper.starts_with("CURRENT_TIMESTAMP(")
            || upper == "NULL";
        s.push_str(" DEFAULT ");
        if is_expr || db::is_sql_decimal_literal(trimmed) {
            s.push_str(trimmed);
        } else {
            s.push_str(&sql_quote(def));
        }
    }
    let lower_extra = col.extra.to_ascii_lowercase();
    if let Some(pos) = lower_extra.find("on update ") {
        s.push(' ');
        s.push_str(col.extra[pos..].trim());
    }
    if lower_extra.contains("auto_increment") {
        s.push_str(" AUTO_INCREMENT");
    }
    if !col.comment.is_empty() {
        s.push_str(" COMMENT ");
        s.push_str(&sql_quote(&col.comment));
    }
    s
}

fn format_index_add(idx: &TableIndexDef) -> String {
    let cols: Vec<String> = idx
        .columns
        .iter()
        .enumerate()
        .map(|(i, c)| match idx.sub_parts.get(i).copied().flatten() {
            Some(len) => format!("{}({len})", db::identifier(c)),
            None => db::identifier(c),
        })
        .collect();
    if idx.name.eq_ignore_ascii_case("PRIMARY") {
        format!("ADD PRIMARY KEY ({})", cols.join(", "))
    } else if idx.index_type.eq_ignore_ascii_case("FULLTEXT") {
        format!(
            "ADD FULLTEXT INDEX {} ({})",
            db::identifier(&idx.name),
            cols.join(", ")
        )
    } else if idx.index_type.eq_ignore_ascii_case("SPATIAL") {
        format!(
            "ADD SPATIAL INDEX {} ({})",
            db::identifier(&idx.name),
            cols.join(", ")
        )
    } else if idx.unique {
        format!(
            "ADD UNIQUE INDEX {} ({})",
            db::identifier(&idx.name),
            cols.join(", ")
        )
    } else {
        format!(
            "ADD INDEX {} ({})",
            db::identifier(&idx.name),
            cols.join(", ")
        )
    }
}

fn format_fk_add(fk: &TableForeignKeyDef) -> String {
    let cols = fk
        .columns
        .iter()
        .map(|c| db::identifier(c))
        .collect::<Vec<_>>()
        .join(", ");
    let ref_cols = fk
        .referenced_columns
        .iter()
        .map(|c| db::identifier(c))
        .collect::<Vec<_>>()
        .join(", ");
    let mut sql = format!(
        "ADD CONSTRAINT {} FOREIGN KEY ({cols}) REFERENCES {} ({ref_cols})",
        db::identifier(&fk.name),
        db::identifier(&fk.referenced_table)
    );
    if !fk.on_delete.is_empty() && !fk.on_delete.eq_ignore_ascii_case("RESTRICT") {
        sql.push_str(&format!(" ON DELETE {}", fk.on_delete));
    }
    if !fk.on_update.is_empty() && !fk.on_update.eq_ignore_ascii_case("RESTRICT") {
        sql.push_str(&format!(" ON UPDATE {}", fk.on_update));
    }
    sql
}

fn columns_equal(a: &TableColumnDef, b: &TableColumnDef, ignore_comments: bool) -> bool {
    a.column_type.eq_ignore_ascii_case(&b.column_type)
        && a.nullable == b.nullable
        && a.default_value == b.default_value
        && a.extra.eq_ignore_ascii_case(&b.extra)
        && a.charset.eq_ignore_ascii_case(&b.charset)
        && a.collation.eq_ignore_ascii_case(&b.collation)
        && a.generation_expression == b.generation_expression
        && (ignore_comments || a.comment == b.comment)
}

fn indexes_equal(a: &TableIndexDef, b: &TableIndexDef) -> bool {
    a.unique == b.unique
        && a.index_type.eq_ignore_ascii_case(&b.index_type)
        && a.columns.len() == b.columns.len()
        && a.columns
            .iter()
            .zip(&b.columns)
            .all(|(x, y)| x.eq_ignore_ascii_case(y))
        && a.sub_parts == b.sub_parts
}

fn fks_equal(a: &TableForeignKeyDef, b: &TableForeignKeyDef) -> bool {
    a.referenced_table.eq_ignore_ascii_case(&b.referenced_table)
        && a.columns.len() == b.columns.len()
        && a.columns
            .iter()
            .zip(&b.columns)
            .all(|(x, y)| x.eq_ignore_ascii_case(y))
        && a.referenced_columns
            .iter()
            .zip(&b.referenced_columns)
            .all(|(x, y)| x.eq_ignore_ascii_case(y))
        && a.on_delete.eq_ignore_ascii_case(&b.on_delete)
        && a.on_update.eq_ignore_ascii_case(&b.on_update)
}

fn diff_table(
    src: &TableSnapshot,
    tgt: &TableSnapshot,
    target_schema: &str,
    opts: &DiffOptions,
) -> Option<DiffItem> {
    let mut ops = Vec::new();
    let mut notes = Vec::new();

    let tgt_cols: BTreeMap<String, &TableColumnDef> = tgt
        .structure
        .columns
        .iter()
        .map(|c| (c.name.to_ascii_lowercase(), c))
        .collect();
    let src_cols: BTreeMap<String, &TableColumnDef> = src
        .structure
        .columns
        .iter()
        .map(|c| (c.name.to_ascii_lowercase(), c))
        .collect();

    // Drop FKs that changed or disappeared first
    let tgt_fks: BTreeMap<String, &TableForeignKeyDef> = tgt
        .foreign_keys
        .iter()
        .map(|f| (f.name.to_ascii_lowercase(), f))
        .collect();
    let src_fks: BTreeMap<String, &TableForeignKeyDef> = src
        .foreign_keys
        .iter()
        .map(|f| (f.name.to_ascii_lowercase(), f))
        .collect();
    for (k, tfk) in &tgt_fks {
        match src_fks.get(k) {
            None if opts.include_drops => {
                ops.push(format!("DROP FOREIGN KEY {}", db::identifier(&tfk.name)));
                notes.push(format!("-FK {}", tfk.name));
            }
            Some(sfk) if !fks_equal(sfk, tfk) => {
                ops.push(format!("DROP FOREIGN KEY {}", db::identifier(&tfk.name)));
            }
            _ => {}
        }
    }

    // Columns: add / modify
    let mut prev_col: Option<&str> = None;
    for scol in &src.structure.columns {
        let key = scol.name.to_ascii_lowercase();
        match tgt_cols.get(&key) {
            None => {
                let pos = prev_col.map_or_else(
                    || " FIRST".to_owned(),
                    |p| format!(" AFTER {}", db::identifier(p)),
                );
                ops.push(format!(
                    "ADD COLUMN {} {}{pos}",
                    db::identifier(&scol.name),
                    format_column_def(scol, &src.structure.collation)
                ));
                notes.push(format!("+col {}", scol.name));
            }
            Some(tcol) if !columns_equal(scol, tcol, opts.ignore_table_comments) => {
                ops.push(format!(
                    "MODIFY COLUMN {} {}",
                    db::identifier(&scol.name),
                    format_column_def(scol, &src.structure.collation)
                ));
                notes.push(format!("~col {}", scol.name));
            }
            _ => {}
        }
        prev_col = Some(&scol.name);
    }
    if opts.include_drops {
        for tcol in &tgt.structure.columns {
            if !src_cols.contains_key(&tcol.name.to_ascii_lowercase()) {
                ops.push(format!("DROP COLUMN {}", db::identifier(&tcol.name)));
                notes.push(format!("-col {}", tcol.name));
            }
        }
    }

    // Indexes
    let tgt_idx: BTreeMap<String, &TableIndexDef> = tgt
        .structure
        .indexes
        .iter()
        .map(|i| (i.name.to_ascii_lowercase(), i))
        .collect();
    let src_idx: BTreeMap<String, &TableIndexDef> = src
        .structure
        .indexes
        .iter()
        .map(|i| (i.name.to_ascii_lowercase(), i))
        .collect();

    for (k, tidx) in &tgt_idx {
        let should_drop = match src_idx.get(k) {
            None => opts.include_drops,
            Some(sidx) => !indexes_equal(sidx, tidx),
        };
        if should_drop {
            if tidx.name.eq_ignore_ascii_case("PRIMARY") {
                ops.push("DROP PRIMARY KEY".into());
            } else {
                ops.push(format!("DROP INDEX {}", db::identifier(&tidx.name)));
            }
            if !src_idx.contains_key(k) {
                notes.push(format!("-idx {}", tidx.name));
            }
        }
    }
    for (k, sidx) in &src_idx {
        if sidx.has_expression {
            continue;
        }
        let need_add = match tgt_idx.get(k) {
            None => {
                notes.push(format!("+idx {}", sidx.name));
                true
            }
            Some(tidx) if !indexes_equal(sidx, tidx) => {
                notes.push(format!("~idx {}", sidx.name));
                true
            }
            _ => false,
        };
        if need_add {
            ops.push(format_index_add(sidx));
        }
    }

    // Foreign keys: add new or modified
    for (k, sfk) in &src_fks {
        let need_add = match tgt_fks.get(k) {
            None => {
                notes.push(format!("+FK {}", sfk.name));
                true
            }
            Some(tfk) if !fks_equal(sfk, tfk) => {
                notes.push(format!("~FK {}", sfk.name));
                true
            }
            _ => false,
        };
        if need_add {
            ops.push(format_fk_add(sfk));
        }
    }

    // Table options
    if !src.structure.engine.is_empty()
        && !src
            .structure
            .engine
            .eq_ignore_ascii_case(&tgt.structure.engine)
    {
        ops.push(format!("ENGINE = {}", src.structure.engine));
        notes.push(format!("~engine {}", src.structure.engine));
    }
    if !opts.ignore_table_comments && src.structure.comment != tgt.structure.comment {
        ops.push(format!("COMMENT = {}", sql_quote(&src.structure.comment)));
        notes.push("~comment".into());
    }

    if ops.is_empty() {
        return None;
    }

    let qualified = format!(
        "{}.{}",
        db::identifier(target_schema),
        db::identifier(&src.structure.name)
    );
    let migration_sql = format!("ALTER TABLE {qualified}\n    {};", ops.join(",\n    "));
    Some(DiffItem {
        kind: ObjectKind::Table,
        name: src.structure.name.clone(),
        change: DiffKind::Modified,
        summary: notes.join(", "),
        source_ddl: src.create_sql.clone(),
        target_ddl: tgt.create_sql.clone(),
        migration_sql,
        selected: true,
    })
}

pub fn diff_schemas(
    source: &SchemaSnapshot,
    target: &SchemaSnapshot,
    source_label: String,
    target_label: String,
    opts: &DiffOptions,
) -> SchemaDiffReport {
    let target_schema = target.schema.clone();
    let mut items = Vec::new();

    // 1. Tables
    let src_tables: BTreeMap<String, &TableSnapshot> = source
        .tables
        .iter()
        .map(|t| (t.structure.name.to_ascii_lowercase(), t))
        .collect();
    let tgt_tables: BTreeMap<String, &TableSnapshot> = target
        .tables
        .iter()
        .map(|t| (t.structure.name.to_ascii_lowercase(), t))
        .collect();
    let all_table_keys: BTreeSet<String> = src_tables
        .keys()
        .chain(tgt_tables.keys())
        .cloned()
        .collect();

    for key in all_table_keys {
        match (src_tables.get(&key), tgt_tables.get(&key)) {
            (Some(src), None) => {
                let mut ddl = src.create_sql.trim().to_owned();
                if !ddl.ends_with(';') {
                    ddl.push(';');
                }
                items.push(DiffItem {
                    kind: ObjectKind::Table,
                    name: src.structure.name.clone(),
                    change: DiffKind::Added,
                    summary: format!("New table ({} cols)", src.structure.columns.len()),
                    source_ddl: src.create_sql.clone(),
                    target_ddl: String::new(),
                    migration_sql: format!("USE {};\n{ddl}", db::identifier(&target_schema)),
                    selected: true,
                });
            }
            (None, Some(tgt)) => {
                let migration_sql = format!(
                    "DROP TABLE IF EXISTS {}.{};",
                    db::identifier(&target_schema),
                    db::identifier(&tgt.structure.name)
                );
                items.push(DiffItem {
                    kind: ObjectKind::Table,
                    name: tgt.structure.name.clone(),
                    change: DiffKind::Dropped,
                    summary: "Exists only in target".into(),
                    source_ddl: String::new(),
                    target_ddl: tgt.create_sql.clone(),
                    migration_sql,
                    selected: opts.include_drops,
                });
            }
            (Some(src), Some(tgt)) => {
                if let Some(item) = diff_table(src, tgt, &target_schema, opts) {
                    items.push(item);
                }
            }
            (None, None) => {}
        }
    }

    // 2. Views, Procedures, Functions, Triggers, Events
    let src_objs: BTreeMap<(ObjectKind, String), &ObjectDdl> = source
        .objects
        .iter()
        .map(|o| ((o.kind, o.name.to_ascii_lowercase()), o))
        .collect();
    let tgt_objs: BTreeMap<(ObjectKind, String), &ObjectDdl> = target
        .objects
        .iter()
        .map(|o| ((o.kind, o.name.to_ascii_lowercase()), o))
        .collect();
    let all_obj_keys: BTreeSet<(ObjectKind, String)> =
        src_objs.keys().chain(tgt_objs.keys()).cloned().collect();

    for key in all_obj_keys {
        match (src_objs.get(&key), tgt_objs.get(&key)) {
            (Some(src), None) => {
                let obj = db::SchemaObject {
                    schema: target_schema.clone(),
                    name: src.name.clone(),
                    kind: src.kind,
                };
                items.push(DiffItem {
                    kind: src.kind,
                    name: src.name.clone(),
                    change: DiffKind::Added,
                    summary: format!("New {}", src.kind.keyword().to_ascii_lowercase()),
                    source_ddl: src.create_sql.clone(),
                    target_ddl: String::new(),
                    migration_sql: db::build_edit_object_sql(&obj, &src.create_sql),
                    selected: true,
                });
            }
            (None, Some(tgt)) => {
                items.push(DiffItem {
                    kind: tgt.kind,
                    name: tgt.name.clone(),
                    change: DiffKind::Dropped,
                    summary: "Exists only in target".into(),
                    source_ddl: String::new(),
                    target_ddl: tgt.create_sql.clone(),
                    migration_sql: format!(
                        "DROP {} IF EXISTS {}.{};",
                        tgt.kind.keyword(),
                        db::identifier(&target_schema),
                        db::identifier(&tgt.name)
                    ),
                    selected: opts.include_drops,
                });
            }
            (Some(src), Some(tgt)) => {
                if normalize_ddl(&src.create_sql, opts) != normalize_ddl(&tgt.create_sql, opts) {
                    let obj = db::SchemaObject {
                        schema: target_schema.clone(),
                        name: src.name.clone(),
                        kind: src.kind,
                    };
                    items.push(DiffItem {
                        kind: src.kind,
                        name: src.name.clone(),
                        change: DiffKind::Modified,
                        summary: "Definition differs".into(),
                        source_ddl: src.create_sql.clone(),
                        target_ddl: tgt.create_sql.clone(),
                        migration_sql: db::build_edit_object_sql(&obj, &src.create_sql),
                        selected: true,
                    });
                }
            }
            (None, None) => {}
        }
    }

    SchemaDiffReport {
        source_label,
        target_label,
        target_schema,
        items,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diffs_tables_columns_indexes_and_views_into_migration_sql() {
        let src = SchemaSnapshot {
            schema: "dev_db".into(),
            tables: vec![
                TableSnapshot {
                    structure: TableStructure {
                        schema: "dev_db".into(),
                        name: "users".into(),
                        engine: "InnoDB".into(),
                        collation: "utf8mb4_0900_ai_ci".into(),
                        comment: "Users".into(),
                        columns: vec![
                            TableColumnDef {
                                name: "id".into(),
                                column_type: "bigint".into(),
                                nullable: false,
                                extra: "auto_increment".into(),
                                ..Default::default()
                            },
                            TableColumnDef {
                                name: "email".into(),
                                column_type: "varchar(255)".into(),
                                nullable: false,
                                ..Default::default()
                            },
                        ],
                        indexes: vec![TableIndexDef {
                            name: "uk_email".into(),
                            unique: true,
                            columns: vec!["email".into()],
                            sub_parts: vec![None],
                            index_type: "BTREE".into(),
                            has_expression: false,
                        }],
                    },
                    foreign_keys: vec![],
                    create_sql: "CREATE TABLE `users` (`id` bigint AUTO_INCREMENT, `email` varchar(255) NOT NULL)".into(),
                },
                TableSnapshot {
                    structure: TableStructure {
                        schema: "dev_db".into(),
                        name: "audit_log".into(),
                        ..Default::default()
                    },
                    foreign_keys: vec![],
                    create_sql: "CREATE TABLE `audit_log` (`id` int PRIMARY KEY)".into(),
                },
            ],
            objects: vec![ObjectDdl {
                kind: ObjectKind::View,
                name: "v_active".into(),
                create_sql: "CREATE DEFINER=`dev`@`%` VIEW `v_active` AS SELECT 1".into(),
            }],
        };

        let tgt = SchemaSnapshot {
            schema: "prod_db".into(),
            tables: vec![TableSnapshot {
                structure: TableStructure {
                    schema: "prod_db".into(),
                    name: "users".into(),
                    engine: "InnoDB".into(),
                    collation: "utf8mb4_0900_ai_ci".into(),
                    comment: "Users".into(),
                    columns: vec![TableColumnDef {
                        name: "id".into(),
                        column_type: "bigint".into(),
                        nullable: false,
                        extra: "auto_increment".into(),
                        ..Default::default()
                    }],
                    indexes: vec![],
                },
                foreign_keys: vec![],
                create_sql: "CREATE TABLE `users` (`id` bigint AUTO_INCREMENT)".into(),
            }],
            objects: vec![ObjectDdl {
                kind: ObjectKind::View,
                name: "v_active".into(),
                create_sql: "CREATE DEFINER=`prod`@`%` VIEW `v_active` AS SELECT 1".into(),
            }],
        };

        let report = diff_schemas(
            &src,
            &tgt,
            "Dev".into(),
            "Prod".into(),
            &DiffOptions::default(),
        );
        // DEFINER-only difference in v_active must be ignored
        assert_eq!(report.items.len(), 2);
        let sql = report.combined_sql();
        assert!(sql.contains("CREATE TABLE `audit_log`"), "{sql}");
        assert!(sql.contains("ALTER TABLE `prod_db`.`users`"), "{sql}");
        assert!(
            sql.contains("ADD COLUMN `email` varchar(255) NOT NULL AFTER `id`"),
            "{sql}"
        );
        assert!(
            sql.contains("ADD UNIQUE INDEX `uk_email` (`email`)"),
            "{sql}"
        );
    }
}
