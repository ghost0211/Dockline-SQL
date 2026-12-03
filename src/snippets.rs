use crate::{db, profiles, sql};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::PathBuf,
};

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct SavedSnippet {
    pub id: String,
    pub title: String,
    pub folder: String,
    pub tags: Vec<String>,
    pub sql: String,
    pub is_snippet: bool,
    pub description: String,
}

#[derive(Clone, Debug, Default)]
pub struct ParamValue {
    pub text: String,
    pub quote_as_string: bool,
}

pub fn path() -> PathBuf {
    profiles::path().with_file_name("snippets.json")
}

pub fn load() -> Result<Vec<SavedSnippet>, String> {
    let target = path();
    match fs::read(&target) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| e.to_string()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(err) => Err(err.to_string()),
    }
}

pub fn save(items: &[SavedSnippet]) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(items).map_err(|e| e.to_string())?;
    profiles::write_atomic(&path(), &bytes).map_err(|e| e.to_string())
}

pub fn starter_templates() -> Vec<SavedSnippet> {
    vec![
        SavedSnippet {
            id: profiles::new_id(),
            title: "Top largest tables in schema".into(),
            folder: "Diagnostics".into(),
            tags: vec!["size".into(), "innodb".into()],
            sql: "SELECT TABLE_NAME, TABLE_ROWS,\n       ROUND(DATA_LENGTH / 1024 / 1024, 2) AS data_mb,\n       ROUND(INDEX_LENGTH / 1024 / 1024, 2) AS index_mb\nFROM information_schema.TABLES\nWHERE TABLE_SCHEMA = :schema_name\nORDER BY DATA_LENGTH + INDEX_LENGTH DESC\nLIMIT :row_limit;\n".into(),
            is_snippet: false,
            description: "Inspect top tables by disk footprint".into(),
        },
        SavedSnippet {
            id: profiles::new_id(),
            title: "Active InnoDB lock waits".into(),
            folder: "Diagnostics".into(),
            tags: vec!["locks".into(), "trx".into()],
            sql: "SELECT r.trx_id AS waiting_trx,\n       r.trx_mysql_thread_id AS waiting_pid,\n       r.trx_query AS waiting_query,\n       b.trx_id AS blocking_trx,\n       b.trx_mysql_thread_id AS blocking_pid,\n       b.trx_query AS blocking_query\nFROM performance_schema.data_lock_waits w\nJOIN information_schema.INNODB_TRX b ON b.trx_id = w.BLOCKING_ENGINE_TRANSACTION_ID\nJOIN information_schema.INNODB_TRX r ON r.trx_id = w.REQUESTING_ENGINE_TRANSACTION_ID;\n".into(),
            is_snippet: false,
            description: "Find blocking and waiting InnoDB transactions".into(),
        },
        SavedSnippet {
            id: profiles::new_id(),
            title: "Paginated date range query".into(),
            folder: "Templates".into(),
            tags: vec!["select".into(), "date".into()],
            sql: "SELECT *\nFROM ${table_name}\nWHERE created_at >= :start_date\n  AND created_at < :end_date\nORDER BY id DESC\nLIMIT :page_size;\n".into(),
            is_snippet: true,
            description: "Parameterized date-range template".into(),
        },
    ]
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ParamOccurrence {
    start: usize,
    end: usize,
    name: String,
    braced: bool,
}

fn find_param_occurrences(input: &str) -> Vec<ParamOccurrence> {
    let tokens = sql::lex(input);
    let mut ignored_spans: Vec<(usize, usize)> = Vec::new();
    for t in &tokens {
        if matches!(
            t.kind,
            sql::Kind::String | sql::Kind::Comment | sql::Kind::Identifier
        ) {
            ignored_spans.push((t.start, t.end()));
        }
    }
    let is_ignored = |pos: usize| {
        ignored_spans
            .binary_search_by(|&(s, e)| {
                if pos < s {
                    std::cmp::Ordering::Greater
                } else if pos >= e {
                    std::cmp::Ordering::Less
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .is_ok()
    };

    let bytes = input.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if is_ignored(i) {
            i += 1;
            continue;
        }
        // Match `${param_name}`
        if bytes[i] == b'$' && bytes.get(i + 1) == Some(&b'{') {
            let name_start = i + 2;
            let mut j = name_start;
            while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                j += 1;
            }
            if j > name_start
                && bytes.get(j) == Some(&b'}')
                && (bytes[name_start].is_ascii_alphabetic() || bytes[name_start] == b'_')
            {
                out.push(ParamOccurrence {
                    start: i,
                    end: j + 1,
                    name: input[name_start..j].to_owned(),
                    braced: true,
                });
                i = j + 1;
                continue;
            }
        }
        // Match `:param_name` (avoid `:=`, `::`, or `foo:bar`)
        if bytes[i] == b':' {
            let prev_ok = i == 0
                || !(bytes[i - 1].is_ascii_alphanumeric()
                    || bytes[i - 1] == b'_'
                    || bytes[i - 1] == b':'
                    || bytes[i - 1] == b'@');
            let next = bytes.get(i + 1).copied();
            if prev_ok && next.is_some_and(|b| b.is_ascii_alphabetic() || b == b'_') {
                let name_start = i + 1;
                let mut j = name_start + 1;
                while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                    j += 1;
                }
                out.push(ParamOccurrence {
                    start: i,
                    end: j,
                    name: input[name_start..j].to_owned(),
                    braced: false,
                });
                i = j;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// Extracts unique named SQL parameters (`:name` or `${name}`) in order of first appearance,
/// ignoring string literals, comments, backticked identifiers, `:=`, and timestamps.
pub fn extract_sql_params(input: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut names = Vec::new();
    for occ in find_param_occurrences(input) {
        if seen.insert(occ.name.clone()) {
            names.push(occ.name);
        }
    }
    names
}

pub fn format_param_value(val: &ParamValue, no_backslash_escapes: bool) -> String {
    let trimmed = val.text.trim();
    if !val.quote_as_string {
        return val.text.clone();
    }
    if trimmed.eq_ignore_ascii_case("NULL") {
        return "NULL".into();
    }
    if db::is_sql_decimal_literal(trimmed) {
        return trimmed.to_owned();
    }
    db::format_sql_string(&val.text, no_backslash_escapes)
}

pub fn substitute_sql_params(
    input: &str,
    values: &HashMap<String, ParamValue>,
    no_backslash_escapes: bool,
) -> String {
    let occurrences = find_param_occurrences(input);
    if occurrences.is_empty() {
        return input.to_owned();
    }
    let mut out = String::with_capacity(input.len() + 64);
    let mut cursor = 0;
    for occ in occurrences {
        out.push_str(&input[cursor..occ.start]);
        if let Some(val) = values.get(&occ.name) {
            if occ.braced && !val.quote_as_string {
                out.push_str(&val.text);
            } else {
                out.push_str(&format_param_value(val, no_backslash_escapes));
            }
        } else {
            out.push_str(&input[occ.start..occ.end]);
        }
        cursor = occ.end;
    }
    out.push_str(&input[cursor..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_and_substitutes_sql_params_ignoring_strings_comments_and_assign() {
        let sql = "SET @x := 1;\n-- :ignored_comment\nSELECT * FROM ${tbl} WHERE created_at >= '2026-01-01 10:00:00' AND user_id = :uid AND status = :status AND owner = :uid;";
        assert_eq!(extract_sql_params(sql), vec!["tbl", "uid", "status"]);

        let mut vals = HashMap::new();
        vals.insert(
            "tbl".into(),
            ParamValue {
                text: "`orders`".into(),
                quote_as_string: false,
            },
        );
        vals.insert(
            "uid".into(),
            ParamValue {
                text: "42".into(),
                quote_as_string: true,
            },
        );
        vals.insert(
            "status".into(),
            ParamValue {
                text: "paid's".into(),
                quote_as_string: true,
            },
        );
        let rendered = substitute_sql_params(sql, &vals, false);
        assert!(rendered.contains("FROM `orders`"));
        assert!(rendered.contains("user_id = 42"));
        assert!(rendered.contains("status = 'paid''s'"));
        assert!(rendered.contains("owner = 42"));
        assert!(rendered.contains("'2026-01-01 10:00:00'"));
        assert!(rendered.contains("-- :ignored_comment"));
    }
}
