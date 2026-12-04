use crate::db;
use mysql::{Conn, Value, prelude::Queryable};
use std::{
    fs::{self, File},
    io::{self, BufRead, BufReader, BufWriter, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Clone, Debug)]
pub struct BackupJob {
    pub schema: String,
    pub tables: Vec<String>,
    pub include_views: bool,
    pub include_routines: bool,
    pub include_triggers: bool,
    pub include_events: bool,
    pub include_structure: bool,
    pub include_data: bool,
    pub drop_if_exists: bool,
    pub disable_fk_checks: bool,
    pub batch_rows: usize,
    pub path: PathBuf,
}

#[derive(Clone, Debug)]
pub enum BackupProgress {
    Running {
        current_object: String,
        completed_objects: usize,
        total_objects: usize,
        rows_exported: usize,
    },
    Done {
        objects: usize,
        rows: usize,
        path: PathBuf,
        cancelled: bool,
    },
    Error(String),
}

#[derive(Clone, Debug)]
pub struct RestoreJob {
    pub path: PathBuf,
    pub default_schema: Option<String>,
    pub use_transaction: bool,
    pub continue_on_error: bool,
}

#[derive(Clone, Debug)]
pub enum RestoreProgress {
    Running {
        bytes_read: u64,
        total_bytes: u64,
        statements_ok: usize,
        statements_failed: usize,
    },
    Done {
        statements_ok: usize,
        statements_failed: usize,
        rolled_back: bool,
        cancelled: bool,
        errors: Vec<String>,
    },
    Fatal(String),
}

fn temp_backup_path(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_else(|| std::ffi::OsString::from("backup.sql"));
    name.push(format!(".{}.part", std::process::id()));
    path.with_file_name(name)
}

pub(crate) fn format_dump_value(value: Value, is_numeric: bool, is_binary: bool) -> String {
    match value {
        Value::NULL => "NULL".into(),
        Value::Bytes(bytes) if is_binary => {
            let mut text = String::with_capacity(3 + bytes.len() * 2);
            text.push_str("X'");
            for byte in &bytes {
                use std::fmt::Write as _;
                let _ = write!(text, "{byte:02X}");
            }
            text.push('\'');
            text
        }
        Value::Bytes(bytes) => {
            let text = String::from_utf8_lossy(&bytes);
            if is_numeric && db::is_sql_decimal_literal(&text) {
                text.into_owned()
            } else {
                db::format_sql_string(&text, false)
            }
        }
        Value::Int(v) => v.to_string(),
        Value::UInt(v) => v.to_string(),
        Value::Float(v) => {
            if v.is_finite() {
                v.to_string()
            } else {
                "NULL".into()
            }
        }
        Value::Double(v) => {
            if v.is_finite() {
                v.to_string()
            } else {
                "NULL".into()
            }
        }
        other => db::format_sql_string(&other.as_sql(true), false),
    }
}

pub fn run_backup(
    conn: &mut Conn,
    job: &BackupJob,
    cancel: &Arc<AtomicBool>,
    mut report: impl FnMut(BackupProgress),
) {
    let part = temp_backup_path(&job.path);
    let result = (|| -> Result<(usize, usize, bool), String> {
        let file = File::create(&part).map_err(|e| format!("Could not create backup file: {e}"))?;
        let mut out = BufWriter::with_capacity(256 * 1024, file);
        let schema_id = db::identifier(&job.schema);

        writeln!(out, "-- Dockline SQL Backup").map_err(|e| e.to_string())?;
        writeln!(out, "-- Schema: {}", job.schema).map_err(|e| e.to_string())?;
        writeln!(out, "SET NAMES utf8mb4;").map_err(|e| e.to_string())?;
        if job.disable_fk_checks {
            writeln!(out, "SET FOREIGN_KEY_CHECKS = 0;").map_err(|e| e.to_string())?;
        }
        writeln!(out, "CREATE DATABASE IF NOT EXISTS {schema_id};").map_err(|e| e.to_string())?;
        writeln!(out, "USE {schema_id};\n").map_err(|e| e.to_string())?;

        let views: Vec<String> = if job.include_views {
            conn.exec(
                "SELECT TABLE_NAME FROM INFORMATION_SCHEMA.VIEWS WHERE TABLE_SCHEMA = ? ORDER BY TABLE_NAME",
                (&job.schema,),
            )
            .unwrap_or_default()
        } else {
            Vec::new()
        };
        let routines: Vec<(String, String)> = if job.include_routines {
            conn.exec(
                "SELECT ROUTINE_TYPE, ROUTINE_NAME FROM INFORMATION_SCHEMA.ROUTINES WHERE ROUTINE_SCHEMA = ? ORDER BY ROUTINE_TYPE, ROUTINE_NAME",
                (&job.schema,),
            )
            .unwrap_or_default()
        } else {
            Vec::new()
        };
        let triggers: Vec<String> = if job.include_triggers {
            conn.exec(
                "SELECT TRIGGER_NAME FROM INFORMATION_SCHEMA.TRIGGERS WHERE TRIGGER_SCHEMA = ? ORDER BY TRIGGER_NAME",
                (&job.schema,),
            )
            .unwrap_or_default()
        } else {
            Vec::new()
        };
        let events: Vec<String> = if job.include_events {
            conn.exec(
                "SELECT EVENT_NAME FROM INFORMATION_SCHEMA.EVENTS WHERE EVENT_SCHEMA = ? ORDER BY EVENT_NAME",
                (&job.schema,),
            )
            .unwrap_or_default()
        } else {
            Vec::new()
        };

        let total_objects =
            job.tables.len() + views.len() + routines.len() + triggers.len() + events.len();
        let mut completed_objects = 0usize;
        let mut rows_exported = 0usize;
        let batch_size = job.batch_rows.clamp(1, 2000);

        for table in &job.tables {
            if cancel.load(Ordering::Relaxed) {
                return Ok((completed_objects, rows_exported, true));
            }
            report(BackupProgress::Running {
                current_object: table.clone(),
                completed_objects,
                total_objects,
                rows_exported,
            });
            let tbl_id = db::identifier(table);
            let qualified = format!("{schema_id}.{tbl_id}");
            writeln!(out, "-- ----------------------------").map_err(|e| e.to_string())?;
            writeln!(out, "-- Table: {table}").map_err(|e| e.to_string())?;
            writeln!(out, "-- ----------------------------").map_err(|e| e.to_string())?;
            if job.include_structure {
                if job.drop_if_exists {
                    writeln!(out, "DROP TABLE IF EXISTS {tbl_id};").map_err(|e| e.to_string())?;
                }
                let row: Option<(String, String)> = conn
                    .query_first(format!("SHOW CREATE TABLE {qualified}"))
                    .map_err(|e| format!("SHOW CREATE TABLE {table} failed: {e}"))?;
                if let Some((_, ddl)) = row {
                    writeln!(out, "{ddl};\n").map_err(|e| e.to_string())?;
                }
            }
            if job.include_data {
                let mut res = conn
                    .query_iter(format!("SELECT * FROM {qualified}"))
                    .map_err(|e| format!("SELECT * FROM {table} failed: {e}"))?;
                if let Some(set) = res.iter() {
                    let cols = set.columns();
                    let cols_slice = cols.as_ref();
                    let col_names: Vec<String> = cols_slice
                        .iter()
                        .map(|c| db::identifier(&c.name_str()))
                        .collect();
                    let col_flags: Vec<(bool, bool)> = cols_slice
                        .iter()
                        .map(|c| {
                            let is_bin = c.character_set() == 63
                                && matches!(
                                    c.column_type(),
                                    mysql::consts::ColumnType::MYSQL_TYPE_STRING
                                        | mysql::consts::ColumnType::MYSQL_TYPE_VAR_STRING
                                        | mysql::consts::ColumnType::MYSQL_TYPE_VARCHAR
                                        | mysql::consts::ColumnType::MYSQL_TYPE_BLOB
                                        | mysql::consts::ColumnType::MYSQL_TYPE_TINY_BLOB
                                        | mysql::consts::ColumnType::MYSQL_TYPE_MEDIUM_BLOB
                                        | mysql::consts::ColumnType::MYSQL_TYPE_LONG_BLOB
                                        | mysql::consts::ColumnType::MYSQL_TYPE_BIT
                                        | mysql::consts::ColumnType::MYSQL_TYPE_GEOMETRY
                                );
                            let is_num = !is_bin
                                && matches!(
                                    c.column_type(),
                                    mysql::consts::ColumnType::MYSQL_TYPE_TINY
                                        | mysql::consts::ColumnType::MYSQL_TYPE_SHORT
                                        | mysql::consts::ColumnType::MYSQL_TYPE_LONG
                                        | mysql::consts::ColumnType::MYSQL_TYPE_LONGLONG
                                        | mysql::consts::ColumnType::MYSQL_TYPE_INT24
                                        | mysql::consts::ColumnType::MYSQL_TYPE_FLOAT
                                        | mysql::consts::ColumnType::MYSQL_TYPE_DOUBLE
                                        | mysql::consts::ColumnType::MYSQL_TYPE_DECIMAL
                                        | mysql::consts::ColumnType::MYSQL_TYPE_NEWDECIMAL
                                );
                            (is_num, is_bin)
                        })
                        .collect();
                    let insert_prefix =
                        format!("INSERT INTO {tbl_id} ({}) VALUES", col_names.join(", "));
                    let mut in_batch = 0usize;
                    for raw_row in set {
                        if cancel.load(Ordering::Relaxed) {
                            return Ok((completed_objects, rows_exported, true));
                        }
                        let row = raw_row.map_err(|e| e.to_string())?;
                        let vals: Vec<String> = row
                            .unwrap()
                            .into_iter()
                            .enumerate()
                            .map(|(i, v)| {
                                let (num, bin) =
                                    col_flags.get(i).copied().unwrap_or((false, false));
                                format_dump_value(v, num, bin)
                            })
                            .collect();
                        if in_batch == 0 {
                            write!(out, "{insert_prefix}\n  ({})", vals.join(", "))
                                .map_err(|e| e.to_string())?;
                        } else {
                            write!(out, ",\n  ({})", vals.join(", ")).map_err(|e| e.to_string())?;
                        }
                        in_batch += 1;
                        rows_exported += 1;
                        if in_batch >= batch_size {
                            writeln!(out, ";").map_err(|e| e.to_string())?;
                            in_batch = 0;
                            if rows_exported.is_multiple_of(1000) {
                                report(BackupProgress::Running {
                                    current_object: table.clone(),
                                    completed_objects,
                                    total_objects,
                                    rows_exported,
                                });
                            }
                        }
                    }
                    if in_batch > 0 {
                        writeln!(out, ";\n").map_err(|e| e.to_string())?;
                    }
                }
            }
            completed_objects += 1;
        }

        for view in &views {
            if cancel.load(Ordering::Relaxed) {
                return Ok((completed_objects, rows_exported, true));
            }
            report(BackupProgress::Running {
                current_object: format!("VIEW {view}"),
                completed_objects,
                total_objects,
                rows_exported,
            });
            let id = db::identifier(view);
            if job.drop_if_exists {
                writeln!(out, "DROP VIEW IF EXISTS {id};").map_err(|e| e.to_string())?;
            }
            if let Ok(Some(row)) =
                conn.query_first::<mysql::Row, _>(format!("SHOW CREATE VIEW {schema_id}.{id}"))
                && let Some(ddl) = row.get::<String, _>(1)
            {
                writeln!(out, "{ddl};\n").map_err(|e| e.to_string())?;
            }
            completed_objects += 1;
        }

        for (rtype, rname) in &routines {
            if cancel.load(Ordering::Relaxed) {
                return Ok((completed_objects, rows_exported, true));
            }
            let kw = if rtype.eq_ignore_ascii_case("FUNCTION") {
                "FUNCTION"
            } else {
                "PROCEDURE"
            };
            let id = db::identifier(rname);
            if job.drop_if_exists {
                writeln!(out, "DROP {kw} IF EXISTS {id};").map_err(|e| e.to_string())?;
            }
            if let Ok(Some(row)) =
                conn.query_first::<mysql::Row, _>(format!("SHOW CREATE {kw} {schema_id}.{id}"))
                && let Some(ddl) = row.get::<String, _>(2)
            {
                writeln!(out, "DELIMITER $$\n{ddl}$$\nDELIMITER ;\n").map_err(|e| e.to_string())?;
            }
            completed_objects += 1;
        }

        for trig in &triggers {
            if cancel.load(Ordering::Relaxed) {
                return Ok((completed_objects, rows_exported, true));
            }
            let id = db::identifier(trig);
            if job.drop_if_exists {
                writeln!(out, "DROP TRIGGER IF EXISTS {id};").map_err(|e| e.to_string())?;
            }
            if let Ok(Some(row)) =
                conn.query_first::<mysql::Row, _>(format!("SHOW CREATE TRIGGER {schema_id}.{id}"))
                && let Some(ddl) = row.get::<String, _>(2)
            {
                writeln!(out, "DELIMITER $$\n{ddl}$$\nDELIMITER ;\n").map_err(|e| e.to_string())?;
            }
            completed_objects += 1;
        }

        for ev in &events {
            if cancel.load(Ordering::Relaxed) {
                return Ok((completed_objects, rows_exported, true));
            }
            let id = db::identifier(ev);
            if job.drop_if_exists {
                writeln!(out, "DROP EVENT IF EXISTS {id};").map_err(|e| e.to_string())?;
            }
            if let Ok(Some(row)) =
                conn.query_first::<mysql::Row, _>(format!("SHOW CREATE EVENT {schema_id}.{id}"))
                && let Some(ddl) = row.get::<String, _>(3)
            {
                writeln!(out, "DELIMITER $$\n{ddl}$$\nDELIMITER ;\n").map_err(|e| e.to_string())?;
            }
            completed_objects += 1;
        }

        if job.disable_fk_checks {
            writeln!(out, "SET FOREIGN_KEY_CHECKS = 1;").map_err(|e| e.to_string())?;
        }
        out.flush().map_err(|e| e.to_string())?;
        Ok((completed_objects, rows_exported, false))
    })();

    match result {
        Ok((objects, rows, true)) => {
            let _ = fs::remove_file(&part);
            report(BackupProgress::Done {
                objects,
                rows,
                path: job.path.clone(),
                cancelled: true,
            });
        }
        Ok((objects, rows, false)) => {
            if let Err(err) = fs::rename(&part, &job.path) {
                let _ = fs::remove_file(&part);
                report(BackupProgress::Error(format!(
                    "Could not finalize backup file: {err}"
                )));
            } else {
                report(BackupProgress::Done {
                    objects,
                    rows,
                    path: job.path.clone(),
                    cancelled: false,
                });
            }
        }
        Err(err) => {
            let _ = fs::remove_file(&part);
            report(BackupProgress::Error(err));
        }
    }
}

/// Streams arbitrarily large MySQL `.sql` scripts statement-by-statement with full awareness of
/// strings, comments, backticks, `/*! ... */` executable comments, and `DELIMITER` directives.
pub struct StreamingSqlReader<R: BufRead> {
    reader: R,
    delimiter: String,
    buf: String,
    bytes_read: u64,
    first_line: bool,
    eof: bool,
    // Persistent lexer state across lines
    in_quote: Option<u8>,
    in_block_comment: bool,
    in_exec_comment: bool,
    escape_next: bool,
}

impl<R: BufRead> StreamingSqlReader<R> {
    pub fn new(reader: R) -> Self {
        Self {
            reader,
            delimiter: ";".into(),
            buf: String::new(),
            bytes_read: 0,
            first_line: true,
            eof: false,
            in_quote: None,
            in_block_comment: false,
            in_exec_comment: false,
            escape_next: false,
        }
    }

    pub fn bytes_read(&self) -> u64 {
        self.bytes_read
    }

    pub fn next_statement(&mut self) -> io::Result<Option<String>> {
        let mut line = String::new();
        loop {
            if let Some(stmt) = self.extract_ready_statement() {
                if !stmt.trim().is_empty() && has_executable_body(&stmt) {
                    return Ok(Some(stmt));
                }
                continue;
            }
            if self.eof {
                let tail = std::mem::take(&mut self.buf);
                let trimmed = tail.trim();
                if !trimmed.is_empty() && has_executable_body(trimmed) {
                    return Ok(Some(trimmed.to_owned()));
                }
                return Ok(None);
            }
            line.clear();
            let n = self.reader.read_line(&mut line)?;
            if n == 0 {
                self.eof = true;
                continue;
            }
            self.bytes_read += n as u64;
            let raw_line = if self.first_line {
                self.first_line = false;
                line.strip_prefix('\u{FEFF}').unwrap_or(&line)
            } else {
                &line
            };
            // Check for top-level DELIMITER directive when outside quotes/comments and buffer is empty/whitespace
            if self.in_quote.is_none()
                && !self.in_block_comment
                && !self.in_exec_comment
                && self.buf.trim().is_empty()
                && let Some(new_delim) = parse_delimiter_directive(raw_line)
            {
                self.delimiter = new_delim;
                self.buf.clear();
                continue;
            }
            self.buf.push_str(raw_line);
        }
    }

    fn extract_ready_statement(&mut self) -> Option<String> {
        let bytes = self.buf.as_bytes();
        let delim = self.delimiter.as_bytes();
        if delim.is_empty() {
            return None;
        }
        let mut in_quote: Option<u8> = None;
        let mut in_block_comment = false;
        let mut in_exec_comment = false;
        let mut escape = false;
        let mut i = 0;

        while i < bytes.len() {
            let b = bytes[i];
            if let Some(q) = in_quote {
                if escape {
                    escape = false;
                } else if b == b'\\' && q != b'`' {
                    escape = true;
                } else if b == q {
                    if bytes.get(i + 1) == Some(&q) {
                        i += 1;
                    } else {
                        in_quote = None;
                    }
                }
                i += 1;
                continue;
            }
            if in_block_comment {
                if b == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    in_block_comment = false;
                    i += 2;
                } else {
                    i += 1;
                }
                continue;
            }
            if in_exec_comment && b == b'*' && bytes.get(i + 1) == Some(&b'/') {
                in_exec_comment = false;
                i += 2;
                continue;
            }
            // Line comments (`-- ` or `#`)
            if b == b'#'
                || (b == b'-'
                    && bytes.get(i + 1) == Some(&b'-')
                    && bytes
                        .get(i + 2)
                        .is_none_or(|c| c.is_ascii_whitespace() || c.is_ascii_control()))
            {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            // Block comments vs MySQL executable comments `/*!`
            if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
                if bytes.get(i + 2) == Some(&b'!') {
                    in_exec_comment = true;
                    i += 3;
                } else {
                    in_block_comment = true;
                    i += 2;
                }
                continue;
            }
            if matches!(b, b'\'' | b'"' | b'`') {
                in_quote = Some(b);
                i += 1;
                continue;
            }
            // Check delimiter match at current position
            if bytes[i..].starts_with(delim) {
                let stmt = self.buf[..i].trim().to_owned();
                let rest = self.buf[i + delim.len()..].to_owned();
                self.buf = rest;
                self.in_quote = None;
                self.in_block_comment = false;
                self.in_exec_comment = false;
                self.escape_next = false;
                return Some(stmt);
            }
            i += 1;
        }
        self.in_quote = in_quote;
        self.in_block_comment = in_block_comment;
        self.in_exec_comment = in_exec_comment;
        self.escape_next = escape;
        None
    }
}

fn parse_delimiter_directive(line: &str) -> Option<String> {
    let trimmed = line.trim();
    let rest = trimmed
        .get(..9)
        .filter(|p| p.eq_ignore_ascii_case("DELIMITER"))
        .and_then(|_| trimmed.get(9..))?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let delim = rest.split_whitespace().next()?;
    (!delim.is_empty()).then(|| delim.to_owned())
}

fn has_executable_body(stmt: &str) -> bool {
    crate::sql::lex(stmt)
        .iter()
        .any(|t| t.kind != crate::sql::Kind::Comment || t.text.starts_with("/*!"))
}

pub fn run_restore(
    conn: &mut Conn,
    job: &RestoreJob,
    cancel: &Arc<AtomicBool>,
    mut report: impl FnMut(RestoreProgress),
) {
    let meta = match fs::metadata(&job.path) {
        Ok(m) => m,
        Err(e) => {
            report(RestoreProgress::Fatal(format!(
                "Could not open SQL script: {e}"
            )));
            return;
        }
    };
    let total_bytes = meta.len();
    let file = match File::open(&job.path) {
        Ok(f) => f,
        Err(e) => {
            report(RestoreProgress::Fatal(format!(
                "Could not open SQL script: {e}"
            )));
            return;
        }
    };

    if let Some(schema) = &job.default_schema
        && !schema.is_empty()
        && let Err(e) = conn.query_drop(format!("USE {};", db::identifier(schema)))
    {
        report(RestoreProgress::Fatal(format!(
            "Could not select schema `{schema}`: {e}"
        )));
        return;
    }

    let in_tx = if job.use_transaction {
        match conn.query_drop("START TRANSACTION") {
            Ok(()) => true,
            Err(e) => {
                report(RestoreProgress::Fatal(format!(
                    "Could not start transaction: {e}"
                )));
                return;
            }
        }
    } else {
        false
    };

    let mut reader = StreamingSqlReader::new(BufReader::with_capacity(256 * 1024, file));
    let mut ok = 0usize;
    let mut failed = 0usize;
    let mut errors = Vec::new();
    let mut cancelled = false;
    let mut aborted = false;

    loop {
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            break;
        }
        match reader.next_statement() {
            Ok(Some(stmt)) => {
                match conn.query_drop(&stmt) {
                    Ok(()) => ok += 1,
                    Err(err) => {
                        failed += 1;
                        if errors.len() < 30 {
                            let preview: String = stmt.chars().take(80).collect();
                            errors.push(format!("#{}: {err} ({preview}…)", ok + failed));
                        }
                        if !job.continue_on_error {
                            aborted = true;
                            break;
                        }
                    }
                }
                if (ok + failed).is_multiple_of(25) {
                    report(RestoreProgress::Running {
                        bytes_read: reader.bytes_read(),
                        total_bytes,
                        statements_ok: ok,
                        statements_failed: failed,
                    });
                }
            }
            Ok(None) => break,
            Err(err) => {
                failed += 1;
                errors.push(format!("I/O error reading script: {err}"));
                aborted = true;
                break;
            }
        }
    }

    let mut rolled_back = false;
    if in_tx {
        if cancelled || aborted {
            let _ = conn.query_drop("ROLLBACK");
            rolled_back = true;
        } else if let Err(err) = conn.query_drop("COMMIT") {
            let _ = conn.query_drop("ROLLBACK");
            rolled_back = true;
            errors.push(format!("COMMIT failed: {err}"));
        }
    }

    report(RestoreProgress::Done {
        statements_ok: ok,
        statements_failed: failed,
        rolled_back,
        cancelled,
        errors,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streams_large_mysql_scripts_with_delimiters_comments_and_escaped_quotes() {
        let script = "\u{FEFF}-- Header comment\n/*!40101 SET NAMES utf8mb4 */;\nINSERT INTO t VALUES (1, 'semi;colon\\'s;here');\nDELIMITER $$\nCREATE PROCEDURE p()\nBEGIN\n  SELECT 'a;b';\n  SELECT 2;\nEND$$\nDELIMITER ;\n-- trailing comment only\n";
        let mut reader = StreamingSqlReader::new(io::Cursor::new(script.as_bytes()));
        let mut stmts = Vec::new();
        while let Some(s) = reader.next_statement().unwrap() {
            stmts.push(s);
        }
        assert_eq!(stmts.len(), 3, "{stmts:?}");
        assert!(
            stmts[0].contains("/*!40101 SET NAMES utf8mb4 */"),
            "unexpected stmt[0]: {:?}",
            stmts[0]
        );
        assert!(stmts[1].contains("'semi;colon\\'s;here'"));
        assert!(stmts[2].contains("CREATE PROCEDURE p()"));
        assert!(stmts[2].contains("SELECT 'a;b';"));
    }
}
