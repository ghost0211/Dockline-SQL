use crate::{backup::format_dump_value, db};
use mysql::{Conn, Value, prelude::Queryable};
use std::{
    collections::{BTreeMap, HashSet},
    fmt::Write as _,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

// ============================================================================
// #4 Global Object & Data Search
// ============================================================================

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SearchScope {
    Objects,
    Data,
    #[default]
    Both,
}

impl SearchScope {
    pub const ALL: [Self; 3] = [Self::Both, Self::Objects, Self::Data];

    pub fn label(self) -> &'static str {
        match self {
            Self::Both => "Objects & data",
            Self::Objects => "Objects & definitions",
            Self::Data => "Table data values",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SearchHitKind {
    Table,
    Column,
    View,
    Procedure,
    Function,
    Trigger,
    Event,
    DataRow,
}

impl SearchHitKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Table => "Table",
            Self::Column => "Column",
            Self::View => "View",
            Self::Procedure => "Procedure",
            Self::Function => "Function",
            Self::Trigger => "Trigger",
            Self::Event => "Event",
            Self::DataRow => "Data",
        }
    }

    pub fn to_object_kind(self) -> Option<db::ObjectKind> {
        match self {
            Self::Table | Self::Column | Self::DataRow => Some(db::ObjectKind::Table),
            Self::View => Some(db::ObjectKind::View),
            Self::Procedure => Some(db::ObjectKind::Procedure),
            Self::Function => Some(db::ObjectKind::Function),
            Self::Trigger => Some(db::ObjectKind::Trigger),
            Self::Event => Some(db::ObjectKind::Event),
        }
    }
}

#[derive(Clone, Debug)]
pub struct SearchRequest {
    pub keyword: String,
    pub schema_filter: Option<String>,
    pub scope: SearchScope,
    pub case_sensitive: bool,
    pub max_hits_per_table: usize,
    pub max_total_hits: usize,
}

impl Default for SearchRequest {
    fn default() -> Self {
        Self {
            keyword: String::new(),
            schema_filter: None,
            scope: SearchScope::Both,
            case_sensitive: false,
            max_hits_per_table: 20,
            max_total_hits: 500,
        }
    }
}

#[derive(Clone, Debug)]
pub struct SearchHit {
    pub kind: SearchHitKind,
    pub schema: String,
    pub object_name: String,
    pub column_name: Option<String>,
    pub match_preview: String,
    pub row_filter_sql: Option<String>,
}

#[derive(Clone, Debug)]
pub enum SearchProgress {
    Scanning {
        target: String,
        completed: usize,
        total: usize,
    },
    Hit(SearchHit),
    Done {
        scanned: usize,
        total_hits: usize,
        cancelled: bool,
    },
    Error(String),
}

pub fn escape_like_pattern(keyword: &str) -> String {
    let mut out = String::with_capacity(keyword.len() + 4);
    for ch in keyword.chars() {
        match ch {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            other => out.push(other),
        }
    }
    out
}

pub fn make_match_snippet(haystack: &str, keyword: &str, case_sensitive: bool) -> String {
    let clean: String = haystack
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .collect();
    let pos = if case_sensitive {
        clean.find(keyword)
    } else {
        let lower_h = clean.to_lowercase();
        let lower_k = keyword.to_lowercase();
        lower_h.find(&lower_k).map(|byte_idx| {
            // Map char offset safely between lowercased and original string.
            let char_idx = lower_h[..byte_idx].chars().count();
            clean.char_indices().nth(char_idx).map_or(0, |(b, _)| b)
        })
    };
    let Some(byte_pos) = pos else {
        return clean.chars().take(120).collect();
    };
    let char_pos = clean[..byte_pos].chars().count();
    let total_chars = clean.chars().count();
    let start_char = char_pos.saturating_sub(36);
    let end_char = (char_pos + keyword.chars().count() + 64).min(total_chars);
    let mut snippet: String = clean
        .chars()
        .skip(start_char)
        .take(end_char - start_char)
        .collect();
    if start_char > 0 {
        snippet.insert(0, '…');
    }
    if end_char < total_chars {
        snippet.push('…');
    }
    snippet
}

fn contains_kw(haystack: &str, keyword: &str, case_sensitive: bool) -> bool {
    if case_sensitive {
        haystack.contains(keyword)
    } else {
        haystack.to_lowercase().contains(&keyword.to_lowercase())
    }
}

pub fn run_global_search(
    conn: &mut Conn,
    req: &SearchRequest,
    cancel: &Arc<AtomicBool>,
    mut report: impl FnMut(SearchProgress),
) {
    let keyword = req.keyword.trim();
    if keyword.is_empty() {
        report(SearchProgress::Done {
            scanned: 0,
            total_hits: 0,
            cancelled: false,
        });
        return;
    }

    let like_pat = format!("%{}%", escape_like_pattern(keyword));
    let max_total = req.max_total_hits.clamp(10, 5_000);
    let max_per_table = req.max_hits_per_table.clamp(1, 200);
    let mut total_hits = 0usize;
    let mut scanned = 0usize;

    let schema_clause = |col: &str| -> String {
        match &req.schema_filter {
            Some(sc) if !sc.trim().is_empty() => {
                format!("{col} = {}", db::format_sql_string(sc, false))
            }
            _ => {
                format!("{col} NOT IN ('information_schema', 'mysql', 'performance_schema', 'sys')")
            }
        }
    };

    let push_hit =
        |hit: SearchHit, total_hits: &mut usize, report: &mut dyn FnMut(SearchProgress)| -> bool {
            if *total_hits >= max_total {
                return false;
            }
            *total_hits += 1;
            report(SearchProgress::Hit(hit));
            *total_hits < max_total
        };

    if matches!(req.scope, SearchScope::Objects | SearchScope::Both) {
        // 1. Tables & comments
        if !cancel.load(Ordering::Relaxed) && total_hits < max_total {
            report(SearchProgress::Scanning {
                target: "INFORMATION_SCHEMA.TABLES".into(),
                completed: scanned,
                total: 6,
            });
            let sql = format!(
                "SELECT TABLE_SCHEMA, TABLE_NAME, COALESCE(TABLE_COMMENT, '') \
                 FROM INFORMATION_SCHEMA.TABLES \
                 WHERE TABLE_TYPE = 'BASE TABLE' AND {} \
                   AND (TABLE_NAME LIKE ? ESCAPE '\\\\' OR TABLE_COMMENT LIKE ? ESCAPE '\\\\') \
                 LIMIT 500",
                schema_clause("TABLE_SCHEMA")
            );
            if let Ok(rows) =
                conn.exec::<(String, String, String), _, _>(sql, (&like_pat, &like_pat))
            {
                for (sc, tb, comment) in rows {
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    if req.case_sensitive
                        && !contains_kw(&tb, keyword, true)
                        && !contains_kw(&comment, keyword, true)
                    {
                        continue;
                    }
                    let preview = if !comment.is_empty()
                        && contains_kw(&comment, keyword, req.case_sensitive)
                    {
                        make_match_snippet(&comment, keyword, req.case_sensitive)
                    } else {
                        format!("{sc}.{tb}")
                    };
                    if !push_hit(
                        SearchHit {
                            kind: SearchHitKind::Table,
                            schema: sc,
                            object_name: tb,
                            column_name: None,
                            match_preview: preview,
                            row_filter_sql: None,
                        },
                        &mut total_hits,
                        &mut report,
                    ) {
                        break;
                    }
                }
            }
            scanned += 1;
        }

        // 2. Columns & comments
        if !cancel.load(Ordering::Relaxed) && total_hits < max_total {
            report(SearchProgress::Scanning {
                target: "INFORMATION_SCHEMA.COLUMNS".into(),
                completed: scanned,
                total: 6,
            });
            let sql = format!(
                "SELECT TABLE_SCHEMA, TABLE_NAME, COLUMN_NAME, COLUMN_TYPE, COALESCE(COLUMN_COMMENT, '') \
                 FROM INFORMATION_SCHEMA.COLUMNS \
                 WHERE {} AND (COLUMN_NAME LIKE ? ESCAPE '\\\\' OR COLUMN_COMMENT LIKE ? ESCAPE '\\\\') \
                 LIMIT 500",
                schema_clause("TABLE_SCHEMA")
            );
            if let Ok(rows) = conn
                .exec::<(String, String, String, String, String), _, _>(sql, (&like_pat, &like_pat))
            {
                for (sc, tb, col, ctype, comment) in rows {
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    if req.case_sensitive
                        && !contains_kw(&col, keyword, true)
                        && !contains_kw(&comment, keyword, true)
                    {
                        continue;
                    }
                    let preview = if comment.is_empty() {
                        format!("{col} ({ctype})")
                    } else {
                        format!(
                            "{col} ({ctype}) · {}",
                            make_match_snippet(&comment, keyword, req.case_sensitive)
                        )
                    };
                    if !push_hit(
                        SearchHit {
                            kind: SearchHitKind::Column,
                            schema: sc,
                            object_name: tb,
                            column_name: Some(col),
                            match_preview: preview,
                            row_filter_sql: None,
                        },
                        &mut total_hits,
                        &mut report,
                    ) {
                        break;
                    }
                }
            }
            scanned += 1;
        }

        // 3. Views & definitions
        if !cancel.load(Ordering::Relaxed) && total_hits < max_total {
            report(SearchProgress::Scanning {
                target: "INFORMATION_SCHEMA.VIEWS".into(),
                completed: scanned,
                total: 6,
            });
            let sql = format!(
                "SELECT TABLE_SCHEMA, TABLE_NAME, COALESCE(VIEW_DEFINITION, '') \
                 FROM INFORMATION_SCHEMA.VIEWS \
                 WHERE {} AND (TABLE_NAME LIKE ? ESCAPE '\\\\' OR VIEW_DEFINITION LIKE ? ESCAPE '\\\\') \
                 LIMIT 300",
                schema_clause("TABLE_SCHEMA")
            );
            if let Ok(rows) =
                conn.exec::<(String, String, String), _, _>(sql, (&like_pat, &like_pat))
            {
                for (sc, name, def) in rows {
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    if req.case_sensitive
                        && !contains_kw(&name, keyword, true)
                        && !contains_kw(&def, keyword, true)
                    {
                        continue;
                    }
                    let preview = if contains_kw(&def, keyword, req.case_sensitive) {
                        make_match_snippet(&def, keyword, req.case_sensitive)
                    } else {
                        format!("VIEW {sc}.{name}")
                    };
                    if !push_hit(
                        SearchHit {
                            kind: SearchHitKind::View,
                            schema: sc,
                            object_name: name,
                            column_name: None,
                            match_preview: preview,
                            row_filter_sql: None,
                        },
                        &mut total_hits,
                        &mut report,
                    ) {
                        break;
                    }
                }
            }
            scanned += 1;
        }

        // 4. Routines (Procedures & Functions)
        if !cancel.load(Ordering::Relaxed) && total_hits < max_total {
            report(SearchProgress::Scanning {
                target: "INFORMATION_SCHEMA.ROUTINES".into(),
                completed: scanned,
                total: 6,
            });
            let sql = format!(
                "SELECT ROUTINE_SCHEMA, ROUTINE_NAME, ROUTINE_TYPE, COALESCE(ROUTINE_DEFINITION, '') \
                 FROM INFORMATION_SCHEMA.ROUTINES \
                 WHERE {} AND (ROUTINE_NAME LIKE ? ESCAPE '\\\\' OR ROUTINE_DEFINITION LIKE ? ESCAPE '\\\\') \
                 LIMIT 300",
                schema_clause("ROUTINE_SCHEMA")
            );
            if let Ok(rows) =
                conn.exec::<(String, String, String, String), _, _>(sql, (&like_pat, &like_pat))
            {
                for (sc, name, rtype, def) in rows {
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    if req.case_sensitive
                        && !contains_kw(&name, keyword, true)
                        && !contains_kw(&def, keyword, true)
                    {
                        continue;
                    }
                    let kind = if rtype.eq_ignore_ascii_case("FUNCTION") {
                        SearchHitKind::Function
                    } else {
                        SearchHitKind::Procedure
                    };
                    let preview = if contains_kw(&def, keyword, req.case_sensitive) {
                        make_match_snippet(&def, keyword, req.case_sensitive)
                    } else {
                        format!("{rtype} {sc}.{name}")
                    };
                    if !push_hit(
                        SearchHit {
                            kind,
                            schema: sc,
                            object_name: name,
                            column_name: None,
                            match_preview: preview,
                            row_filter_sql: None,
                        },
                        &mut total_hits,
                        &mut report,
                    ) {
                        break;
                    }
                }
            }
            scanned += 1;
        }

        // 5. Triggers
        if !cancel.load(Ordering::Relaxed) && total_hits < max_total {
            report(SearchProgress::Scanning {
                target: "INFORMATION_SCHEMA.TRIGGERS".into(),
                completed: scanned,
                total: 6,
            });
            let sql = format!(
                "SELECT TRIGGER_SCHEMA, TRIGGER_NAME, COALESCE(ACTION_STATEMENT, '') \
                 FROM INFORMATION_SCHEMA.TRIGGERS \
                 WHERE {} AND (TRIGGER_NAME LIKE ? ESCAPE '\\\\' OR ACTION_STATEMENT LIKE ? ESCAPE '\\\\') \
                 LIMIT 300",
                schema_clause("TRIGGER_SCHEMA")
            );
            if let Ok(rows) =
                conn.exec::<(String, String, String), _, _>(sql, (&like_pat, &like_pat))
            {
                for (sc, name, body) in rows {
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    if req.case_sensitive
                        && !contains_kw(&name, keyword, true)
                        && !contains_kw(&body, keyword, true)
                    {
                        continue;
                    }
                    let preview = make_match_snippet(&body, keyword, req.case_sensitive);
                    if !push_hit(
                        SearchHit {
                            kind: SearchHitKind::Trigger,
                            schema: sc,
                            object_name: name,
                            column_name: None,
                            match_preview: preview,
                            row_filter_sql: None,
                        },
                        &mut total_hits,
                        &mut report,
                    ) {
                        break;
                    }
                }
            }
            scanned += 1;
        }

        // 6. Events
        if !cancel.load(Ordering::Relaxed) && total_hits < max_total {
            report(SearchProgress::Scanning {
                target: "INFORMATION_SCHEMA.EVENTS".into(),
                completed: scanned,
                total: 6,
            });
            let sql = format!(
                "SELECT EVENT_SCHEMA, EVENT_NAME, COALESCE(EVENT_DEFINITION, '') \
                 FROM INFORMATION_SCHEMA.EVENTS \
                 WHERE {} AND (EVENT_NAME LIKE ? ESCAPE '\\\\' OR EVENT_DEFINITION LIKE ? ESCAPE '\\\\') \
                 LIMIT 300",
                schema_clause("EVENT_SCHEMA")
            );
            if let Ok(rows) =
                conn.exec::<(String, String, String), _, _>(sql, (&like_pat, &like_pat))
            {
                for (sc, name, body) in rows {
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    if req.case_sensitive
                        && !contains_kw(&name, keyword, true)
                        && !contains_kw(&body, keyword, true)
                    {
                        continue;
                    }
                    let preview = make_match_snippet(&body, keyword, req.case_sensitive);
                    if !push_hit(
                        SearchHit {
                            kind: SearchHitKind::Event,
                            schema: sc,
                            object_name: name,
                            column_name: None,
                            match_preview: preview,
                            row_filter_sql: None,
                        },
                        &mut total_hits,
                        &mut report,
                    ) {
                        break;
                    }
                }
            }
            scanned += 1;
        }
    }

    // 7. Data search across all text/JSON/enum columns
    if matches!(req.scope, SearchScope::Data | SearchScope::Both)
        && !cancel.load(Ordering::Relaxed)
        && total_hits < max_total
    {
        let cols_sql = format!(
            "SELECT c.TABLE_SCHEMA, c.TABLE_NAME, c.COLUMN_NAME \
             FROM INFORMATION_SCHEMA.COLUMNS c \
             INNER JOIN INFORMATION_SCHEMA.TABLES t \
               ON t.TABLE_SCHEMA = c.TABLE_SCHEMA AND t.TABLE_NAME = c.TABLE_NAME AND t.TABLE_TYPE = 'BASE TABLE' \
             WHERE {} \
               AND LOWER(c.DATA_TYPE) IN ('char','varchar','tinytext','text','mediumtext','longtext','json','enum','set') \
             ORDER BY c.TABLE_SCHEMA, c.TABLE_NAME, c.ORDINAL_POSITION",
            schema_clause("c.TABLE_SCHEMA")
        );
        let text_cols: Vec<(String, String, String)> = match conn.query(cols_sql) {
            Ok(list) => list,
            Err(err) => {
                report(SearchProgress::Error(format!(
                    "Could not list searchable text columns: {err}"
                )));
                return;
            }
        };
        let mut by_table: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
        for (sc, tb, col) in text_cols {
            by_table.entry((sc, tb)).or_default().push(col);
        }
        let total_tables = by_table.len();
        for (t_idx, ((sc, tb), cols)) in by_table.into_iter().enumerate() {
            if cancel.load(Ordering::Relaxed) || total_hits >= max_total {
                break;
            }
            report(SearchProgress::Scanning {
                target: format!("{sc}.{tb}"),
                completed: t_idx,
                total: total_tables,
            });
            let select_cols: Vec<String> = cols
                .iter()
                .map(|c| format!("CAST({} AS CHAR)", db::identifier(c)))
                .collect();
            let like_lit = db::format_sql_string(&like_pat, false);
            let cmp_op = if req.case_sensitive {
                "LIKE BINARY"
            } else {
                "LIKE"
            };
            let predicates: Vec<String> = cols
                .iter()
                .map(|c| {
                    format!(
                        "CAST({} AS CHAR) {cmp_op} {like_lit} ESCAPE '\\\\'",
                        db::identifier(c)
                    )
                })
                .collect();
            let sql = format!(
                "SELECT {} FROM {}.{} WHERE {} LIMIT {max_per_table}",
                select_cols.join(", "),
                db::identifier(&sc),
                db::identifier(&tb),
                predicates.join(" OR ")
            );
            if let Ok(rows) = conn.query_iter(&sql) {
                for row_res in rows {
                    if cancel.load(Ordering::Relaxed) || total_hits >= max_total {
                        break;
                    }
                    let Ok(row) = row_res else {
                        continue;
                    };
                    for (ci, col_name) in cols.iter().enumerate() {
                        let val_opt: Option<String> = row.get_opt(ci).and_then(Result::ok);
                        let Some(val) = val_opt else {
                            continue;
                        };
                        if !contains_kw(&val, keyword, req.case_sensitive) {
                            continue;
                        }
                        let snippet = make_match_snippet(&val, keyword, req.case_sensitive);
                        let filter_sql = format!(
                            "CAST({} AS CHAR) {cmp_op} {like_lit}",
                            db::identifier(col_name)
                        );
                        if !push_hit(
                            SearchHit {
                                kind: SearchHitKind::DataRow,
                                schema: sc.clone(),
                                object_name: tb.clone(),
                                column_name: Some(col_name.clone()),
                                match_preview: format!("{col_name} = {snippet}"),
                                row_filter_sql: Some(filter_sql),
                            },
                            &mut total_hits,
                            &mut report,
                        ) {
                            break;
                        }
                    }
                }
            }
            scanned += 1;
        }
    }

    report(SearchProgress::Done {
        scanned,
        total_hits,
        cancelled: cancel.load(Ordering::Relaxed),
    });
}

// ============================================================================
// #1 Cross-Connection Data Transfer
// ============================================================================

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TransferMode {
    #[default]
    StructureAndData,
    StructureOnly,
    DataOnly,
}

impl TransferMode {
    pub const ALL: [Self; 3] = [Self::StructureAndData, Self::StructureOnly, Self::DataOnly];

    pub fn label(self) -> &'static str {
        match self {
            Self::StructureAndData => "Structure & data",
            Self::StructureOnly => "Structure only",
            Self::DataOnly => "Data only",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TransferWriteStrategy {
    #[default]
    Append,
    Truncate,
    DropAndRecreate,
    Upsert,
}

impl TransferWriteStrategy {
    pub const ALL: [Self; 4] = [
        Self::Append,
        Self::Truncate,
        Self::DropAndRecreate,
        Self::Upsert,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Append => "Append rows (INSERT)",
            Self::Truncate => "Overwrite (TRUNCATE then INSERT)",
            Self::DropAndRecreate => "Drop & recreate table",
            Self::Upsert => "Upsert (ON DUPLICATE KEY UPDATE)",
        }
    }
}

#[derive(Clone, Debug)]
pub struct TransferJob {
    pub source_schema: String,
    pub target_schema: String,
    pub tables: Vec<String>,
    pub mode: TransferMode,
    pub strategy: TransferWriteStrategy,
    pub batch_rows: usize,
    pub disable_fk_checks: bool,
    pub continue_on_error: bool,
}

#[derive(Clone, Debug)]
pub enum TransferProgress {
    Running {
        current_table: String,
        completed_tables: usize,
        total_tables: usize,
        rows_copied: usize,
    },
    Done {
        tables_ok: usize,
        tables_failed: usize,
        rows_copied: usize,
        cancelled: bool,
        errors: Vec<String>,
    },
    Error(String),
}

pub fn ensure_create_table_if_not_exists(create_ddl: &str) -> String {
    let upper = create_ddl.to_ascii_uppercase();
    if upper.contains("CREATE TABLE IF NOT EXISTS")
        || upper.contains("CREATE TEMPORARY TABLE IF NOT EXISTS")
    {
        return create_ddl.to_owned();
    }
    if let Some(pos) = upper.find("CREATE TABLE ") {
        let mut out = String::with_capacity(create_ddl.len() + 14);
        out.push_str(&create_ddl[..pos + "CREATE TABLE ".len()]);
        out.push_str("IF NOT EXISTS ");
        out.push_str(&create_ddl[pos + "CREATE TABLE ".len()..]);
        return out;
    }
    create_ddl.to_owned()
}

pub fn build_upsert_suffix(columns: &[String]) -> String {
    let assigns: Vec<String> = columns
        .iter()
        .map(|c| {
            let id = db::identifier(c);
            format!("{id} = VALUES({id})")
        })
        .collect();
    format!(" ON DUPLICATE KEY UPDATE {}", assigns.join(", "))
}

pub fn run_data_transfer(
    src_conn: &mut Conn,
    tgt_conn: &mut Conn,
    job: &TransferJob,
    cancel: &Arc<AtomicBool>,
    mut report: impl FnMut(TransferProgress),
) {
    if job.tables.is_empty() {
        report(TransferProgress::Error(
            "Select at least one table to transfer.".into(),
        ));
        return;
    }

    let tgt_schema_id = db::identifier(&job.target_schema);
    if let Err(err) = tgt_conn.query_drop(format!("CREATE DATABASE IF NOT EXISTS {tgt_schema_id}"))
    {
        report(TransferProgress::Error(format!(
            "Could not create target schema `{}`: {err}",
            job.target_schema
        )));
        return;
    }
    if let Err(err) = tgt_conn.query_drop(format!("USE {tgt_schema_id}")) {
        report(TransferProgress::Error(format!(
            "Could not switch target connection to `{}`: {err}",
            job.target_schema
        )));
        return;
    }
    if job.disable_fk_checks {
        let _ = tgt_conn.query_drop("SET FOREIGN_KEY_CHECKS = 0");
    }

    let batch_size = job.batch_rows.clamp(1, 5_000);
    let total_tables = job.tables.len();
    let mut tables_ok = 0usize;
    let mut tables_failed = 0usize;
    let mut rows_copied = 0usize;
    let mut errors = Vec::new();

    for (idx, table) in job.tables.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        report(TransferProgress::Running {
            current_table: table.clone(),
            completed_tables: idx,
            total_tables,
            rows_copied,
        });
        let res = transfer_single_table(
            src_conn,
            tgt_conn,
            &job.source_schema,
            &job.target_schema,
            table,
            job.mode,
            job.strategy,
            batch_size,
            cancel,
            &mut |delta| {
                rows_copied += delta;
                report(TransferProgress::Running {
                    current_table: table.clone(),
                    completed_tables: idx,
                    total_tables,
                    rows_copied,
                });
            },
        );
        match res {
            Ok(()) => tables_ok += 1,
            Err(err) => {
                tables_failed += 1;
                errors.push(format!("{table}: {err}"));
                if !job.continue_on_error {
                    break;
                }
            }
        }
    }

    if job.disable_fk_checks {
        let _ = tgt_conn.query_drop("SET FOREIGN_KEY_CHECKS = 1");
    }

    report(TransferProgress::Done {
        tables_ok,
        tables_failed,
        rows_copied,
        cancelled: cancel.load(Ordering::Relaxed),
        errors,
    });
}

#[allow(clippy::too_many_arguments)]
fn transfer_single_table(
    src_conn: &mut Conn,
    tgt_conn: &mut Conn,
    src_schema: &str,
    tgt_schema: &str,
    table: &str,
    mode: TransferMode,
    strategy: TransferWriteStrategy,
    batch_size: usize,
    cancel: &Arc<AtomicBool>,
    on_batch_rows: &mut dyn FnMut(usize),
) -> Result<(), String> {
    let src_qual = format!("{}.{}", db::identifier(src_schema), db::identifier(table));
    let tgt_qual = format!("{}.{}", db::identifier(tgt_schema), db::identifier(table));

    let copy_structure = matches!(
        mode,
        TransferMode::StructureAndData | TransferMode::StructureOnly
    );
    let copy_data = matches!(
        mode,
        TransferMode::StructureAndData | TransferMode::DataOnly
    );

    if copy_structure {
        let ddl_row: Option<(String, String)> = src_conn
            .query_first(format!("SHOW CREATE TABLE {src_qual}"))
            .map_err(|e| format!("SHOW CREATE TABLE failed: {e}"))?;
        let Some((_, ddl)) = ddl_row else {
            return Err("Source server returned empty CREATE TABLE DDL.".into());
        };
        if strategy == TransferWriteStrategy::DropAndRecreate {
            tgt_conn
                .query_drop(format!("DROP TABLE IF EXISTS {tgt_qual}"))
                .map_err(|e| format!("DROP TABLE failed: {e}"))?;
            tgt_conn
                .query_drop(&ddl)
                .map_err(|e| format!("CREATE TABLE failed: {e}"))?;
        } else {
            let safe_ddl = ensure_create_table_if_not_exists(&ddl);
            tgt_conn
                .query_drop(&safe_ddl)
                .map_err(|e| format!("CREATE TABLE IF NOT EXISTS failed: {e}"))?;
        }
    }

    if !copy_data {
        return Ok(());
    }

    if strategy == TransferWriteStrategy::Truncate {
        tgt_conn
            .query_drop(format!("TRUNCATE TABLE {tgt_qual}"))
            .map_err(|e| format!("TRUNCATE TABLE failed: {e}"))?;
    }

    let mut result_set = src_conn
        .query_iter(format!("SELECT * FROM {src_qual}"))
        .map_err(|e| format!("SELECT from source failed: {e}"))?;

    let cols_meta: Vec<(String, bool, bool)> = result_set
        .columns()
        .as_ref()
        .iter()
        .map(|col| {
            let ct = col.column_type();
            let is_num = matches!(
                ct,
                mysql::consts::ColumnType::MYSQL_TYPE_TINY
                    | mysql::consts::ColumnType::MYSQL_TYPE_SHORT
                    | mysql::consts::ColumnType::MYSQL_TYPE_LONG
                    | mysql::consts::ColumnType::MYSQL_TYPE_LONGLONG
                    | mysql::consts::ColumnType::MYSQL_TYPE_INT24
                    | mysql::consts::ColumnType::MYSQL_TYPE_FLOAT
                    | mysql::consts::ColumnType::MYSQL_TYPE_DOUBLE
                    | mysql::consts::ColumnType::MYSQL_TYPE_DECIMAL
                    | mysql::consts::ColumnType::MYSQL_TYPE_NEWDECIMAL
                    | mysql::consts::ColumnType::MYSQL_TYPE_YEAR
            );
            let is_bin = col
                .flags()
                .contains(mysql::consts::ColumnFlags::BINARY_FLAG)
                && matches!(
                    ct,
                    mysql::consts::ColumnType::MYSQL_TYPE_BLOB
                        | mysql::consts::ColumnType::MYSQL_TYPE_TINY_BLOB
                        | mysql::consts::ColumnType::MYSQL_TYPE_MEDIUM_BLOB
                        | mysql::consts::ColumnType::MYSQL_TYPE_LONG_BLOB
                        | mysql::consts::ColumnType::MYSQL_TYPE_STRING
                        | mysql::consts::ColumnType::MYSQL_TYPE_VAR_STRING
                        | mysql::consts::ColumnType::MYSQL_TYPE_BIT
                );
            (col.name_str().into_owned(), is_num, is_bin)
        })
        .collect();

    if cols_meta.is_empty() {
        return Ok(());
    }
    let col_names: Vec<String> = cols_meta.iter().map(|(n, _, _)| n.clone()).collect();
    let col_list = col_names
        .iter()
        .map(|c| db::identifier(c))
        .collect::<Vec<_>>()
        .join(", ");
    let upsert_suffix = if strategy == TransferWriteStrategy::Upsert {
        build_upsert_suffix(&col_names)
    } else {
        String::new()
    };

    let mut batch: Vec<String> = Vec::with_capacity(batch_size);
    let flush_batch = |tgt: &mut Conn, batch: &mut Vec<String>| -> Result<usize, String> {
        if batch.is_empty() {
            return Ok(0);
        }
        let n = batch.len();
        let sql = format!(
            "INSERT INTO {tgt_qual} ({col_list}) VALUES {}{upsert_suffix}",
            batch.join(", ")
        );
        tgt.query_drop("START TRANSACTION")
            .map_err(|e| format!("START TRANSACTION failed: {e}"))?;
        if let Err(err) = tgt.query_drop(&sql) {
            let _ = tgt.query_drop("ROLLBACK");
            return Err(format!("INSERT batch ({n} rows) failed: {err}"));
        }
        tgt.query_drop("COMMIT")
            .map_err(|e| format!("COMMIT failed: {e}"))?;
        batch.clear();
        Ok(n)
    };

    for row_res in &mut result_set {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let row = row_res.map_err(|e| format!("Reading source row failed: {e}"))?;
        let values = row.unwrap();
        let mut tuple = String::from("(");
        for (i, val) in values.into_iter().enumerate() {
            if i > 0 {
                tuple.push_str(", ");
            }
            let (is_num, is_bin) = cols_meta
                .get(i)
                .map_or((false, false), |(_, n, b)| (*n, *b));
            tuple.push_str(&format_dump_value(val, is_num, is_bin));
        }
        tuple.push(')');
        batch.push(tuple);
        if batch.len() >= batch_size {
            let copied = flush_batch(tgt_conn, &mut batch)?;
            on_batch_rows(copied);
        }
    }

    if !cancel.load(Ordering::Relaxed) && !batch.is_empty() {
        let copied = flush_batch(tgt_conn, &mut batch)?;
        on_batch_rows(copied);
    }

    Ok(())
}

// ============================================================================
// #2 Table Data Compare & Sync SQL Generator
// ============================================================================

#[derive(Clone, Debug)]
pub struct TableDataSnapshot {
    pub schema: String,
    pub table: String,
    pub columns: Vec<String>,
    pub pk_columns: Vec<String>,
    pub is_numeric: Vec<bool>,
    pub is_binary: Vec<bool>,
    pub rows: Vec<Vec<Option<String>>>,
    pub truncated: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DataDiffKind {
    OnlyInSource,
    Modified,
    OnlyInTarget,
}

impl DataDiffKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::OnlyInSource => "Only in source (INSERT)",
            Self::Modified => "Modified (UPDATE)",
            Self::OnlyInTarget => "Only in target (DELETE)",
        }
    }
}

#[derive(Clone, Debug)]
pub struct DataDiffRow {
    pub kind: DataDiffKind,
    pub key_display: String,
    pub key_values: Vec<Option<String>>,
    pub source_row: Option<Vec<Option<String>>>,
    pub target_row: Option<Vec<Option<String>>>,
    pub changed_cols: Vec<usize>,
    pub selected: bool,
}

#[derive(Clone, Debug)]
pub struct DataCompareReport {
    pub source_label: String,
    pub target_label: String,
    pub target_schema: String,
    pub target_table: String,
    pub columns: Vec<String>,
    pub pk_columns: Vec<String>,
    pub is_numeric: Vec<bool>,
    pub is_binary: Vec<bool>,
    pub identical_count: usize,
    pub only_source_count: usize,
    pub modified_count: usize,
    pub only_target_count: usize,
    pub rows: Vec<DataDiffRow>,
    pub source_truncated: bool,
    pub target_truncated: bool,
}

pub fn load_table_data_snapshot(
    conn: &mut Conn,
    schema: &str,
    table: &str,
    row_limit: usize,
) -> Result<TableDataSnapshot, db::Failure> {
    let limit = row_limit.clamp(100, 100_000);
    let pk_columns: Vec<String> = conn
        .exec(
            "SELECT COLUMN_NAME \
             FROM INFORMATION_SCHEMA.KEY_COLUMN_USAGE \
             WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? AND CONSTRAINT_NAME = 'PRIMARY' \
             ORDER BY ORDINAL_POSITION",
            (schema, table),
        )
        .unwrap_or_default();

    let order_clause = if !pk_columns.is_empty() {
        format!(
            " ORDER BY {}",
            pk_columns
                .iter()
                .map(|c| db::identifier(c))
                .collect::<Vec<_>>()
                .join(", ")
        )
    } else {
        String::new()
    };

    let sql = format!(
        "SELECT * FROM {}.{}{order_clause} LIMIT {}",
        db::identifier(schema),
        db::identifier(table),
        limit + 1
    );
    let mut result_set = conn.query_iter(&sql)?;
    let mut columns = Vec::new();
    let mut is_numeric = Vec::new();
    let mut is_binary = Vec::new();
    for col in result_set.columns().as_ref() {
        let ct = col.column_type();
        let num = matches!(
            ct,
            mysql::consts::ColumnType::MYSQL_TYPE_TINY
                | mysql::consts::ColumnType::MYSQL_TYPE_SHORT
                | mysql::consts::ColumnType::MYSQL_TYPE_LONG
                | mysql::consts::ColumnType::MYSQL_TYPE_LONGLONG
                | mysql::consts::ColumnType::MYSQL_TYPE_INT24
                | mysql::consts::ColumnType::MYSQL_TYPE_FLOAT
                | mysql::consts::ColumnType::MYSQL_TYPE_DOUBLE
                | mysql::consts::ColumnType::MYSQL_TYPE_DECIMAL
                | mysql::consts::ColumnType::MYSQL_TYPE_NEWDECIMAL
                | mysql::consts::ColumnType::MYSQL_TYPE_YEAR
        );
        let bin = col
            .flags()
            .contains(mysql::consts::ColumnFlags::BINARY_FLAG)
            && matches!(
                ct,
                mysql::consts::ColumnType::MYSQL_TYPE_BLOB
                    | mysql::consts::ColumnType::MYSQL_TYPE_TINY_BLOB
                    | mysql::consts::ColumnType::MYSQL_TYPE_MEDIUM_BLOB
                    | mysql::consts::ColumnType::MYSQL_TYPE_LONG_BLOB
                    | mysql::consts::ColumnType::MYSQL_TYPE_STRING
                    | mysql::consts::ColumnType::MYSQL_TYPE_VAR_STRING
                    | mysql::consts::ColumnType::MYSQL_TYPE_BIT
            );
        columns.push(col.name_str().into_owned());
        is_numeric.push(num);
        is_binary.push(bin);
    }

    let mut rows = Vec::new();
    let mut truncated = false;
    for row_res in &mut result_set {
        let row = row_res?;
        if rows.len() >= limit {
            truncated = true;
            break;
        }
        let vals = row.unwrap();
        let mut parsed = Vec::with_capacity(vals.len());
        for (i, val) in vals.into_iter().enumerate() {
            let bin = is_binary.get(i).copied().unwrap_or(false);
            parsed.push(value_to_compare_cell(val, bin));
        }
        rows.push(parsed);
    }

    Ok(TableDataSnapshot {
        schema: schema.to_owned(),
        table: table.to_owned(),
        columns,
        pk_columns,
        is_numeric,
        is_binary,
        rows,
        truncated,
    })
}

fn value_to_compare_cell(val: Value, is_binary: bool) -> Option<String> {
    match val {
        Value::NULL => None,
        Value::Bytes(bytes) if is_binary => {
            let mut hex = String::with_capacity(bytes.len() * 2);
            for b in bytes {
                let _ = write!(hex, "{b:02X}");
            }
            Some(hex)
        }
        Value::Bytes(bytes) => Some(String::from_utf8_lossy(&bytes).into_owned()),
        Value::Int(v) => Some(v.to_string()),
        Value::UInt(v) => Some(v.to_string()),
        Value::Float(v) => Some(v.to_string()),
        Value::Double(v) => Some(v.to_string()),
        Value::Date(y, m, d, hh, mm, ss, us) => {
            if hh == 0 && mm == 0 && ss == 0 && us == 0 {
                Some(format!("{y:04}-{m:02}-{d:02}"))
            } else if us == 0 {
                Some(format!("{y:04}-{m:02}-{d:02} {hh:02}:{mm:02}:{ss:02}"))
            } else {
                Some(format!(
                    "{y:04}-{m:02}-{d:02} {hh:02}:{mm:02}:{ss:02}.{us:06}"
                ))
            }
        }
        Value::Time(neg, d, h, m, s, us) => {
            let sign = if neg { "-" } else { "" };
            let total_h = u64::from(d) * 24 + u64::from(h);
            if us == 0 {
                Some(format!("{sign}{total_h:02}:{m:02}:{s:02}"))
            } else {
                Some(format!("{sign}{total_h:02}:{m:02}:{s:02}.{us:06}"))
            }
        }
    }
}

pub fn compare_table_data(
    src: &TableDataSnapshot,
    tgt: &TableDataSnapshot,
    source_label: String,
    target_label: String,
    custom_key_cols: &[String],
) -> Result<DataCompareReport, String> {
    let key_cols: Vec<String> = if !custom_key_cols.is_empty() {
        custom_key_cols.to_vec()
    } else if !src.pk_columns.is_empty() {
        src.pk_columns.clone()
    } else if !tgt.pk_columns.is_empty() {
        tgt.pk_columns.clone()
    } else {
        return Err(
            "Neither table has a PRIMARY KEY. Specify one or more key columns manually to compare rows."
                .into(),
        );
    };

    // Build shared column alignment (preserve source column order for columns present in target)
    let tgt_col_map: BTreeMap<String, usize> = tgt
        .columns
        .iter()
        .enumerate()
        .map(|(i, c)| (c.to_ascii_lowercase(), i))
        .collect();
    let src_col_map: BTreeMap<String, usize> = src
        .columns
        .iter()
        .enumerate()
        .map(|(i, c)| (c.to_ascii_lowercase(), i))
        .collect();

    let mut shared_cols = Vec::new();
    let mut shared_src_idx = Vec::new();
    let mut shared_tgt_idx = Vec::new();
    let mut is_numeric = Vec::new();
    let mut is_binary = Vec::new();
    for (si, col) in src.columns.iter().enumerate() {
        if let Some(&ti) = tgt_col_map.get(&col.to_ascii_lowercase()) {
            shared_cols.push(col.clone());
            shared_src_idx.push(si);
            shared_tgt_idx.push(ti);
            is_numeric.push(
                src.is_numeric.get(si).copied().unwrap_or(false)
                    || tgt.is_numeric.get(ti).copied().unwrap_or(false),
            );
            is_binary.push(
                src.is_binary.get(si).copied().unwrap_or(false)
                    || tgt.is_binary.get(ti).copied().unwrap_or(false),
            );
        }
    }
    if shared_cols.is_empty() {
        return Err("Source and target tables have no matching columns to compare.".into());
    }

    let mut key_shared_indices = Vec::with_capacity(key_cols.len());
    for k in &key_cols {
        let lower = k.to_ascii_lowercase();
        if !src_col_map.contains_key(&lower) || !tgt_col_map.contains_key(&lower) {
            return Err(format!(
                "Key column `{k}` must exist in both source and target tables."
            ));
        }
        let pos = shared_cols
            .iter()
            .position(|c| c.eq_ignore_ascii_case(k))
            .ok_or_else(|| format!("Key column `{k}` is missing from shared columns."))?;
        key_shared_indices.push(pos);
    }

    let extract_aligned = |row: &[Option<String>], indices: &[usize]| -> Vec<Option<String>> {
        indices
            .iter()
            .map(|&idx| row.get(idx).cloned().flatten())
            .collect()
    };
    let make_key = |aligned: &[Option<String>]| -> Vec<Option<String>> {
        key_shared_indices
            .iter()
            .map(|&idx| aligned.get(idx).cloned().flatten())
            .collect()
    };
    let format_key = |kv: &[Option<String>]| -> String {
        kv.iter()
            .map(|v| v.as_deref().unwrap_or("NULL"))
            .collect::<Vec<_>>()
            .join(" | ")
    };

    let mut src_map: BTreeMap<Vec<Option<String>>, Vec<Option<String>>> = BTreeMap::new();
    for r in &src.rows {
        let aligned = extract_aligned(r, &shared_src_idx);
        let key = make_key(&aligned);
        src_map.insert(key, aligned);
    }
    let mut tgt_map: BTreeMap<Vec<Option<String>>, Vec<Option<String>>> = BTreeMap::new();
    for r in &tgt.rows {
        let aligned = extract_aligned(r, &shared_tgt_idx);
        let key = make_key(&aligned);
        tgt_map.insert(key, aligned);
    }

    let mut identical_count = 0usize;
    let mut only_source_count = 0usize;
    let mut modified_count = 0usize;
    let mut only_target_count = 0usize;
    let mut diff_rows = Vec::new();

    for (key, srow) in &src_map {
        match tgt_map.get(key) {
            None => {
                only_source_count += 1;
                diff_rows.push(DataDiffRow {
                    kind: DataDiffKind::OnlyInSource,
                    key_display: format_key(key),
                    key_values: key.clone(),
                    source_row: Some(srow.clone()),
                    target_row: None,
                    changed_cols: (0..shared_cols.len()).collect(),
                    selected: true,
                });
            }
            Some(trow) => {
                let changed: Vec<usize> = (0..shared_cols.len())
                    .filter(|&i| srow.get(i) != trow.get(i))
                    .collect();
                if changed.is_empty() {
                    identical_count += 1;
                } else {
                    modified_count += 1;
                    diff_rows.push(DataDiffRow {
                        kind: DataDiffKind::Modified,
                        key_display: format_key(key),
                        key_values: key.clone(),
                        source_row: Some(srow.clone()),
                        target_row: Some(trow.clone()),
                        changed_cols: changed,
                        selected: true,
                    });
                }
            }
        }
    }

    for (key, trow) in &tgt_map {
        if !src_map.contains_key(key) {
            only_target_count += 1;
            diff_rows.push(DataDiffRow {
                kind: DataDiffKind::OnlyInTarget,
                key_display: format_key(key),
                key_values: key.clone(),
                source_row: None,
                target_row: Some(trow.clone()),
                changed_cols: Vec::new(),
                selected: true,
            });
        }
    }

    Ok(DataCompareReport {
        source_label,
        target_label,
        target_schema: tgt.schema.clone(),
        target_table: tgt.table.clone(),
        columns: shared_cols,
        pk_columns: key_cols,
        is_numeric,
        is_binary,
        identical_count,
        only_source_count,
        modified_count,
        only_target_count,
        rows: diff_rows,
        source_truncated: src.truncated,
        target_truncated: tgt.truncated,
    })
}

impl DataCompareReport {
    fn format_sql_val(&self, col_idx: usize, val: Option<&str>) -> String {
        let Some(v) = val else {
            return "NULL".to_owned();
        };
        let is_bin = self.is_binary.get(col_idx).copied().unwrap_or(false);
        if is_bin {
            return format!("X'{v}'");
        }
        let is_num = self.is_numeric.get(col_idx).copied().unwrap_or(false);
        if is_num && db::is_sql_decimal_literal(v) {
            return v.to_owned();
        }
        db::format_sql_string(v, false)
    }

    fn where_pk(&self, key_values: &[Option<String>]) -> String {
        let mut parts = Vec::with_capacity(self.pk_columns.len());
        for (i, pk_name) in self.pk_columns.iter().enumerate() {
            let col_idx = self
                .columns
                .iter()
                .position(|c| c.eq_ignore_ascii_case(pk_name))
                .unwrap_or(0);
            let col_id = db::identifier(pk_name);
            match key_values.get(i).and_then(|v| v.as_deref()) {
                None => parts.push(format!("{col_id} IS NULL")),
                Some(val) => {
                    parts.push(format!(
                        "{col_id} = {}",
                        self.format_sql_val(col_idx, Some(val))
                    ));
                }
            }
        }
        parts.join(" AND ")
    }

    pub fn generate_sync_sql(
        &self,
        include_inserts: bool,
        include_updates: bool,
        include_deletes: bool,
        wrap_transaction: bool,
        disable_fk: bool,
    ) -> String {
        let target_qual = format!(
            "{}.{}",
            db::identifier(&self.target_schema),
            db::identifier(&self.target_table)
        );
        let col_list = self
            .columns
            .iter()
            .map(|c| db::identifier(c))
            .collect::<Vec<_>>()
            .join(", ");
        let pk_set: HashSet<String> = self
            .pk_columns
            .iter()
            .map(|k| k.to_ascii_lowercase())
            .collect();

        let mut stmts = Vec::new();
        for row in &self.rows {
            if !row.selected {
                continue;
            }
            match row.kind {
                DataDiffKind::OnlyInSource if include_inserts => {
                    if let Some(srow) = &row.source_row {
                        let vals: Vec<String> = srow
                            .iter()
                            .enumerate()
                            .map(|(i, v)| self.format_sql_val(i, v.as_deref()))
                            .collect();
                        stmts.push(format!(
                            "INSERT INTO {target_qual} ({col_list}) VALUES ({});",
                            vals.join(", ")
                        ));
                    }
                }
                DataDiffKind::Modified if include_updates => {
                    if let Some(srow) = &row.source_row {
                        let mut sets = Vec::new();
                        for &ci in &row.changed_cols {
                            let col_name = &self.columns[ci];
                            if pk_set.contains(&col_name.to_ascii_lowercase()) {
                                continue;
                            }
                            let val = srow.get(ci).and_then(|v| v.as_deref());
                            sets.push(format!(
                                "{} = {}",
                                db::identifier(col_name),
                                self.format_sql_val(ci, val)
                            ));
                        }
                        if !sets.is_empty() {
                            let cond = self.where_pk(&row.key_values);
                            stmts.push(format!(
                                "UPDATE {target_qual} SET {} WHERE {cond} LIMIT 1;",
                                sets.join(", ")
                            ));
                        }
                    }
                }
                DataDiffKind::OnlyInTarget if include_deletes => {
                    let cond = self.where_pk(&row.key_values);
                    stmts.push(format!("DELETE FROM {target_qual} WHERE {cond} LIMIT 1;"));
                }
                _ => {}
            }
        }

        if stmts.is_empty() {
            return "-- No sync statements selected.\n".into();
        }
        let mut out = format!(
            "-- Data Sync SQL: {} -> {}\n-- Target table: {target_qual}\n",
            self.source_label, self.target_label
        );
        if disable_fk {
            out.push_str("SET FOREIGN_KEY_CHECKS = 0;\n");
        }
        if wrap_transaction {
            out.push_str("START TRANSACTION;\n");
        }
        out.push('\n');
        for s in stmts {
            out.push_str(&s);
            out.push('\n');
        }
        out.push('\n');
        if wrap_transaction {
            out.push_str("COMMIT;\n");
        }
        if disable_fk {
            out.push_str("SET FOREIGN_KEY_CHECKS = 1;\n");
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_like_patterns_and_rewrites_create_table_safely() {
        assert_eq!(escape_like_pattern("100%_a\\b"), "100\\%\\_a\\\\b");
        let ddl = "CREATE TABLE `orders` (`id` INT PRIMARY KEY)";
        assert_eq!(
            ensure_create_table_if_not_exists(ddl),
            "CREATE TABLE IF NOT EXISTS `orders` (`id` INT PRIMARY KEY)"
        );
        assert_eq!(
            ensure_create_table_if_not_exists(
                "CREATE TABLE IF NOT EXISTS `orders` (`id` INT PRIMARY KEY)"
            ),
            "CREATE TABLE IF NOT EXISTS `orders` (`id` INT PRIMARY KEY)"
        );
        let snip = make_match_snippet(
            "SELECT id, customer_name FROM orders WHERE status = 'PAID'",
            "orders",
            false,
        );
        assert!(snip.contains("orders"));
    }

    #[test]
    fn compares_table_data_by_primary_key_and_generates_sync_sql() {
        let src = TableDataSnapshot {
            schema: "src_db".into(),
            table: "users".into(),
            columns: vec!["id".into(), "name".into(), "score".into()],
            pk_columns: vec!["id".into()],
            is_numeric: vec![true, false, true],
            is_binary: vec![false, false, false],
            rows: vec![
                vec![Some("1".into()), Some("Alice".into()), Some("10".into())],
                vec![Some("2".into()), Some("Bob New".into()), Some("25".into())],
                vec![Some("3".into()), Some("Carol".into()), None],
            ],
            truncated: false,
        };
        let tgt = TableDataSnapshot {
            schema: "tgt_db".into(),
            table: "users".into(),
            columns: vec!["id".into(), "name".into(), "score".into()],
            pk_columns: vec!["id".into()],
            is_numeric: vec![true, false, true],
            is_binary: vec![false, false, false],
            rows: vec![
                vec![Some("1".into()), Some("Alice".into()), Some("10".into())],
                vec![Some("2".into()), Some("Bob Old".into()), Some("20".into())],
                vec![Some("4".into()), Some("Dave".into()), Some("40".into())],
            ],
            truncated: false,
        };

        let report = compare_table_data(&src, &tgt, "Src".into(), "Tgt".into(), &[]).unwrap();
        assert_eq!(report.identical_count, 1);
        assert_eq!(report.only_source_count, 1);
        assert_eq!(report.modified_count, 1);
        assert_eq!(report.only_target_count, 1);

        let sql = report.generate_sync_sql(true, true, true, true, false);
        assert!(sql.contains("START TRANSACTION;"));
        assert!(sql.contains(
            "INSERT INTO `tgt_db`.`users` (`id`, `name`, `score`) VALUES (3, 'Carol', NULL);"
        ));
        assert!(sql.contains(
            "UPDATE `tgt_db`.`users` SET `name` = 'Bob New', `score` = 25 WHERE `id` = 2 LIMIT 1;"
        ));
        assert!(sql.contains("DELETE FROM `tgt_db`.`users` WHERE `id` = 4 LIMIT 1;"));
        assert!(sql.contains("COMMIT;"));
    }
}
