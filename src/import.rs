use crate::{db, excel};
use mysql::{Conn, Opts, Value, prelude::Queryable};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::Sender,
    },
};

const MAX_IMPORT_FILE_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CsvEncoding {
    #[default]
    Auto,
    Utf8,
    Gbk,
}

impl CsvEncoding {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Utf8, Self::Gbk];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto (UTF-8 / GBK)",
            Self::Utf8 => "UTF-8",
            Self::Gbk => "GB18030 / GBK",
        }
    }
}

#[cfg(windows)]
fn decode_windows_codepage(bytes: &[u8], codepage: u32, strict: bool) -> Result<String, String> {
    if bytes.is_empty() {
        return Ok(String::new());
    }
    const MB_ERR_INVALID_CHARS: u32 = 0x0000_0008;
    unsafe extern "system" {
        fn MultiByteToWideChar(
            code_page: u32,
            flags: u32,
            multi_byte_str: *const u8,
            multi_byte_len: i32,
            wide_char_str: *mut u16,
            wide_char_len: i32,
        ) -> i32;
    }
    let len = i32::try_from(bytes.len()).map_err(|_| "File is too large to decode.".to_owned())?;
    let flags = if strict { MB_ERR_INVALID_CHARS } else { 0 };
    let needed = unsafe {
        MultiByteToWideChar(
            codepage,
            flags,
            bytes.as_ptr(),
            len,
            std::ptr::null_mut(),
            0,
        )
    };
    if needed <= 0 {
        return Err(format!(
            "Failed to decode file using Windows code page {codepage}."
        ));
    }
    let mut wide = vec![0u16; needed as usize];
    let written = unsafe {
        MultiByteToWideChar(
            codepage,
            flags,
            bytes.as_ptr(),
            len,
            wide.as_mut_ptr(),
            needed,
        )
    };
    if written <= 0 {
        return Err(format!(
            "Failed to decode file using Windows code page {codepage}."
        ));
    }
    Ok(String::from_utf16_lossy(&wide[..written as usize]))
}

fn decode_csv_bytes(raw: &[u8], encoding: CsvEncoding) -> Result<(String, &'static str), String> {
    if let Some(rest) = raw.strip_prefix(b"\xEF\xBB\xBF") {
        let text = std::str::from_utf8(rest)
            .map_err(|_| "File has a UTF-8 BOM but contains invalid UTF-8 bytes.".to_owned())?;
        return Ok((text.to_owned(), "UTF-8 (BOM)"));
    }
    if let Some(rest) = raw.strip_prefix(b"\xFF\xFE") {
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        return Ok((String::from_utf16_lossy(&units), "UTF-16 LE"));
    }
    if let Some(rest) = raw.strip_prefix(b"\xFE\xFF") {
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_be_bytes(c))
            .collect();
        return Ok((String::from_utf16_lossy(&units), "UTF-16 BE"));
    }
    match encoding {
        CsvEncoding::Utf8 => {
            let text = std::str::from_utf8(raw).map_err(|_| {
                "File is not valid UTF-8. Try switching CSV encoding to Auto or GB18030 / GBK."
                    .to_owned()
            })?;
            Ok((text.to_owned(), "UTF-8"))
        }
        CsvEncoding::Gbk => {
            #[cfg(windows)]
            {
                let text = decode_windows_codepage(raw, 54936, true)
                    .or_else(|_| decode_windows_codepage(raw, 936, false))?;
                Ok((text, "GB18030 / GBK"))
            }
            #[cfg(not(windows))]
            {
                Err("GBK decoding is only supported on Windows.".into())
            }
        }
        CsvEncoding::Auto => {
            if let Ok(text) = std::str::from_utf8(raw) {
                return Ok((text.to_owned(), "UTF-8"));
            }
            #[cfg(windows)]
            {
                if let Ok(text) = decode_windows_codepage(raw, 54936, true) {
                    return Ok((text, "GB18030"));
                }
                if let Ok(text) = decode_windows_codepage(raw, 936, true) {
                    return Ok((text, "GBK"));
                }
            }
            Err(
                "Could not decode CSV as UTF-8 or GB18030/GBK. Save the file as UTF-8 or select its encoding explicitly."
                    .into(),
            )
        }
    }
}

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
    pub detected_encoding: Option<&'static str>,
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
    pub rows: Arc<[Vec<String>]>,
    pub empty_as_null: bool,
    pub literal_null_as_null: bool,
    pub continue_on_error: bool,
    pub use_transaction: bool,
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
        rolled_back: bool,
        cancelled: bool,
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

#[cfg(test)]
pub fn load_file(path: &Path, delimiter: CsvDelimiter) -> Result<LoadedFile, String> {
    load_file_with_encoding(path, delimiter, CsvEncoding::Auto)
}

pub fn load_file_with_encoding(
    path: &Path,
    delimiter: CsvDelimiter,
    encoding: CsvEncoding,
) -> Result<LoadedFile, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("Could not inspect file: {e}"))?;
    if meta.len() > MAX_IMPORT_FILE_BYTES {
        return Err(format!(
            "File is {:.1} MiB, which exceeds the 256 MiB import limit.",
            meta.len() as f64 / (1024.0 * 1024.0)
        ));
    }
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
            detected_encoding: None,
            sheets,
        });
    }

    let raw = std::fs::read(path).map_err(|e| format!("Could not read file: {e}"))?;
    let (text, detected) = decode_csv_bytes(&raw, encoding)?;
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
        detected_encoding: Some(detected),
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
    let candidate = if cleaned.is_empty() {
        fallback.to_owned()
    } else if cleaned.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        format!("c_{cleaned}")
    } else {
        cleaned
    };
    candidate.chars().take(60).collect()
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
        && b[..19].is_ascii()
        && looks_like_date(&s[..10])
        && matches!(b[10], b' ' | b'T')
        && b[11..13].iter().all(u8::is_ascii_digit)
        && b[13] == b':'
        && b[14..16].iter().all(u8::is_ascii_digit)
        && b[16] == b':'
        && b[17..19].iter().all(u8::is_ascii_digit)
}

fn decimal_digits(s: &str) -> Option<(usize, usize)> {
    let unsigned = s
        .strip_prefix('-')
        .or_else(|| s.strip_prefix('+'))
        .unwrap_or(s);
    if unsigned.is_empty() {
        return None;
    }
    let (int_part, frac_part) = match unsigned.split_once('.') {
        Some((i, f)) => (i, f),
        None => (unsigned, ""),
    };
    if (int_part.is_empty() && frac_part.is_empty())
        || !int_part.bytes().all(|b| b.is_ascii_digit())
        || !frac_part.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let int_digits = int_part.trim_start_matches('0').len().max(1);
    Some((int_digits, frac_part.len()))
}

fn infer_column_type<'a>(samples: impl Iterator<Item = &'a str>) -> String {
    let mut non_empty = 0usize;
    let mut all_i32 = true;
    let mut all_i64 = true;
    let mut all_decimal = true;
    let mut all_date = true;
    let mut all_datetime = true;
    let mut has_leading_zero_code = false;
    let mut max_chars = 0usize;
    let mut max_int_digits = 0usize;
    let mut max_frac_digits = 0usize;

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
        if all_i32 && s.parse::<i32>().is_err() {
            all_i32 = false;
        }
        if all_i64 && s.parse::<i64>().is_err() {
            all_i64 = false;
        }
        if all_decimal {
            if let Some((i_d, f_d)) = decimal_digits(s) {
                max_int_digits = max_int_digits.max(i_d);
                max_frac_digits = max_frac_digits.max(f_d);
            } else {
                all_decimal = false;
            }
        }
        if all_date && !looks_like_date(s) {
            all_date = false;
        }
        if all_datetime && !looks_like_datetime(s) {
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
            let scale = max_frac_digits.clamp(4, 30);
            let precision = (max_int_digits + scale).clamp(18, 65);
            if max_int_digits + scale <= 65 {
                return format!("DECIMAL({precision}, {scale})");
            }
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
    headers
        .iter()
        .enumerate()
        .map(|(idx, header)| {
            let base = sanitize_identifier(header, &format!("col_{}", idx + 1));
            let mut unique = base.clone();
            let mut suffix = 2usize;
            while !used.insert(unique.to_ascii_lowercase()) {
                let tail = format!("_{suffix}");
                let prefix: String = base
                    .chars()
                    .take(60usize.saturating_sub(tail.len()))
                    .collect();
                unique = format!("{prefix}{tail}");
                suffix += 1;
            }
            let sql_type =
                infer_column_type(rows.iter().filter_map(|r| r.get(idx).map(String::as_str)));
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
    cancel: Arc<AtomicBool>,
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

    let in_tx = if job.use_transaction {
        if let Err(err) = conn.query_drop("START TRANSACTION") {
            send(ImportProgress::Fatal(db::Failure::from(err).display_text()));
            return;
        }
        true
    } else {
        false
    };

    if job.target_mode == TargetMode::ExistingTable
        && job.import_mode == ImportMode::TruncateThenInsert
    {
        // Use DELETE inside a transaction so failures or cancellations roll back cleanly
        // instead of TRUNCATE TABLE's implicit commit leaving an empty table.
        let clear_sql = if in_tx {
            format!("DELETE FROM {qualified_table}")
        } else {
            format!("TRUNCATE TABLE {qualified_table}")
        };
        if let Err(err) = conn.query_drop(clear_sql) {
            if in_tx {
                let _ = conn.query_drop("ROLLBACK");
            }
            send(ImportProgress::Fatal(db::Failure::from(err).display_text()));
            return;
        }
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
        if cancel.load(Ordering::Relaxed) {
            let rolled_back = in_tx && conn.query_drop("ROLLBACK").is_ok();
            send(ImportProgress::Done {
                imported: if rolled_back { 0 } else { imported },
                failed: total.saturating_sub(if rolled_back { 0 } else { imported }),
                total,
                rolled_back,
                cancelled: true,
                errors: vec!["Import cancelled by user.".into()],
            });
            return;
        }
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
                    let rolled_back = in_tx && conn.query_drop("ROLLBACK").is_ok();
                    send(ImportProgress::Done {
                        imported: if rolled_back { 0 } else { imported },
                        failed: total.saturating_sub(if rolled_back { 0 } else { imported }),
                        total,
                        rolled_back,
                        cancelled: false,
                        errors: vec![format!("Batch starting at row {row_base}: {msg}")],
                    });
                    return;
                }
                // Fall back to row-by-row inserts so valid rows still succeed.
                for (offset, row) in chunk.iter().enumerate() {
                    if cancel.load(Ordering::Relaxed) {
                        let rolled_back = in_tx && conn.query_drop("ROLLBACK").is_ok();
                        send(ImportProgress::Done {
                            imported: if rolled_back { 0 } else { imported },
                            failed: total.saturating_sub(if rolled_back { 0 } else { imported }),
                            total,
                            rolled_back,
                            cancelled: true,
                            errors: vec!["Import cancelled by user.".into()],
                        });
                        return;
                    }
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

    if in_tx && let Err(err) = conn.query_drop("COMMIT") {
        let _ = conn.query_drop("ROLLBACK");
        send(ImportProgress::Fatal(format!(
            "Failed to commit import transaction: {}",
            db::Failure::from(err).display_text()
        )));
        return;
    }

    send(ImportProgress::Done {
        imported,
        failed,
        total,
        rolled_back: false,
        cancelled: false,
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

    #[test]
    fn handles_multibyte_utf8_full_row_scan_dynamic_decimal_and_long_identifiers() {
        // Regression test: >= 19 bytes of CJK text must not panic inside looks_like_datetime
        let headers = vec!["title".into(), "mixed".into(), "precise".into()];
        let mut rows: Vec<Vec<String>> = (0..250)
            .map(|i| {
                vec![
                    "这是一个超过十九字节的中文描述文本".into(),
                    i.to_string(),
                    "1234567890123456.123456".into(),
                ]
            })
            .collect();
        // Put a non-integer string past row 200 to verify full-dataset inference
        rows[240][1] = "not_an_int".into();

        let cols = infer_new_columns(&headers, &rows);
        assert_eq!(cols[0].sql_type, "VARCHAR(128)");
        assert_eq!(cols[1].sql_type, "VARCHAR(128)");
        assert_eq!(cols[2].sql_type, "DECIMAL(22, 6)");

        // Digit-prefixed identifier longer than 60 chars must stay <= 60 chars
        let long_digit_name = format!("1{}", "a".repeat(70));
        let sanitized = sanitize_identifier(&long_digit_name, "col");
        assert!(sanitized.starts_with("c_"));
        assert!(sanitized.chars().count() <= 60);

        #[cfg(windows)]
        {
            // GBK bytes for "姓名,年龄\r\n张三,30\r\n"
            let gbk_bytes: &[u8] = &[
                0xD0, 0xD5, 0xC3, 0xFB, b',', 0xC4, 0xEA, 0xC1, 0xE4, b'\r', b'\n', 0xD5, 0xC5,
                0xC8, 0xFD, b',', b'3', b'0', b'\r', b'\n',
            ];
            let path = std::env::temp_dir().join("dockline_gbk_test.csv");
            std::fs::write(&path, gbk_bytes).unwrap();
            let loaded =
                load_file_with_encoding(&path, CsvDelimiter::Auto, CsvEncoding::Auto).unwrap();
            let _ = std::fs::remove_file(&path);
            assert_eq!(loaded.sheets[0].rows[0], vec!["姓名", "年龄"]);
            assert_eq!(loaded.sheets[0].rows[1], vec!["张三", "30"]);
        }
    }
}
