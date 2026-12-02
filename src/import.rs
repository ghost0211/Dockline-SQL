use crate::{db, excel};
use mysql::{Conn, Opts, Value, prelude::Queryable};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::mpsc::Sender,
};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CsvDelimiter {
    #[default]
    Auto,
    Comma,
    Tab,
    Semicolon,
}

impl CsvDelimiter {
    pub const ALL: [Self; 4] = [Self::Auto, Self::Comma, Self::Tab, Self::Semicolon];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto detect",
            Self::Comma => "Comma (,)",
            Self::Tab => "Tab (\\t)",
            Self::Semicolon => "Semicolon (;)",
        }
    }

    fn byte(self) -> Option<u8> {
        match self {
            Self::Auto => None,
            Self::Comma => Some(b','),
            Self::Tab => Some(b'\t'),
            Self::Semicolon => Some(b';'),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TargetMode {
    #[default]
    ExistingTable,
    NewTable,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ImportMode {
    #[default]
    Insert,
    InsertIgnore,
    Replace,
    TruncateThenInsert,
}

impl ImportMode {
    pub const ALL: [Self; 4] = [
        Self::Insert,
        Self::InsertIgnore,
        Self::Replace,
        Self::TruncateThenInsert,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Insert => "INSERT (append rows)",
            Self::InsertIgnore => "INSERT IGNORE (skip duplicates)",
            Self::Replace => "REPLACE INTO (overwrite matching keys)",
            Self::TruncateThenInsert => "TRUNCATE + INSERT (replace all rows)",
        }
    }
}

#[derive(Clone, Debug)]
pub struct LoadedFile {
    pub path: PathBuf,
    pub is_excel: bool,
    pub sheets: Vec<excel::SheetData>,
}

#[derive(Clone, Debug)]
pub struct NewColumnSpec {
    pub source_idx: usize,
    pub include: bool,
    pub name: String,
    pub sql_type: String,
    pub nullable: bool,
}

#[derive(Clone, Debug)]
pub struct ExistingColumnMapping {
    pub source_idx: usize,
    pub source_name: String,
    pub target_column: Option<String>,
}

#[derive(Clone, Debug)]
pub struct ImportJob {
    pub schema: String,
    pub table: String,
    pub target_mode: TargetMode,
    pub import_mode: ImportMode,
    pub create_table_sql: Option<String>,
    /// Pairs of `(source_col_index, target_mysql_column_name)`.
    pub mappings: Vec<(usize, String)>,
    pub rows: Vec<Vec<String>>,
    pub empty_as_null: bool,
    pub literal_null_as_null: bool,
    pub continue_on_error: bool,
}

#[derive(Clone, Debug)]
pub enum ImportProgress {
    Running {
        imported: usize,
        failed: usize,
        total: usize,
    },
    Done {
        imported: usize,
        failed: usize,
        total: usize,
        errors: Vec<String>,
    },
    Fatal(String),
}

fn detect_delimiter(sample: &str) -> u8 {
    let first_lines: Vec<&str> = sample.lines().take(5).collect();
    if first_lines.is_empty() {
        return b',';
    }
    let score =
        |delim: char| -> usize { first_lines.iter().map(|l| l.matches(delim).count()).sum() };
    let tabs = score('\t');
    let commas = score(',');
    let semis = score(';');
    if tabs > commas && tabs >= semis && tabs > 0 {
        b'\t'
    } else if semis > commas && semis > 0 {
        b';'
    } else {
        b','
    }
}

pub fn load_file(path: &Path, delimiter: CsvDelimiter) -> Result<LoadedFile, String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if matches!(ext.as_str(), "xlsx" | "xls") {
        let sheets = excel::read_workbook(path)?;
        return Ok(LoadedFile {
            path: path.to_path_buf(),
            is_excel: true,
            sheets,
        });
    }

    let raw = std::fs::read(path).map_err(|e| format!("Could not read file: {e}"))?;
    let content = raw.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&raw);
    let text = String::from_utf8_lossy(content);
    let delim = delimiter.byte().unwrap_or_else(|| {
        if ext == "tsv" {
            b'\t'
        } else {
            detect_delimiter(&text)
        }
    });

    let mut reader = csv::ReaderBuilder::new()
        .delimiter(delim)
        .has_headers(false)
        .flexible(true)
        .from_reader(text.as_bytes());

    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut max_cols = 0usize;
    for rec in reader.records() {
        let rec = rec.map_err(|e| format!("CSV parse error: {e}"))?;
        let row: Vec<String> = rec.iter().map(str::to_owned).collect();
        max_cols = max_cols.max(row.len());
        if row.iter().any(|c| !c.is_empty()) {
            rows.push(row);
        }
    }
    for row in &mut rows {
        if row.len() < max_cols {
            row.resize(max_cols, String::new());
        }
    }
    let sheet_name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("data")
        .to_owned();
    Ok(LoadedFile {
        path: path.to_path_buf(),
        is_excel: false,
        sheets: vec![excel::SheetData {
            name: sheet_name,
            rows,
        }],
    })
}

pub fn sanitize_identifier(raw: &str, fallback: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return fallback.to_owned();
    }
    let mut out = String::with_capacity(trimmed.len());
    for ch in trimmed.chars() {
        if ch.is_alphanumeric() || ch == '_' || !ch.is_ascii() {
            out.push(ch);
        } else if matches!(ch, ' ' | '-' | '.' | '/' | '\\' | ':' | '(' | ')')
            && !out.ends_with('_')
            && !out.is_empty()
        {
            out.push('_');
        }
    }
    let cleaned = out.trim_matches('_').to_owned();
    if cleaned.is_empty() {
        fallback.to_owned()
    } else if cleaned.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        format!("c_{cleaned}")
    } else {
        cleaned.chars().take(60).collect()
    }
}

pub fn extract_headers_and_rows(
    sheet: &excel::SheetData,
    first_row_header: bool,
) -> (Vec<String>, &[Vec<String>]) {
    let col_count = sheet.rows.iter().map(Vec::len).max().unwrap_or(0);
    if sheet.rows.is_empty() || col_count == 0 {
        return (Vec::new(), &[]);
    }
    if first_row_header {
        let mut headers = Vec::with_capacity(col_count);
        for i in 0..col_count {
            let raw = sheet.rows[0].get(i).map_or("", String::as_str).trim();
            if raw.is_empty() {
                headers.push(format!("col_{}", i + 1));
            } else {
                headers.push(raw.to_owned());
            }
        }
        (headers, &sheet.rows[1..])
    } else {
        let headers = (0..col_count).map(|i| format!("col_{}", i + 1)).collect();
        (headers, &sheet.rows[..])
    }
}

fn looks_like_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b[0..4].iter().all(u8::is_ascii_digit)
        && matches!(b[4], b'-' | b'/')
        && b[5..7].iter().all(u8::is_ascii_digit)
        && matches!(b[7], b'-' | b'/')
        && b[8..10].iter().all(u8::is_ascii_digit)
}

fn looks_like_datetime(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 19
        && looks_like_date(&s[..10])
        && matches!(b[10], b' ' | b'T')
        && b[11..13].iter().all(u8::is_ascii_digit)
        && b[13] == b':'
        && b[14..16].iter().all(u8::is_ascii_digit)
        && b[16] == b':'
        && b[17..19].iter().all(u8::is_ascii_digit)
}

fn infer_column_type(samples: &[&str]) -> String {
    let mut non_empty = 0usize;
    let mut all_i32 = true;
    let mut all_i64 = true;
    let mut all_decimal = true;
    let mut all_date = true;
    let mut all_datetime = true;
    let mut has_leading_zero_code = false;
    let mut max_chars = 0usize;

    for raw in samples {
        let s = raw.trim();
        if s.is_empty() || s.eq_ignore_ascii_case("NULL") {
            continue;
        }
        non_empty += 1;
        max_chars = max_chars.max(s.chars().count());
        let unsigned = s.strip_prefix('-').unwrap_or(s);
        if unsigned.len() > 1 && unsigned.starts_with('0') && !unsigned.starts_with("0.") {
            has_leading_zero_code = true;
        }
        if s.parse::<i32>().is_err() {
            all_i32 = false;
        }
        if s.parse::<i64>().is_err() {
            all_i64 = false;
        }
        if s.parse::<f64>().is_err() || s.contains(['e', 'E']) {
            all_decimal = false;
        }
        if !looks_like_date(s) {
            all_date = false;
        }
        if !looks_like_datetime(s) {
            all_datetime = false;
        }
    }

    if non_empty == 0 {
        return "VARCHAR(255)".into();
    }
    if !has_leading_zero_code {
        if all_i32 {
            return "INT".into();
        }
        if all_i64 {
            return "BIGINT".into();
        }
        if all_decimal {
            return "DECIMAL(18, 4)".into();
        }
    }
    if all_date {
        return "DATE".into();
    }
    if all_datetime {
        return "DATETIME".into();
    }
    if max_chars <= 64 {
        "VARCHAR(128)".into()
    } else if max_chars <= 255 {
        "VARCHAR(255)".into()
    } else if max_chars <= 1024 {
        "VARCHAR(1024)".into()
    } else {
        "TEXT".into()
    }
}

pub fn infer_new_columns(headers: &[String], rows: &[Vec<String>]) -> Vec<NewColumnSpec> {
    let mut used = HashSet::<String>::new();
    let sample_limit = rows.len().min(200);
    headers
        .iter()
        .enumerate()
        .map(|(idx, header)| {
            let base = sanitize_identifier(header, &format!("col_{}", idx + 1));
            let mut unique = base.clone();
            let mut suffix = 2usize;
            while !used.insert(unique.to_ascii_lowercase()) {
                unique = format!("{base}_{suffix}");
                suffix += 1;
            }
            let samples: Vec<&str> = rows[..sample_limit]
                .iter()
                .filter_map(|r| r.get(idx).map(String::as_str))
                .collect();
            let sql_type = infer_column_type(&samples);
            NewColumnSpec {
                source_idx: idx,
                include: true,
                name: unique,
                sql_type,
                nullable: true,
            }
        })
        .collect()
}

pub fn auto_map_existing_columns(
    headers: &[String],
    target_columns: &[db::ColumnInfo],
) -> Vec<ExistingColumnMapping> {
    let mut used_targets = HashSet::<String>::new();
    headers
        .iter()
        .enumerate()
        .map(|(idx, header)| {
            let trimmed = header.trim();
            let sanitized = sanitize_identifier(trimmed, "");
            let matched = target_columns
                .iter()
                .find(|c| {
                    (c.name.eq_ignore_ascii_case(trimmed)
                        || (!sanitized.is_empty() && c.name.eq_ignore_ascii_case(&sanitized)))
                        && !used_targets.contains(&c.name.to_ascii_lowercase())
                })
                .map(|c| {
                    used_targets.insert(c.name.to_ascii_lowercase());
                    c.name.clone()
                });
            ExistingColumnMapping {
                source_idx: idx,
                source_name: header.clone(),
                target_column: matched,
            }
        })
        .collect()
}

pub fn build_create_table_sql(
    schema: &str,
    table: &str,
    cols: &[NewColumnSpec],
    add_auto_id: bool,
) -> Result<String, String> {
    let schema = schema.trim();
    let table = table.trim();
    if schema.is_empty() {
        return Err("Select a target database.".into());
    }
    if table.is_empty() {
        return Err("Table name cannot be empty.".into());
    }
    let included: Vec<&NewColumnSpec> = cols.iter().filter(|c| c.include).collect();
    if included.is_empty() {
        return Err("Include at least one column to create the table.".into());
    }
    let mut defs = Vec::new();
    if add_auto_id {
        let mut id_name = "id".to_owned();
        if included.iter().any(|c| c.name.eq_ignore_ascii_case("id")) {
            id_name = "_row_id".to_owned();
        }
        defs.push(format!(
            "    {} BIGINT UNSIGNED NOT NULL AUTO_INCREMENT",
            db::identifier(&id_name)
        ));
        for c in &included {
            let name = c.name.trim();
            if name.is_empty() {
                return Err("Included column name cannot be empty.".into());
            }
            let ty = if c.sql_type.trim().is_empty() {
                "VARCHAR(255)"
            } else {
                c.sql_type.trim()
            };
            let null_kw = if c.nullable { "NULL" } else { "NOT NULL" };
            defs.push(format!("    {} {ty} {null_kw}", db::identifier(name)));
        }
        defs.push(format!("    PRIMARY KEY ({})", db::identifier(&id_name)));
    } else {
        for c in &included {
            let name = c.name.trim();
            if name.is_empty() {
                return Err("Included column name cannot be empty.".into());
            }
            let ty = if c.sql_type.trim().is_empty() {
                "VARCHAR(255)"
            } else {
                c.sql_type.trim()
            };
            let null_kw = if c.nullable { "NULL" } else { "NOT NULL" };
            defs.push(format!("    {} {ty} {null_kw}", db::identifier(name)));
        }
    }
    Ok(format!(
        "CREATE TABLE {}.{} (\n{}\n) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4",
        db::identifier(schema),
        db::identifier(table),
        defs.join(",\n")
    ))
}

fn cell_to_mysql_value(raw: &str, empty_as_null: bool, literal_null: bool) -> Value {
    let trimmed = raw.trim();
    if (empty_as_null && trimmed.is_empty())
        || (literal_null && trimmed.eq_ignore_ascii_case("NULL"))
    {
        Value::NULL
    } else {
        Value::from(raw)
    }
}

pub fn run_import(
    opts: Opts,
    job: ImportJob,
    tx: Sender<ImportProgress>,
    wake: eframe::egui::Context,
) {
    let send = |msg: ImportProgress| {
        let _ = tx.send(msg);
        wake.request_repaint();
    };

    if job.mappings.is_empty() {
        send(ImportProgress::Fatal(
            "Map at least one column before importing.".into(),
        ));
        return;
    }

    let mut conn = match Conn::new(opts) {
        Ok(c) => c,
        Err(err) => {
            send(ImportProgress::Fatal(db::Failure::from(err).display_text()));
            return;
        }
    };

    let qualified_table = format!(
        "{}.{}",
        db::identifier(&job.schema),
        db::identifier(&job.table)
    );

    if job.target_mode == TargetMode::NewTable
        && let Some(ddl) = &job.create_table_sql
        && let Err(err) = conn.query_drop(ddl)
    {
        send(ImportProgress::Fatal(db::Failure::from(err).display_text()));
        return;
    }

    if job.target_mode == TargetMode::ExistingTable
        && job.import_mode == ImportMode::TruncateThenInsert
        && let Err(err) = conn.query_drop(format!("TRUNCATE TABLE {qualified_table}"))
    {
        send(ImportProgress::Fatal(db::Failure::from(err).display_text()));
        return;
    }

    let verb = match job.import_mode {
        ImportMode::Insert | ImportMode::TruncateThenInsert => "INSERT INTO",
        ImportMode::InsertIgnore => "INSERT IGNORE INTO",
        ImportMode::Replace => "REPLACE INTO",
    };
    let col_list = job
        .mappings
        .iter()
        .map(|(_, col)| db::identifier(col))
        .collect::<Vec<_>>()
        .join(", ");
    let single_placeholders = format!("({})", vec!["?"; job.mappings.len()].join(", "));
    let single_sql = format!("{verb} {qualified_table} ({col_list}) VALUES {single_placeholders}");

    let total = job.rows.len();
    let mut imported = 0usize;
    let mut failed = 0usize;
    let mut errors: Vec<String> = Vec::new();
    const BATCH_SIZE: usize = 200;

    send(ImportProgress::Running {
        imported: 0,
        failed: 0,
        total,
    });

    for (batch_idx, chunk) in job.rows.chunks(BATCH_SIZE).enumerate() {
        let row_base = batch_idx * BATCH_SIZE + 1;
        let placeholders = vec![single_placeholders.as_str(); chunk.len()].join(", ");
        let batch_sql = format!("{verb} {qualified_table} ({col_list}) VALUES {placeholders}");
        let mut params = Vec::with_capacity(chunk.len() * job.mappings.len());
        for row in chunk {
            for &(src_idx, _) in &job.mappings {
                let raw = row.get(src_idx).map_or("", String::as_str);
                params.push(cell_to_mysql_value(
                    raw,
                    job.empty_as_null,
                    job.literal_null_as_null,
                ));
            }
        }
        match conn.exec_drop(&batch_sql, params) {
            Ok(()) => {
                imported += chunk.len();
            }
            Err(batch_err) => {
                if !job.continue_on_error {
                    let msg = db::Failure::from(batch_err).display_text();
                    send(ImportProgress::Done {
                        imported,
                        failed: total.saturating_sub(imported),
                        total,
                        errors: vec![format!("Batch starting at row {row_base}: {msg}")],
                    });
                    return;
                }
                // Fall back to row-by-row inserts so valid rows still succeed.
                for (offset, row) in chunk.iter().enumerate() {
                    let row_params: Vec<Value> = job
                        .mappings
                        .iter()
                        .map(|&(src_idx, _)| {
                            let raw = row.get(src_idx).map_or("", String::as_str);
                            cell_to_mysql_value(raw, job.empty_as_null, job.literal_null_as_null)
                        })
                        .collect();
                    match conn.exec_drop(&single_sql, row_params) {
                        Ok(()) => imported += 1,
                        Err(row_err) => {
                            failed += 1;
                            if errors.len() < 20 {
                                errors.push(format!(
                                    "Row {}: {}",
                                    row_base + offset,
                                    db::Failure::from(row_err).display_text()
                                ));
                            }
                        }
                    }
                }
            }
        }
        send(ImportProgress::Running {
            imported,
            failed,
            total,
        });
    }

    send(ImportProgress::Done {
        imported,
        failed,
        total,
        errors,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn infers_mysql_types_and_builds_create_table_ddl() {
        let headers = vec![
            "编号".into(),
            "code".into(),
            "amount".into(),
            "created_at".into(),
            "remark".into(),
        ];
        let rows = vec![
            vec![
                "1".into(),
                "00123".into(),
                "19.50".into(),
                "2026-12-02 10:30:00".into(),
                "hello".into(),
            ],
            vec![
                "2".into(),
                "00456".into(),
                "88.00".into(),
                "2026-12-03 11:00:00".into(),
                "world".into(),
            ],
        ];
        let cols = infer_new_columns(&headers, &rows);
        assert_eq!(cols[0].sql_type, "INT");
        assert_eq!(cols[1].sql_type, "VARCHAR(128)"); // leading-zero preserved as string!
        assert_eq!(cols[2].sql_type, "DECIMAL(18, 4)");
        assert_eq!(cols[3].sql_type, "DATETIME");
        assert_eq!(cols[4].sql_type, "VARCHAR(128)");

        let ddl = build_create_table_sql("erow_biz", "imported_orders", &cols, true).unwrap();
        assert!(ddl.contains("CREATE TABLE `erow_biz`.`imported_orders`"));
        assert!(ddl.contains("`id` BIGINT UNSIGNED NOT NULL AUTO_INCREMENT"));
        assert!(ddl.contains("`amount` DECIMAL(18, 4) NULL"));
    }

    #[test]
    fn loads_csv_with_bom_and_auto_maps_existing_columns() {
        let path = std::env::temp_dir().join("dockline_import_test.csv");
        std::fs::write(
            &path,
            "\u{FEFF}User_ID,Name,Extra\n1,张三,foo\n2,李四,bar\n",
        )
        .unwrap();
        let loaded = load_file(&path, CsvDelimiter::Auto).unwrap();
        let _ = std::fs::remove_file(&path);

        assert!(!loaded.is_excel);
        let (headers, data_rows) = extract_headers_and_rows(&loaded.sheets[0], true);
        assert_eq!(headers, vec!["User_ID", "Name", "Extra"]);
        assert_eq!(data_rows.len(), 2);
        assert_eq!(data_rows[0], vec!["1", "张三", "foo"]);

        let target_cols = vec![
            db::ColumnInfo {
                name: "user_id".into(),
                ..Default::default()
            },
            db::ColumnInfo {
                name: "name".into(),
                ..Default::default()
            },
        ];
        let mapped = auto_map_existing_columns(&headers, &target_cols);
        assert_eq!(mapped[0].target_column.as_deref(), Some("user_id"));
        assert_eq!(mapped[1].target_column.as_deref(), Some("name"));
        assert_eq!(mapped[2].target_column, None);
    }
}
