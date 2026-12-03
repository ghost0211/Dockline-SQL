pub mod completion;
pub mod navigation;

use crate::preferences::{CommaStyle, KeywordCase, ListLayout, SqlFormat};
use sqlparser::{dialect::MySqlDialect, parser::Parser};
use std::{
    collections::HashSet,
    hash::{Hash, Hasher},
    ops::Range,
    sync::OnceLock,
};

pub const INTERACTIVE_LIMIT: usize = 256 * 1024;

pub const KEYWORDS: &str = "SELECT FROM WHERE AS DISTINCT ALL JOIN INNER LEFT RIGHT OUTER CROSS NATURAL ON USING AND OR NOT IN IS NULL TRUE FALSE LIKE REGEXP BETWEEN EXISTS CASE WHEN THEN ELSE END GROUP BY HAVING ORDER ASC DESC LIMIT OFFSET UNION INTERSECT EXCEPT WITH RECURSIVE OVER PARTITION ROWS RANGE WINDOW INSERT INTO VALUES VALUE UPDATE SET DELETE REPLACE IGNORE DUPLICATE KEY CREATE ALTER DROP TRUNCATE RENAME ADD MODIFY CHANGE TABLE VIEW DATABASE SCHEMA INDEX UNIQUE PRIMARY FOREIGN REFERENCES CONSTRAINT DEFAULT AUTO_INCREMENT IF CHECK GENERATED ALWAYS VIRTUAL STORED UNSIGNED COLLATE CHARACTER CHARSET ENGINE PROCEDURE FUNCTION RETURNS TRIGGER EVENT BEFORE AFTER FOR EACH ROW BEGIN DECLARE RETURN CALL SHOW DESCRIBE EXPLAIN ANALYZE USE START TRANSACTION COMMIT ROLLBACK SAVEPOINT LOCK UNLOCK GRANT REVOKE CASCADE RESTRICT TEMPORARY PREPARE EXECUTE DEALLOCATE INTERVAL DIV MOD XOR ASCENDING SEPARATOR STRAIGHT_JOIN FORCE OUTFILE INFILE LOCAL LOAD DATA";
pub const TYPES: &str = "INT INTEGER BIGINT SMALLINT TINYINT MEDIUMINT DECIMAL NUMERIC FLOAT DOUBLE REAL BIT BOOLEAN BOOL CHAR VARCHAR TEXT TINYTEXT MEDIUMTEXT LONGTEXT BINARY VARBINARY BLOB TINYBLOB MEDIUMBLOB LONGBLOB DATE DATETIME TIMESTAMP TIME YEAR JSON ENUM SET GEOMETRY";
pub const FUNCTIONS: &str = "ABS AVG CAST CEIL COALESCE CONCAT CONCAT_WS CONVERT COUNT CURDATE CURRENT_DATE CURRENT_TIMESTAMP CURRENT_USER DATABASE DATE_ADD DATE_FORMAT DATE_SUB DATEDIFF DAY DENSE_RANK FLOOR FORMAT GROUP_CONCAT IF IFNULL JSON_ARRAY JSON_ARRAYAGG JSON_CONTAINS JSON_EXTRACT JSON_OBJECT JSON_OBJECTAGG JSON_UNQUOTE LAG LAST_INSERT_ID LEAD LEFT LENGTH LOWER LPAD LTRIM MAX MIN MOD MONTH NOW NULLIF RANK REPLACE RIGHT ROUND ROW_NUMBER RPAD RTRIM STR_TO_DATE SUBSTR SUBSTRING SUM TIMESTAMPDIFF TRIM UPPER UUID VERSION YEAR";

#[derive(Clone, Copy, Debug)]
struct AsciiWord<'a>(&'a str);

impl PartialEq for AsciiWord<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.0.eq_ignore_ascii_case(other.0)
    }
}

impl Eq for AsciiWord<'_> {}

impl Hash for AsciiWord<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        for &b in self.0.as_bytes() {
            state.write_u8(b.to_ascii_uppercase());
        }
    }
}

fn word_set(list: &'static str) -> HashSet<AsciiWord<'static>> {
    list.split_ascii_whitespace().map(AsciiWord).collect()
}

pub fn is_keyword(word: &str) -> bool {
    static SET: OnceLock<HashSet<AsciiWord<'static>>> = OnceLock::new();
    SET.get_or_init(|| word_set(KEYWORDS))
        .contains(&AsciiWord(word))
}

pub fn is_type(word: &str) -> bool {
    static SET: OnceLock<HashSet<AsciiWord<'static>>> = OnceLock::new();
    SET.get_or_init(|| word_set(TYPES))
        .contains(&AsciiWord(word))
}

pub fn is_function(word: &str) -> bool {
    static SET: OnceLock<HashSet<AsciiWord<'static>>> = OnceLock::new();
    SET.get_or_init(|| word_set(FUNCTIONS))
        .contains(&AsciiWord(word))
}

pub fn in_words(word: &str, list: &str) -> bool {
    if std::ptr::eq(list, KEYWORDS) {
        return is_keyword(word);
    }
    if std::ptr::eq(list, TYPES) {
        return is_type(word);
    }
    if std::ptr::eq(list, FUNCTIONS) {
        return is_function(word);
    }
    list.split_ascii_whitespace()
        .any(|entry| word.eq_ignore_ascii_case(entry))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Word,
    Identifier,
    String,
    Number,
    Variable,
    Comment,
    Symbol,
}

#[derive(Clone, Copy, Debug)]
pub struct Token<'a> {
    pub text: &'a str,
    pub start: usize,
    pub kind: Kind,
    pub closed: bool,
}
impl Token<'_> {
    pub fn end(self) -> usize {
        self.start + self.text.len()
    }
    pub fn is(self, word: &str) -> bool {
        self.text.eq_ignore_ascii_case(word)
    }
    pub fn name(self) -> Option<String> {
        match self.kind {
            Kind::Word => Some(self.text.to_owned()),
            Kind::Identifier => Some(
                self.text[1..]
                    .strip_suffix('`')
                    .unwrap_or(&self.text[1..])
                    .replace("``", "`"),
            ),
            _ => None,
        }
    }
}

fn word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b >= 128 || matches!(b, b'_' | b'$')
}

pub fn lex(sql: &str) -> Vec<Token<'_>> {
    lex_inner(sql, false)
}

fn lex_inner(sql: &str, no_backslash_escapes: bool) -> Vec<Token<'_>> {
    let bytes = sql.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        let b = bytes[i];
        i += 1;
        if b.is_ascii_whitespace() {
            continue;
        }
        let kind;
        let mut closed = true;
        if b == b'#'
            || (sql[start..].starts_with("--")
                && bytes
                    .get(start + 2)
                    .is_none_or(|c| c.is_ascii_whitespace() || c.is_ascii_control()))
        {
            kind = Kind::Comment;
            i = sql[start..]
                .find(['\r', '\n'])
                .map_or(bytes.len(), |offset| start + offset);
        } else if sql[start..].starts_with("/*") {
            kind = Kind::Comment;
            let end = sql[start + 2..].find("*/");
            closed = end.is_some();
            i = end.map_or(bytes.len(), |offset| start + 4 + offset);
        } else if matches!(b, b'\'' | b'"' | b'`') {
            kind = if b == b'`' {
                Kind::Identifier
            } else {
                Kind::String
            };
            closed = false;
            while i < bytes.len() {
                let c = bytes[i];
                i += 1;
                if c == b {
                    if bytes.get(i) != Some(&b) {
                        closed = true;
                        break;
                    }
                    i += 1;
                } else if !no_backslash_escapes && c == b'\\' && b != b'`' && i < bytes.len() {
                    i += 1;
                }
            }
        } else if b == b'@' {
            kind = Kind::Variable;
            if bytes.get(i) == Some(&b'@') {
                i += 1;
            }
            while bytes.get(i).is_some_and(|c| word_byte(*c) || *c == b'.') {
                i += 1;
            }
        } else if b.is_ascii_digit() || (b == b'.' && bytes.get(i).is_some_and(u8::is_ascii_digit))
        {
            while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
            if b != b'.' && bytes.get(i) == Some(&b'.') {
                i += 1;
                while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                    i += 1;
                }
            }
            if matches!(bytes.get(i), Some(b'e' | b'E')) {
                let exponent = i + 1 + usize::from(matches!(bytes.get(i + 1), Some(b'+' | b'-')));
                if bytes.get(exponent).is_some_and(u8::is_ascii_digit) {
                    i = exponent + 1;
                    while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                        i += 1;
                    }
                }
            }
            let numeric_end = i;
            while bytes.get(i).is_some_and(|c| word_byte(*c)) {
                i += 1;
            }
            kind = if numeric_end == i
                || sql[start..i].starts_with("0x")
                || sql[start..i].starts_with("0b")
            {
                Kind::Number
            } else {
                Kind::Word
            };
        } else if word_byte(b) {
            kind = Kind::Word;
            while bytes.get(i).is_some_and(|c| word_byte(*c)) {
                i += 1;
            }
        } else {
            kind = Kind::Symbol;
            for operator in [
                "<=>", "->>", "->", ":=", "!=", "<>", "<=", ">=", "<<", ">>", "&&", "||",
            ] {
                if sql[start..].starts_with(operator) {
                    i = start + operator.len();
                    break;
                }
            }
        }
        tokens.push(Token {
            text: &sql[start..i],
            start,
            kind,
            closed,
        });
    }
    tokens
}

pub fn byte_at_char(sql: &str, index: usize) -> usize {
    sql.char_indices()
        .nth(index)
        .map_or(sql.len(), |(offset, _)| offset)
}

fn server_script(tokens: &[Token<'_>]) -> bool {
    if tokens
        .iter()
        .any(|t| t.is("DELIMITER") || t.text.starts_with("/*!"))
    {
        return true;
    }
    tokens.split(|t| t.text == ";").any(|statement| {
        let mut words = statement.iter().filter(|t| t.kind == Kind::Word);
        words
            .next()
            .is_some_and(|t| t.is("CREATE") || t.is("ALTER"))
            && words
                .take_while(|t| !in_words(t.text, "TABLE VIEW INDEX DATABASE SCHEMA"))
                .any(|t| in_words(t.text, "PROCEDURE FUNCTION EVENT TRIGGER"))
    })
}

pub fn is_pure_select_script(sql: &str) -> bool {
    let tokens = lex(sql);
    if tokens.is_empty() || server_script(&tokens) {
        return false;
    }
    let mut has_statement = false;
    for statement in tokens.split(|t| t.text == ";") {
        let code: Vec<_> = statement
            .iter()
            .copied()
            .filter(|t| t.kind != Kind::Comment)
            .collect();
        let Some(first) = code.first() else {
            continue;
        };
        has_statement = true;
        if !(first.is("SELECT") || first.is("WITH") || first.is("TABLE")) {
            return false;
        }
        // Avoid altering SELECT ... INTO OUTFILE / DUMPFILE / @var or CTE DML (WITH ... INSERT/UPDATE/DELETE).
        let mut depth = 0usize;
        for token in &code {
            match token.text {
                "(" => depth += 1,
                ")" => depth = depth.saturating_sub(1),
                _ if depth == 0
                    && token.kind == Kind::Word
                    && in_words(token.text, "INTO INSERT UPDATE DELETE REPLACE") =>
                {
                    return false;
                }
                _ => {}
            }
        }
    }
    has_statement
}

/// Returns the byte range of the SQL statement containing `byte`.
/// Handles `DELIMITER` scripts, executable comments (`/*! ... */`), and compound `BEGIN...END`
/// routine blocks without collapsing unrelated statements in the same tab.
pub fn statement_at(sql: &str, byte: usize) -> Option<Range<usize>> {
    if let Some(spans) = split_delimiter_script_spans(sql) {
        if spans.is_empty() {
            return None;
        }
        if let Some((_, range)) = spans.iter().find(|(_, r)| byte >= r.start && byte <= r.end) {
            return Some(range.clone());
        }
        if let Some((_, range)) = spans.iter().find(|(_, r)| r.start >= byte) {
            return Some(range.clone());
        }
        return spans.last().map(|(_, r)| r.clone());
    }

    let tokens = lex(sql);
    if tokens.is_empty() {
        return None;
    }

    let mut statements: Vec<(usize, usize, usize)> = Vec::new();
    let mut begin: Option<usize> = None;
    let mut end = 0usize;
    let mut has_code = false;
    let mut is_routine_ddl = false;
    let mut routine_header_seen = false;
    let mut compound_depth = 0usize;
    let mut prev_word: Option<&str> = None;

    for token in &tokens {
        let is_exec_comment = token.kind == Kind::Comment && token.text.starts_with("/*!");
        if token.text == ";" && compound_depth == 0 {
            if let Some(start) = begin
                && has_code
            {
                statements.push((start, end, token.end()));
            }
            begin = None;
            has_code = false;
            is_routine_ddl = false;
            routine_header_seen = false;
            prev_word = None;
            continue;
        }
        if begin.is_none() && (token.kind != Kind::Comment || is_exec_comment) {
            begin = Some(token.start);
        }
        if token.kind != Kind::Comment || is_exec_comment {
            has_code = true;
            end = token.end();
        }
        if token.kind == Kind::Word {
            if !routine_header_seen {
                if token.is("CREATE") || token.is("ALTER") {
                    is_routine_ddl = true;
                }
                routine_header_seen = true;
            } else if is_routine_ddl
                && in_words(token.text, "TABLE VIEW INDEX DATABASE SCHEMA")
                && compound_depth == 0
            {
                is_routine_ddl = false;
            }

            if is_routine_ddl {
                if token.is("BEGIN")
                    || (compound_depth > 0
                        && (token.is("CASE")
                            || token.is("IF")
                            || token.is("LOOP")
                            || token.is("WHILE")
                            || token.is("REPEAT"))
                        && prev_word.is_none_or(|w| !w.eq_ignore_ascii_case("END")))
                {
                    compound_depth += 1;
                } else if token.is("END") && compound_depth > 0 {
                    compound_depth -= 1;
                }
            }
            prev_word = Some(token.text);
        }
    }
    if let Some(start) = begin
        && has_code
    {
        statements.push((start, end, sql.len()));
    }
    if statements.is_empty() {
        return None;
    }
    // Prefer the statement whose span (including its trailing semicolon) covers `byte`.
    if let Some(&(start, stop, _)) = statements
        .iter()
        .find(|&&(start, _, semi_end)| byte >= start && byte <= semi_end)
    {
        return Some(start..stop);
    }
    // If caret sits on whitespace/comment before a statement, pick the next one; else the previous one.
    if let Some(&(start, stop, _)) = statements.iter().find(|&&(start, _, _)| start >= byte) {
        return Some(start..stop);
    }
    statements.last().map(|&(start, stop, _)| start..stop)
}

/// Finds the byte offsets of a matching parenthesis pair when the caret is adjacent to `(` or `)`.
pub fn matching_paren(sql: &str, byte: usize) -> Option<(usize, usize)> {
    let tokens = lex(sql);
    let hit = tokens
        .iter()
        .position(|t| (t.text == "(" || t.text == ")") && (t.start == byte || t.end() == byte))?;
    if tokens[hit].text == "(" {
        let mut depth = 0usize;
        for t in &tokens[hit..] {
            if t.text == "(" {
                depth += 1;
            } else if t.text == ")" {
                depth -= 1;
                if depth == 0 {
                    return Some((tokens[hit].start, t.start));
                }
            }
        }
    } else {
        let mut depth = 0usize;
        for t in tokens[..=hit].iter().rev() {
            if t.text == ")" {
                depth += 1;
            } else if t.text == "(" {
                depth -= 1;
                if depth == 0 {
                    return Some((t.start, tokens[hit].start));
                }
            }
        }
    }
    None
}

/// Detects whether an executed SQL script explicitly opens (`Some(true)`) or closes (`Some(false)`) a transaction.
pub fn transaction_change(sql: &str) -> Option<bool> {
    let tokens = lex(sql);
    let mut state = None;
    for stmt in tokens.split(|t| t.text == ";") {
        let code: Vec<_> = stmt.iter().filter(|t| t.kind != Kind::Comment).collect();
        let Some(first) = code.first() else {
            continue;
        };
        if (first.is("START") && code.get(1).is_some_and(|t| t.is("TRANSACTION")))
            || (first.is("BEGIN") && code.get(1).is_none_or(|t| t.is("WORK")))
        {
            state = Some(true);
        } else if first.is("COMMIT") {
            state = Some(false);
        } else if first.is("ROLLBACK") {
            let is_savepoint = code.get(1).is_some_and(|t| t.is("TO"))
                || (code.get(1).is_some_and(|t| t.is("WORK"))
                    && code.get(2).is_some_and(|t| t.is("TO")));
            if !is_savepoint {
                state = Some(false);
            }
        } else if first.is("SET") {
            for w in code.windows(3) {
                if (w[0].is("autocommit")
                    || w[0].is("@@autocommit")
                    || w[0].is("@@session.autocommit"))
                    && w[1].text == "="
                {
                    if w[2].text == "0" || w[2].is("OFF") || w[2].is("FALSE") {
                        state = Some(true);
                    } else if w[2].text == "1" || w[2].is("ON") || w[2].is("TRUE") {
                        state = Some(false);
                    }
                }
            }
        } else if in_words(first.text, "CREATE ALTER DROP TRUNCATE RENAME")
            && !code.get(1).is_some_and(|t| t.is("TEMPORARY"))
        {
            // DDL implicitly commits an active MySQL transaction.
            state = Some(false);
        }
    }
    state
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteRisk {
    ReadOnly,
    SafeWrite,
    Dangerous(&'static str),
}

impl WriteRisk {
    fn severity(self) -> u8 {
        match self {
            Self::ReadOnly => 0,
            Self::SafeWrite => 1,
            Self::Dangerous(_) => 2,
        }
    }

    fn max(self, other: Self) -> Self {
        if other.severity() > self.severity() {
            other
        } else {
            self
        }
    }
}

fn executable_comment_body(comment: &str) -> Option<&str> {
    let inner = comment.strip_prefix("/*!")?;
    let inner = inner.strip_suffix("*/").unwrap_or(inner);
    let digits = inner.bytes().take_while(|b| b.is_ascii_digit()).count();
    Some(&inner[digits..])
}

fn has_top_level_where(code: &[Token<'_>]) -> bool {
    let mut depth = 0usize;
    for t in code {
        match t.text {
            "(" => depth += 1,
            ")" => depth = depth.saturating_sub(1),
            _ if depth == 0 && t.kind == Kind::Word && t.is("WHERE") => return true,
            _ => {}
        }
    }
    false
}

fn classify_code_tokens(code: &[Token<'_>]) -> WriteRisk {
    let Some(first) = code.first() else {
        return WriteRisk::ReadOnly;
    };
    if first.is("DROP") {
        return WriteRisk::Dangerous("DROP statement");
    }
    if first.is("TRUNCATE") {
        return WriteRisk::Dangerous("TRUNCATE TABLE statement");
    }
    if first.is("DELETE") || first.is("UPDATE") {
        if !has_top_level_where(code) {
            return WriteRisk::Dangerous(if first.is("DELETE") {
                "DELETE without WHERE clause"
            } else {
                "UPDATE without WHERE clause"
            });
        }
        return WriteRisk::SafeWrite;
    }
    if first.is("WITH") {
        let mut depth = 0usize;
        let mut dml_idx = None;
        let mut dml_word: Option<&str> = None;
        for (i, t) in code.iter().enumerate() {
            match t.text {
                "(" => depth += 1,
                ")" => depth = depth.saturating_sub(1),
                _ if depth == 0 && t.kind == Kind::Word => {
                    if in_words(t.text, "DELETE UPDATE INSERT REPLACE") && dml_idx.is_none() {
                        dml_idx = Some(i);
                        dml_word = Some(t.text);
                    } else if t.is("INTO")
                        && code
                            .get(i + 1)
                            .is_some_and(|n| n.is("OUTFILE") || n.is("DUMPFILE"))
                    {
                        return WriteRisk::Dangerous("SELECT INTO OUTFILE/DUMPFILE");
                    }
                }
                _ => {}
            }
        }
        if let (Some(idx), Some(word)) = (dml_idx, dml_word) {
            if (word.eq_ignore_ascii_case("DELETE") || word.eq_ignore_ascii_case("UPDATE"))
                && !has_top_level_where(&code[idx..])
            {
                return WriteRisk::Dangerous(if word.eq_ignore_ascii_case("DELETE") {
                    "DELETE without WHERE clause"
                } else {
                    "UPDATE without WHERE clause"
                });
            }
            return WriteRisk::SafeWrite;
        }
        return WriteRisk::ReadOnly;
    }
    if first.is("SELECT") {
        let mut depth = 0usize;
        for (i, t) in code.iter().enumerate() {
            match t.text {
                "(" => depth += 1,
                ")" => depth = depth.saturating_sub(1),
                _ if depth == 0 && t.kind == Kind::Word => {
                    if t.is("INTO")
                        && code
                            .get(i + 1)
                            .is_some_and(|n| n.is("OUTFILE") || n.is("DUMPFILE"))
                    {
                        return WriteRisk::Dangerous("SELECT INTO OUTFILE/DUMPFILE");
                    }
                    if t.is("FOR") && code.get(i + 1).is_some_and(|n| n.is("UPDATE")) {
                        return WriteRisk::SafeWrite;
                    }
                }
                _ => {}
            }
        }
        return WriteRisk::ReadOnly;
    }
    if first.is("EXPLAIN") {
        if code.get(1).is_some_and(|t| t.is("ANALYZE")) {
            return classify_code_tokens(&code[2..]);
        }
        return WriteRisk::ReadOnly;
    }
    if in_words(first.text, "SHOW DESC DESCRIBE USE TABLE VALUES HELP") {
        return WriteRisk::ReadOnly;
    }
    // Fail-closed: any statement outside the read-only allowlist (INSERT, ALTER, CREATE,
    // SET, PREPARE, EXECUTE, KILL, FLUSH, OPTIMIZE, XA, HANDLER, CALL, LOAD, etc.)
    // is treated as at least SafeWrite.
    WriteRisk::SafeWrite
}

fn classify_tokens_risk(sql: &str, no_backslash_escapes: bool) -> WriteRisk {
    let tokens = lex_inner(sql, no_backslash_escapes);
    // Flatten normal tokens and any tokens hidden inside MySQL /*! ... */ executable comments.
    let mut expanded: Vec<Token<'_>> = Vec::with_capacity(tokens.len());
    for tok in tokens {
        if tok.kind == Kind::Comment {
            if let Some(body) = executable_comment_body(tok.text) {
                for inner in lex_inner(body, no_backslash_escapes) {
                    if inner.kind != Kind::Comment {
                        expanded.push(inner);
                    }
                }
            }
        } else {
            expanded.push(tok);
        }
    }
    let mut risk = WriteRisk::ReadOnly;
    for stmt in expanded.split(|t| t.text == ";") {
        risk = risk.max(classify_code_tokens(stmt));
        if matches!(risk, WriteRisk::Dangerous(_)) {
            return risk;
        }
    }
    risk
}

/// Classifies whether SQL writes data/schema or performs dangerous unguarded operations.
/// Uses an explicit read-only allowlist, unpacks MySQL executable comments (`/*! ... */`),
/// splits `DELIMITER` scripts, and cross-checks under `NO_BACKSLASH_ESCAPES`.
pub fn write_statement_risk(sql: &str) -> WriteRisk {
    if let Some(stmts) = split_delimiter_script(sql) {
        let mut risk = WriteRisk::ReadOnly;
        for stmt in &stmts {
            risk = risk.max(classify_tokens_risk(stmt, false));
            risk = risk.max(classify_tokens_risk(stmt, true));
            if matches!(risk, WriteRisk::Dangerous(_)) {
                return risk;
            }
        }
        return risk;
    }
    let normal = classify_tokens_risk(sql, false);
    if matches!(normal, WriteRisk::Dangerous(_)) {
        return normal;
    }
    normal.max(classify_tokens_risk(sql, true))
}

/// Validates a single SQL clause fragment (such as a `WHERE` filter or `ORDER BY` clause)
/// so multi-statement injection and executable comments cannot smuggle writes into preview queries.
pub fn validate_clause_fragment(clause: &str) -> Result<(), &'static str> {
    for no_bs in [false, true] {
        let tokens = lex_inner(clause, no_bs);
        for tok in tokens {
            if !tok.closed {
                return Err("Clause contains an unclosed string or comment.");
            }
            if tok.text == ";" {
                return Err("Semicolons are not allowed in filter or sort clauses.");
            }
            if tok.kind == Kind::Comment && tok.text.starts_with("/*!") {
                return Err("Executable comments are not allowed in filter or sort clauses.");
            }
        }
    }
    Ok(())
}

/// Returns true when SQL appears to contain a plaintext password (such as `IDENTIFIED BY`
/// or `SET PASSWORD`) and should be redacted before persisting to query history.
pub fn contains_sensitive_secret(sql: &str) -> bool {
    let tokens = lex(sql);
    let code: Vec<_> = tokens
        .into_iter()
        .filter(|t| t.kind != Kind::Comment)
        .collect();
    for w in code.windows(2) {
        if (w[0].is("IDENTIFIED") && (w[1].is("BY") || w[1].is("WITH")))
            || (w[0].is("SET") && w[1].is("PASSWORD"))
            || (w[0].is("PASSWORD") && w[1].text == "=")
        {
            return true;
        }
    }
    false
}

#[derive(Clone, Debug)]
pub struct Issue {
    pub byte: usize,
    pub line: usize,
    pub column: usize,
    pub message: String,
}

#[derive(Default, Debug)]
pub struct Check {
    pub issues: Vec<Issue>,
    pub partial: bool,
}

fn issue(sql: &str, byte: usize, message: String) -> Issue {
    let prefix = &sql[..byte];
    Issue {
        byte,
        line: prefix.bytes().filter(|b| *b == b'\n').count() + 1,
        column: prefix.rsplit('\n').next().unwrap_or("").chars().count() + 1,
        message,
    }
}

pub fn check(sql: &str) -> Check {
    let mut result = Check::default();
    let tokens = lex(sql);
    let mut opens = Vec::new();
    for token in &tokens {
        let error = if !token.closed {
            Some("Unclosed quoted text or block comment")
        } else if token.text == "(" {
            opens.push(token.start);
            None
        } else if token.text == ")" && opens.pop().is_none() {
            Some("Unexpected closing parenthesis")
        } else {
            None
        };
        if let Some(error) = error {
            result.issues.push(issue(sql, token.start, error.into()));
            return result;
        }
    }
    if let Some(offset) = opens.pop() {
        result
            .issues
            .push(issue(sql, offset, "Missing closing parenthesis".into()));
        return result;
    }
    if server_script(&tokens) {
        result.partial = true;
        return result;
    }
    for statement in tokens.split(|t| t.text == ";") {
        let mut code = statement.iter().filter(|t| t.kind != Kind::Comment);
        let Some(first) = code.next() else {
            continue;
        };
        let end = statement.last().unwrap().end();
        if statement.len() > 2000 || result.issues.len() >= 12 {
            result.partial = true;
            continue;
        }
        if first.is("SELECT")
            && code
                .next()
                .is_none_or(|t| t.is("FROM") || t.is("WHERE") || t.text == ",")
        {
            result.issues.push(issue(
                sql,
                first.end(),
                "Expected an expression after SELECT".into(),
            ));
            continue;
        }
        let raw = &sql[first.start..end];
        let parsed = Parser::new(&MySqlDialect {})
            .with_recursion_limit(64)
            .try_with_sql(raw)
            .and_then(|mut p| p.parse_statements());
        if let Err(error) = parsed {
            let msg = error.to_string();
            let (description, location) = msg.rsplit_once(" at Line: ").unwrap_or((&msg, ""));
            let offset = location
                .split_once(", Column: ")
                .and_then(|(l, c)| Some((l.parse::<usize>().ok()?, c.parse::<usize>().ok()?)))
                .and_then(|(l, c)| {
                    let mut lines = raw.split_inclusive('\n');
                    let base: usize = lines.by_ref().take(l.saturating_sub(1)).map(str::len).sum();
                    Some(base + byte_at_char(lines.next()?, c.saturating_sub(1)))
                })
                .unwrap_or(raw.len());
            result.issues.push(issue(
                sql,
                first.start + offset,
                description
                    .strip_prefix("sql parser error: ")
                    .unwrap_or(description)
                    .to_owned(),
            ));
        }
    }
    result
}

/// Converts SQL identifier/keyword case inside `range` while preserving string literals,
/// comments, numeric literals (e.g. `1.3e-4`, `0x1f`), and charset/hex string introducers.
pub fn transform_case_range(sql: &str, range: Range<usize>, uppercase: bool) -> String {
    let start = range.start.min(sql.len());
    let end = range.end.min(sql.len()).max(start);
    if start == end {
        return String::new();
    }
    let tokens = lex(sql);
    let mut out = String::with_capacity(end - start);
    let mut cursor = start;
    for (idx, tok) in tokens.iter().enumerate() {
        let tok_end = tok.end();
        if tok_end <= start {
            continue;
        }
        if tok.start >= end {
            break;
        }
        let seg_start = tok.start.max(cursor);
        let seg_end = tok_end.min(end);
        if seg_start > cursor {
            out.push_str(&sql[cursor..seg_start]);
        }
        let slice = &sql[seg_start..seg_end];
        let is_string_introducer = tok.kind == Kind::Word
            && tokens
                .get(idx + 1)
                .is_some_and(|next| next.kind == Kind::String && next.start == tok_end);
        let preserve = matches!(
            tok.kind,
            Kind::String | Kind::Comment | Kind::Number | Kind::Identifier
        ) || is_string_introducer;
        if preserve {
            out.push_str(slice);
        } else if uppercase {
            out.push_str(&slice.to_ascii_uppercase());
        } else {
            out.push_str(&slice.to_ascii_lowercase());
        }
        cursor = seg_end;
    }
    if cursor < end {
        out.push_str(&sql[cursor..end]);
    }
    out
}

// Retain original token spelling and adjacency for identifiers, literals and comments.
// Layout and keyword casing are controlled by `SqlFormat`.
#[allow(dead_code)]
pub fn format_range(sql: &str, range: Range<usize>) -> Result<String, &'static str> {
    format_range_with_config(sql, range, 4, &SqlFormat::default())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FmtClause {
    None,
    Select,
    From,
    Join,
    On,
    Where,
    GroupBy,
    Having,
    OrderBy,
    Set,
    Values,
    With,
}

struct FmtFrame {
    is_subquery: bool,
    clause: FmtClause,
    between_pending: bool,
    case_depth: usize,
    base_indent: usize,
}

impl FmtFrame {
    fn root() -> Self {
        Self {
            is_subquery: true,
            clause: FmtClause::None,
            between_pending: false,
            case_depth: 0,
            base_indent: 0,
        }
    }
}

fn next_code_token<'a>(tokens: &[Token<'a>], from: usize) -> Option<Token<'a>> {
    tokens[from..]
        .iter()
        .copied()
        .find(|tok| tok.kind != Kind::Comment)
}

fn is_identifier_introducer(tok: Token<'_>) -> bool {
    tok.kind == Kind::Word
        && in_words(
            tok.text,
            "FROM JOIN INTO AS TABLE VIEW DATABASE SCHEMA PROCEDURE FUNCTION TRIGGER EVENT USE WITH UPDATE DESCRIBE DESC EXPLAIN",
        )
}

fn is_keyword_after_introducer(text: &str) -> bool {
    in_words(
        text,
        "RECURSIVE LATERAL ONLY IF EXISTS NOT TEMPORARY OR REPLACE IGNORE SELECT WITH DISTINCT ALL PARTITION",
    )
}

fn is_keyword_before_paren(text: &str) -> bool {
    in_words(
        text,
        "SELECT FROM WHERE HAVING ON AND OR NOT IN EXISTS AS VALUES VALUE OVER USING CASE WHEN THEN ELSE UNION EXCEPT INTERSECT WITH JOIN SET RETURN INTERVAL DISTINCT ALL ANY SOME",
    )
}

fn is_arithmetic_op(text: &str) -> bool {
    matches!(text, "+" | "-" | "*" | "/" | "%")
}

fn token_ends_value(tok: Token<'_>, was_keyword: bool) -> bool {
    match tok.kind {
        Kind::Identifier | Kind::Number | Kind::String | Kind::Variable => true,
        Kind::Symbol => tok.text == ")",
        Kind::Word => !was_keyword || in_words(tok.text, "NULL TRUE FALSE END"),
        Kind::Comment => false,
    }
}

pub fn format_range_with_config(
    sql: &str,
    range: Range<usize>,
    tab_size: usize,
    cfg: &SqlFormat,
) -> Result<String, &'static str> {
    let indent_unit = " ".repeat(tab_size.clamp(2, 8));
    let all = lex(sql);
    if all.iter().any(|t| {
        [range.start, range.end]
            .iter()
            .any(|p| t.start < *p && *p < t.end())
    }) {
        return Err("Select complete SQL tokens to format.");
    }
    let input = &sql[range.clone()];
    let tokens: Vec<_> = all
        .into_iter()
        .filter(|t| t.start >= range.start && t.end() <= range.end)
        .map(|mut t| {
            t.start -= range.start;
            t
        })
        .collect();
    if tokens.iter().any(|t| !t.closed) {
        return Err("Close the quote or comment before formatting.");
    }
    if server_script(&tokens) {
        return Err("Select a SQL statement inside this script to format it.");
    }
    if tokens.is_empty() {
        return Ok(input.into());
    }

    let mut out = String::with_capacity(input.len() + 64);
    let mut frames = vec![FmtFrame::root()];
    let mut prev_code: Option<(Token<'_>, bool)> = None;
    let mut prev_was_binary_op = false;
    let mut prev_was_unary_sign = false;
    let mut after_semi_comment = false;
    let stmt_sep = "\n".repeat(1 + usize::from(cfg.blank_lines_between_statements.min(2)));

    out.push_str(&input[..tokens[0].start]);

    for (i, &t) in tokens.iter().enumerate() {
        let prev = i.checked_sub(1).map(|j| tokens[j]);
        let gap = prev.map_or("", |p| &input[p.end()..t.start]);
        let next_raw = tokens.get(i + 1).copied();
        let next_code = next_code_token(&tokens, i + 1);

        let is_string_introducer = t.kind == Kind::Word
            && next_raw.is_some_and(|n| n.kind == Kind::String && n.start == t.end());

        let after_from_join_comma = matches!(
            frames.last().unwrap().clause,
            FmtClause::From | FmtClause::Join
        ) && prev_code.is_some_and(|(pc, _)| pc.text == ",");

        let is_keyword = t.kind == Kind::Word
            && !is_string_introducer
            && !prev.is_some_and(|p| p.text == "." || p.text == "@")
            && !next_raw.is_some_and(|n| n.text == ".")
            && !(after_from_join_comma && !is_keyword_after_introducer(t.text))
            && !(prev_code.is_some_and(|(pc, kw)| kw && is_identifier_introducer(pc))
                && !is_keyword_after_introducer(t.text))
            && if next_raw.is_some_and(|n| n.text == "(") {
                is_keyword_before_paren(t.text)
            } else {
                in_words(t.text, KEYWORDS) || in_words(t.text, TYPES)
            };

        let is_binary_op = t.kind == Kind::Symbol
            && is_arithmetic_op(t.text)
            && prev_code.is_some_and(|(pc, kw)| token_ends_value(pc, kw))
            && !next_code.is_some_and(|nc| matches!(nc.text, "," | ";" | ")"));

        let is_unary_sign = t.kind == Kind::Symbol && matches!(t.text, "+" | "-") && !is_binary_op;

        // Pop parenthesis frame when closing `)`.
        let mut closed_subquery_indent: Option<usize> = None;
        if t.text == ")" && frames.len() > 1 {
            let popped = frames.pop().unwrap();
            if popped.is_subquery {
                closed_subquery_indent = Some(frames.last().unwrap().base_indent);
            }
        }

        let in_query_frame = frames.last().unwrap().is_subquery;
        let base_indent = frames.last().unwrap().base_indent;
        let cur_clause = frames.last().unwrap().clause;
        let cur_case_depth = frames.last().unwrap().case_depth;
        let cur_between = frames.last().unwrap().between_pending;

        // Detect clause starters inside query frames.
        let prev_is_join_prefix = prev_code.is_some_and(|(pc, kw)| {
            kw && in_words(pc.text, "LEFT RIGHT INNER OUTER CROSS NATURAL")
        });
        let starts_join = in_query_frame
            && is_keyword
            && ((in_words(t.text, "LEFT RIGHT INNER OUTER CROSS NATURAL")
                && next_code.is_some_and(|n| in_words(n.text, "JOIN OUTER")))
                || (t.is("JOIN") && !prev_is_join_prefix)
                || t.is("STRAIGHT_JOIN"));
        let starts_group_order = in_query_frame
            && is_keyword
            && in_words(t.text, "GROUP ORDER")
            && next_code.is_some_and(|n| n.is("BY"));
        let starts_clause = in_query_frame
            && is_keyword
            && (in_words(
                t.text,
                "FROM WHERE HAVING LIMIT UNION INTERSECT EXCEPT VALUES SET RETURNING",
            ) || starts_group_order
                || starts_join
                || (t.is("SELECT")
                    && prev_code.is_some_and(|(pc, _)| pc.text != "(" && pc.text != ";"))
                || (t.is("ON")
                    && cur_clause == FmtClause::Join
                    && !next_code.is_some_and(|n| n.is("DUPLICATE"))));

        // Determine if current clause uses a breakable comma list.
        let breakable_list = in_query_frame
            && cur_case_depth == 0
            && match cur_clause {
                FmtClause::Select | FmtClause::Set => cfg.select_columns != ListLayout::Inline,
                FmtClause::GroupBy | FmtClause::OrderBy => cfg.break_group_order,
                _ => false,
            };

        let is_with_comma = in_query_frame
            && cur_clause == FmtClause::With
            && prev_code.is_some_and(|(pc, _)| pc.text == ",")
            && t.kind != Kind::Comment;

        let is_first_list_item = in_query_frame
            && cur_case_depth == 0
            && t.kind != Kind::Comment
            && !starts_clause
            && t.text != ";"
            && t.text != ")"
            && match cur_clause {
                FmtClause::Select if cfg.select_columns == ListLayout::NewLineEach => {
                    prev_code.is_some_and(|(pc, kw)| {
                        kw && in_words(
                            pc.text,
                            "SELECT DISTINCT ALL SQL_CALC_FOUND_ROWS HIGH_PRIORITY",
                        )
                    }) && !(is_keyword
                        && in_words(t.text, "DISTINCT ALL SQL_CALC_FOUND_ROWS HIGH_PRIORITY"))
                }
                FmtClause::Set if cfg.select_columns == ListLayout::NewLineEach => {
                    prev_code.is_some_and(|(pc, kw)| kw && pc.is("SET"))
                }
                FmtClause::GroupBy | FmtClause::OrderBy if cfg.break_group_order => {
                    prev_code.is_some_and(|(pc, kw)| kw && pc.is("BY"))
                }
                _ => false,
            };

        let is_and_or_break = in_query_frame
            && cfg.break_and_or
            && is_keyword
            && matches!(
                cur_clause,
                FmtClause::Where | FmtClause::Having | FmtClause::On
            )
            && !cur_between
            && cur_case_depth == 0
            && in_words(t.text, "AND OR");

        let is_case_when_else = cfg.format_case_expr
            && is_keyword
            && cur_case_depth > 0
            && in_words(t.text, "WHEN ELSE");
        let is_case_end = cfg.format_case_expr && is_keyword && cur_case_depth > 0 && t.is("END");
        let list_item_indent = base_indent
            + usize::from(matches!(
                cur_clause,
                FmtClause::Select
                    | FmtClause::Set
                    | FmtClause::Where
                    | FmtClause::Having
                    | FmtClause::On
                    | FmtClause::GroupBy
                    | FmtClause::OrderBy
            ));

        // Emit whitespace / newline before `t`.
        if let Some(p) = prev {
            let prev_line_comment = p.kind == Kind::Comment && !p.text.starts_with("/*");
            let open_subquery_first = p.text == "(" && frames.last().unwrap().is_subquery;
            let trailing_comma_break = cfg.comma_style == CommaStyle::Trailing
                && breakable_list
                && p.text == ","
                && t.kind != Kind::Comment;
            let leading_comma_break =
                cfg.comma_style == CommaStyle::Leading && breakable_list && t.text == ",";

            if p.text == ";" && t.kind != Kind::Comment {
                out.push_str(&stmt_sep);
            } else if prev_line_comment {
                out.push('\n');
                if !after_semi_comment {
                    let level = if let Some(ind) = closed_subquery_indent {
                        ind
                    } else if starts_clause {
                        if t.is("ON") && cfg.indent_join_on {
                            base_indent + 1
                        } else {
                            base_indent
                        }
                    } else if is_and_or_break
                        || trailing_comma_break
                        || leading_comma_break
                        || (breakable_list && prev_code.is_some_and(|(pc, _)| pc.text == ","))
                    {
                        base_indent + 1
                    } else {
                        base_indent
                    };
                    out.push_str(&indent_unit.repeat(level.min(24)));
                }
                after_semi_comment = false;
            } else if t.kind == Kind::Comment && gap.contains('\n') {
                out.push('\n');
                out.push_str(&indent_unit.repeat(base_indent.min(24)));
            } else if let Some(close_ind) = closed_subquery_indent {
                out.push('\n');
                out.push_str(&indent_unit.repeat(close_ind.min(24)));
            } else if open_subquery_first {
                out.push('\n');
                out.push_str(&indent_unit.repeat(base_indent.min(24)));
            } else if starts_clause {
                if t.is("ON") {
                    if cfg.indent_join_on {
                        out.push('\n');
                        out.push_str(&indent_unit.repeat((base_indent + 1).min(24)));
                    } else {
                        out.push(' ');
                    }
                } else {
                    out.push('\n');
                    out.push_str(&indent_unit.repeat(base_indent.min(24)));
                }
            } else if is_with_comma {
                out.push('\n');
                out.push_str(&indent_unit.repeat(base_indent.min(24)));
            } else if is_first_list_item
                || trailing_comma_break
                || leading_comma_break
                || is_and_or_break
            {
                out.push('\n');
                out.push_str(&indent_unit.repeat((base_indent + 1).min(24)));
            } else if is_case_when_else {
                out.push('\n');
                out.push_str(&indent_unit.repeat((list_item_indent + cur_case_depth).min(24)));
            } else if is_case_end {
                out.push('\n');
                out.push_str(
                    &indent_unit
                        .repeat((list_item_indent + cur_case_depth.saturating_sub(1)).min(24)),
                );
            } else {
                // Inline spacing decision.
                let no_space = p.text == "("
                    || t.text == ")"
                    || t.text == ","
                    || t.text == ";"
                    || p.text == "."
                    || t.text == "."
                    || (p.kind == Kind::Word && t.kind == Kind::String && p.end() == t.start)
                    || (t.text == "("
                        && (matches!(p.kind, Kind::Identifier)
                            || (p.kind == Kind::Word && !prev_code.is_some_and(|(_, kw)| kw))))
                    || (prev_was_unary_sign
                        && matches!(
                            t.kind,
                            Kind::Number | Kind::Word | Kind::Identifier | Kind::Variable
                        )
                        || (prev_was_unary_sign && t.text == "("))
                    || (p.kind == Kind::Symbol
                        && matches!(p.text, "~" | "!")
                        && t.kind != Kind::Comment)
                    || (!cfg.space_around_operators
                        && (comparison(p.text)
                            || comparison(t.text)
                            || prev_was_binary_op
                            || is_binary_op));
                if !no_space {
                    out.push(' ');
                }
            }
        }

        // Emit formatted token text.
        if is_keyword {
            match cfg.keyword_case {
                KeywordCase::Upper => out.push_str(&t.text.to_ascii_uppercase()),
                KeywordCase::Lower => out.push_str(&t.text.to_ascii_lowercase()),
                KeywordCase::Preserve => out.push_str(t.text),
            }
        } else {
            out.push_str(t.text);
        }

        // Update state after emitting `t`.
        if t.kind == Kind::Comment && prev.is_some_and(|p| p.text == ";") && !gap.contains('\n') {
            after_semi_comment = true;
        }

        if t.text == "(" {
            let subquery = cfg.indent_subqueries
                && next_code
                    .is_some_and(|n| n.kind == Kind::Word && in_words(n.text, "SELECT WITH"));
            let next_indent = if subquery {
                frames.last().unwrap().base_indent + 1
            } else {
                frames.last().unwrap().base_indent
            };
            frames.push(FmtFrame {
                is_subquery: subquery,
                clause: FmtClause::None,
                between_pending: false,
                case_depth: 0,
                base_indent: next_indent,
            });
        } else if t.text == ";" {
            frames.clear();
            frames.push(FmtFrame::root());
        } else if is_keyword {
            let frame = frames.last_mut().unwrap();
            if t.is("BETWEEN") {
                frame.between_pending = true;
            } else if t.is("AND") && frame.between_pending {
                frame.between_pending = false;
            } else if t.is("CASE") && cfg.format_case_expr {
                frame.case_depth += 1;
            } else if t.is("END") && cfg.format_case_expr && frame.case_depth > 0 {
                frame.case_depth -= 1;
            } else if in_query_frame {
                if t.is("SELECT") {
                    frame.clause = FmtClause::Select;
                    frame.between_pending = false;
                } else if t.is("WITH") {
                    frame.clause = FmtClause::With;
                    frame.between_pending = false;
                } else if t.is("FROM") {
                    frame.clause = FmtClause::From;
                    frame.between_pending = false;
                } else if starts_join {
                    frame.clause = FmtClause::Join;
                    frame.between_pending = false;
                } else if t.is("ON") && frame.clause == FmtClause::Join {
                    frame.clause = FmtClause::On;
                    frame.between_pending = false;
                } else if t.is("WHERE") {
                    frame.clause = FmtClause::Where;
                    frame.between_pending = false;
                } else if t.is("GROUP") && next_code.is_some_and(|n| n.is("BY")) {
                    frame.clause = FmtClause::GroupBy;
                    frame.between_pending = false;
                } else if t.is("HAVING") {
                    frame.clause = FmtClause::Having;
                    frame.between_pending = false;
                } else if t.is("ORDER") && next_code.is_some_and(|n| n.is("BY")) {
                    frame.clause = FmtClause::OrderBy;
                    frame.between_pending = false;
                } else if t.is("SET") {
                    frame.clause = FmtClause::Set;
                    frame.between_pending = false;
                } else if t.is("VALUES") {
                    frame.clause = FmtClause::Values;
                    frame.between_pending = false;
                } else if in_words(t.text, "LIMIT UNION INTERSECT EXCEPT RETURNING") {
                    frame.clause = FmtClause::None;
                    frame.between_pending = false;
                }
            }
        }

        if t.kind != Kind::Comment {
            prev_code = Some((t, is_keyword));
            prev_was_binary_op = is_binary_op;
            prev_was_unary_sign = is_unary_sign;
        }
    }

    out.push_str(&input[tokens.last().unwrap().end()..]);
    Ok(out)
}

fn pageable_select_body(sql: &str) -> Option<&str> {
    if !is_pure_select_script(sql) {
        return None;
    }
    let stmts = Parser::parse_sql(&MySqlDialect {}, sql).ok()?;
    if stmts.len() != 1 {
        return None;
    }
    let sqlparser::ast::Statement::Query(query) = &stmts[0] else {
        return None;
    };
    if query.limit_clause.is_some() || !query.locks.is_empty() {
        return None;
    }
    let tokens = lex(sql);
    let last_code = tokens.iter().rfind(|t| t.kind != Kind::Comment)?;
    let without_semi = if last_code.text == ";" {
        sql[..last_code.start].trim_end()
    } else {
        sql.trim_end()
    };
    (!without_semi.is_empty()).then_some(without_semi)
}

/// Rewrites a single `SELECT` / `WITH ... SELECT` query that has no explicit `LIMIT`
/// into a server-paginated query. Appends on a new line so trailing `--` comments stay safe.
pub fn paginated_select(sql: &str, limit: usize, offset: usize) -> Option<String> {
    let body = pageable_select_body(sql)?;
    if offset == 0 {
        Some(format!("{body}\nLIMIT {limit}"))
    } else {
        Some(format!("{body}\nLIMIT {limit} OFFSET {offset}"))
    }
}

/// Wraps a server-pageable `SELECT` query in `SELECT COUNT(*) FROM (...)` for on-demand row counts.
pub fn count_query_sql(sql: &str) -> Option<String> {
    let body = pageable_select_body(sql)?;
    Some(format!(
        "SELECT COUNT(*) AS total_rows FROM (\n{body}\n) AS _dockline_page_count"
    ))
}

fn has_executable_sql(stmt: &str) -> bool {
    lex(stmt)
        .iter()
        .any(|t| t.kind != Kind::Comment || t.text.starts_with("/*!"))
}

/// Splits a client-side `DELIMITER` script into `(statement_text, byte_range_in_sql)` pairs.
/// Pure comment fragments (such as `-- Dump completed`) are skipped so MySQL will not error with 1065.
pub fn split_delimiter_script_spans(sql: &str) -> Option<Vec<(String, Range<usize>)>> {
    let has_directive = sql.lines().any(|line| {
        let mut parts = line.split_whitespace();
        parts
            .next()
            .is_some_and(|w| w.eq_ignore_ascii_case("DELIMITER"))
            && parts.next().is_some()
    });
    if !has_directive {
        return None;
    }

    let mut delimiter = ";".to_owned();
    let mut statements: Vec<(String, Range<usize>)> = Vec::new();
    let mut current = String::new();
    let mut stmt_start: Option<usize> = None;
    let mut stmt_end = 0usize;
    let mut in_quote: Option<u8> = None;
    let mut in_block_comment = false;
    let mut line_offset = 0usize;

    let push_stmt = |current: &mut String,
                     stmt_start: &mut Option<usize>,
                     stmt_end: usize,
                     statements: &mut Vec<(String, Range<usize>)>| {
        let trimmed = current.trim();
        if !trimmed.is_empty() && has_executable_sql(trimmed) {
            let start = stmt_start.unwrap_or(0);
            let end = stmt_end.max(start);
            statements.push((trimmed.to_owned(), start..end));
        }
        current.clear();
        *stmt_start = None;
    };

    for raw_line in sql.split_inclusive('\n') {
        if in_quote.is_none() && !in_block_comment {
            let mut parts = raw_line.split_whitespace();
            if parts
                .next()
                .is_some_and(|w| w.eq_ignore_ascii_case("DELIMITER"))
                && let Some(new_delim) = parts.next()
            {
                push_stmt(&mut current, &mut stmt_start, stmt_end, &mut statements);
                delimiter = new_delim.to_owned();
                line_offset += raw_line.len();
                continue;
            }
        }

        let bytes = raw_line.as_bytes();
        let mut i = 0usize;
        let mut in_line_comment = false;
        while i < bytes.len() {
            let abs = line_offset + i;
            if in_line_comment {
                let ch = raw_line[i..].chars().next().unwrap();
                current.push(ch);
                if !ch.is_whitespace() {
                    stmt_start.get_or_insert(abs);
                    stmt_end = abs + ch.len_utf8();
                }
                i += ch.len_utf8();
                continue;
            }
            if in_block_comment {
                if raw_line[i..].starts_with("*/") {
                    current.push_str("*/");
                    stmt_start.get_or_insert(abs);
                    stmt_end = abs + 2;
                    i += 2;
                    in_block_comment = false;
                } else {
                    let ch = raw_line[i..].chars().next().unwrap();
                    current.push(ch);
                    if !ch.is_whitespace() {
                        stmt_start.get_or_insert(abs);
                        stmt_end = abs + ch.len_utf8();
                    }
                    i += ch.len_utf8();
                }
                continue;
            }
            if let Some(q) = in_quote {
                let b = bytes[i];
                if b == b'\\' && q != b'`' && i + 1 < bytes.len() {
                    let c1 = raw_line[i..].chars().next().unwrap();
                    current.push(c1);
                    i += c1.len_utf8();
                    let c2 = raw_line[i..].chars().next().unwrap();
                    current.push(c2);
                    i += c2.len_utf8();
                    stmt_start.get_or_insert(abs);
                    stmt_end = line_offset + i;
                    continue;
                }
                if b == q {
                    if bytes.get(i + 1) == Some(&q) {
                        current.push(q as char);
                        current.push(q as char);
                        i += 2;
                        stmt_start.get_or_insert(abs);
                        stmt_end = line_offset + i;
                        continue;
                    }
                    in_quote = None;
                }
                let ch = raw_line[i..].chars().next().unwrap();
                current.push(ch);
                stmt_start.get_or_insert(abs);
                stmt_end = abs + ch.len_utf8();
                i += ch.len_utf8();
                continue;
            }

            if raw_line[i..].starts_with("/*") {
                current.push_str("/*");
                stmt_start.get_or_insert(abs);
                stmt_end = abs + 2;
                i += 2;
                in_block_comment = true;
                continue;
            }
            if bytes[i] == b'#'
                || (raw_line[i..].starts_with("--")
                    && bytes
                        .get(i + 2)
                        .is_none_or(|c| c.is_ascii_whitespace() || c.is_ascii_control()))
            {
                in_line_comment = true;
                let ch = raw_line[i..].chars().next().unwrap();
                current.push(ch);
                stmt_start.get_or_insert(abs);
                stmt_end = abs + ch.len_utf8();
                i += ch.len_utf8();
                continue;
            }
            if matches!(bytes[i], b'\'' | b'"' | b'`') {
                in_quote = Some(bytes[i]);
                current.push(bytes[i] as char);
                stmt_start.get_or_insert(abs);
                stmt_end = abs + 1;
                i += 1;
                continue;
            }
            if !delimiter.is_empty() && raw_line[i..].starts_with(&delimiter) {
                push_stmt(&mut current, &mut stmt_start, stmt_end, &mut statements);
                i += delimiter.len();
                continue;
            }

            let ch = raw_line[i..].chars().next().unwrap();
            current.push(ch);
            if !ch.is_whitespace() {
                stmt_start.get_or_insert(abs);
                stmt_end = abs + ch.len_utf8();
            }
            i += ch.len_utf8();
        }
        line_offset += raw_line.len();
    }

    push_stmt(&mut current, &mut stmt_start, stmt_end, &mut statements);
    Some(statements)
}

/// Splits a client-side `DELIMITER` script (used by stored procedures, functions, triggers, events)
/// into individual SQL statements executable directly via MySQL wire protocol.
/// Returns `None` when the script does not contain any `DELIMITER` directive.
pub fn split_delimiter_script(sql: &str) -> Option<Vec<String>> {
    split_delimiter_script_spans(sql).map(|v| v.into_iter().map(|(s, _)| s).collect())
}

fn comparison(token: &str) -> bool {
    matches!(
        token,
        "=" | "<>" | "!=" | "<" | ">" | "<=" | ">=" | "<=>" | ":="
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use completion::{Choices, Context, Position};

    #[test]
    fn formats_sql_without_changing_mysql_payloads() {
        let sql = "select `订单`,count(*),_utf8mb4'A; FROM  B',@v from offset where `id`>=1.3e-4; # later\nselect db.`group` from t";
        let formatted = format_range(sql, 0..sql.len()).unwrap();
        assert!(formatted.contains("\nFROM offset\nWHERE `id` >= 1.3e-4"));
        assert!(formatted.contains("count(*)") && formatted.contains("_utf8mb4'A; FROM  B'"));
        assert!(formatted.contains("; # later\nSELECT"));
        assert_eq!(
            formatted,
            format_range(&formatted, 0..formatted.len()).unwrap()
        );
        assert!(format_range(sql, sql.find("FROM  B").unwrap()..sql.len()).is_err());
        let script = "DELIMITER //\nCREATE PROCEDURE p() BEGIN SELECT 1; END//\nDELIMITER ;";
        assert!(format_range(script, 0..script.len()).is_err());
        assert!(check(script).partial);
    }

    #[test]
    fn checks_multiple_statements_and_unicode_locations() {
        let sql = "select '中文;';\nselect from x;\nselect (2 + );";
        let check = check(sql);
        assert_eq!(check.issues.len(), 2, "{check:?}");
        assert_eq!((check.issues[0].line, check.issues[0].column), (2, 7));
        assert_eq!(check.issues[1].line, 3);
        assert!(
            super::check(
                "SELECT a.id, COUNT(*) FROM `订单` AS a GROUP BY a.id; # ok\nSELECT 'it''s fine';"
            )
            .issues
            .is_empty()
        );
        assert_eq!(super::check("SELECT '中文").issues[0].column, 8);
    }

    #[test]
    fn resolves_quoted_names_aliases_and_the_current_statement() {
        let sql = "USE `开发`; SELECT o.`金` FROM `商店`.`订单` AS o JOIN stock s ON s.id=o.id;";
        let caret = sql.find("金").unwrap() + "金".len();
        let ctx = Context::at(sql, caret).unwrap();
        assert_eq!(&sql[ctx.range.clone()], "`金`");
        assert_eq!(ctx.prefix, "金");
        assert_eq!(ctx.qualifier.as_deref(), Some("o"));
        assert_eq!(ctx.schema.as_deref(), Some("开发"));
        assert_eq!(ctx.sources[0].schema.as_deref(), Some("商店"));
        assert_eq!(ctx.sources[0].table, "订单");
        assert_eq!(ctx.sources[0].alias.as_deref(), Some("o"));
        assert_eq!(ctx.sources[1].alias.as_deref(), Some("s"));
        assert!(Context::at("SELECT 'from x", 14).is_none());
        assert!(Context::at("# from x", 8).is_none());
        let sql = "SELECT * FROM `db`.";
        let ctx = Context::at(sql, sql.len()).unwrap();
        assert_eq!(ctx.position, Position::Relation);
        assert_eq!(ctx.qualifier.as_deref(), Some("db"));
        let mut items = Choices::new(&ctx);
        items.identifier("Order`Lines", completion::ChoiceKind::Table, None);
        assert_eq!(items.finish()[0].insert, "`Order``Lines`");
    }

    #[test]
    fn detects_pure_select_scripts_safely() {
        assert!(is_pure_select_script("SELECT * FROM users"));
        assert!(is_pure_select_script(
            "-- comment\nWITH cte AS (SELECT 1) SELECT * FROM cte;"
        ));
        assert!(is_pure_select_script("SELECT 1; SELECT 2;"));
        assert!(!is_pure_select_script(""));
        assert!(!is_pure_select_script("INSERT INTO t SELECT * FROM s"));
        assert!(!is_pure_select_script(
            "SELECT * INTO OUTFILE '/tmp/a' FROM t"
        ));
        assert!(!is_pure_select_script(
            "SET SESSION sql_select_limit = 5; SELECT 1"
        ));
        assert!(!is_pure_select_script("UPDATE t SET x = 1"));
    }

    #[test]
    fn extracts_statement_at_cursor_and_classifies_risk() {
        let sql =
            "SELECT 'a;b' FROM t1;\n-- second\nSELECT * FROM t2 WHERE id = 2;\nDELETE FROM t3;";
        let p1 = sql.find("t1").unwrap();
        assert_eq!(&sql[statement_at(sql, p1).unwrap()], "SELECT 'a;b' FROM t1");
        let p2 = sql.find("t2").unwrap();
        assert_eq!(
            &sql[statement_at(sql, p2).unwrap()],
            "SELECT * FROM t2 WHERE id = 2"
        );
        let p3 = sql.find("t3").unwrap();
        let s3 = &sql[statement_at(sql, p3).unwrap()];
        assert_eq!(s3, "DELETE FROM t3");
        assert_eq!(
            write_statement_risk(s3),
            WriteRisk::Dangerous("DELETE without WHERE clause")
        );
        assert_eq!(
            write_statement_risk("UPDATE users SET active = 1 WHERE id = 5"),
            WriteRisk::SafeWrite
        );
        assert_eq!(
            write_statement_risk("SELECT * FROM users"),
            WriteRisk::ReadOnly
        );
        assert_eq!(
            transaction_change("START TRANSACTION; INSERT INTO a VALUES (1)"),
            Some(true)
        );
        assert_eq!(transaction_change("ROLLBACK TO SAVEPOINT sp1"), None);
        assert_eq!(transaction_change("COMMIT"), Some(false));
        let parens = "SELECT (1 + (2 * 3))";
        let open = parens.find("(1").unwrap();
        assert_eq!(matching_paren(parens, open), Some((open, parens.len() - 1)));
    }

    #[test]
    fn paginates_plain_select_and_splits_delimiter_scripts() {
        assert_eq!(
            paginated_select("SELECT * FROM users WHERE active = 1;", 101, 200).unwrap(),
            "SELECT * FROM users WHERE active = 1\nLIMIT 101 OFFSET 200"
        );
        assert_eq!(
            paginated_select("SELECT * FROM users -- trailing comment", 51, 0).unwrap(),
            "SELECT * FROM users -- trailing comment\nLIMIT 51"
        );
        assert!(paginated_select("SELECT * FROM users LIMIT 10;", 51, 0).is_none());
        assert!(paginated_select("SELECT 1; SELECT 2;", 51, 0).is_none());
        assert!(paginated_select("SELECT * FROM users FOR UPDATE", 51, 0).is_none());
        assert!(paginated_select("SHOW TABLES", 51, 0).is_none());
        assert!(
            count_query_sql("SELECT id FROM users;")
                .unwrap()
                .contains("COUNT(*)")
        );

        let script = "USE `app`;\nDROP PROCEDURE IF EXISTS `app`.`p`;\nDELIMITER $$\nCREATE PROCEDURE `app`.`p`()\nBEGIN\n  SELECT '$$ not end';\n  SELECT 1;\nEND$$\nDELIMITER ;\n";
        let stmts = split_delimiter_script(script).unwrap();
        assert_eq!(stmts.len(), 3);
        assert_eq!(stmts[0], "USE `app`");
        assert_eq!(stmts[1], "DROP PROCEDURE IF EXISTS `app`.`p`");
        assert!(stmts[2].contains("SELECT '$$ not end';") && stmts[2].ends_with("END"));
        assert!(split_delimiter_script("SELECT 1; SELECT 2;").is_none());
    }

    #[test]
    fn transform_case_preserves_strings_comments_numbers_and_introducers() {
        let sql = "select _utf8mb4'Hello World', \"MixedCase\", 1.3e-4, x'4a', a.user_name from users a -- Keep Comment\n/* Keep Block */ where status = 'Active';";
        let upper = transform_case_range(sql, 0..sql.len(), true);
        assert_eq!(
            upper,
            "SELECT _utf8mb4'Hello World', \"MixedCase\", 1.3e-4, x'4a', A.USER_NAME FROM USERS A -- Keep Comment\n/* Keep Block */ WHERE STATUS = 'Active';"
        );
        let lower = transform_case_range(&upper, 0..upper.len(), false);
        assert_eq!(lower, sql);
    }

    #[test]
    fn formats_sql_with_configurable_rules_and_stays_idempotent() {
        let sample = "with active as (select id, name from users where active=1) select u.id, u.name, count(*) over (partition by u.dept_id order by u.id), case when u.score>=90 then 'A' else 'B' end as grade from active u left join orders o on o.user_id=u.id and o.status='paid' where u.created_at between '2026-01-01' and '2026-12-31' and u.flag=-1 group by u.id, u.name order by u.id desc limit 20;";

        // 1. Default rules: clean multi-line SELECT, CTE indentation, JOIN ON indent,
        //    AND break (but BETWEEN...AND preserved!), CASE WHEN formatting, compact window fn.
        let def =
            format_range_with_config(sample, 0..sample.len(), 4, &SqlFormat::default()).unwrap();
        assert!(
            def.contains("WITH active AS (\n    SELECT\n        id,\n        name"),
            "{def}"
        );
        assert!(
            def.contains("LEFT JOIN orders o\n    ON o.user_id = u.id\n    AND o.status = 'paid'"),
            "{def}"
        );
        assert!(
            def.contains("BETWEEN '2026-01-01' AND '2026-12-31'\n    AND u.flag = -1"),
            "{def}"
        );
        assert!(
            def.contains("count(*) OVER (PARTITION BY u.dept_id ORDER BY u.id)"),
            "{def}"
        );
        assert!(
            def.contains(
                "CASE\n        WHEN u.score >= 90 THEN 'A'\n        ELSE 'B'\n    END AS grade"
            ),
            "{def}"
        );
        assert_eq!(
            def,
            format_range_with_config(&def, 0..def.len(), 4, &SqlFormat::default()).unwrap(),
            "default formatting must be idempotent"
        );

        // 2. Leading comma + lowercase keywords + break GROUP BY / ORDER BY + 2-space indent.
        let custom = SqlFormat {
            keyword_case: KeywordCase::Lower,
            select_columns: ListLayout::NewLineEach,
            comma_style: CommaStyle::Leading,
            break_and_or: false,
            indent_join_on: false,
            break_group_order: true,
            format_case_expr: false,
            indent_subqueries: true,
            space_around_operators: false,
            blank_lines_between_statements: 0,
        };
        let formatted_custom =
            format_range_with_config(sample, 0..sample.len(), 2, &custom).unwrap();
        assert!(
            formatted_custom.contains("select\n  u.id\n  , u.name"),
            "{formatted_custom}"
        );
        assert!(
            formatted_custom.contains("left join orders o on o.user_id=u.id and o.status='paid'"),
            "{formatted_custom}"
        );
        assert!(
            formatted_custom.contains("group by\n  u.id\n  , u.name"),
            "{formatted_custom}"
        );
        assert_eq!(
            formatted_custom,
            format_range_with_config(&formatted_custom, 0..formatted_custom.len(), 2, &custom)
                .unwrap(),
            "custom formatting must be idempotent"
        );

        // 3. Inline SELECT + Preserve keyword case + 2 blank lines between statements.
        let multi = "Select a, b From t1; select c from t2;";
        let inline_cfg = SqlFormat {
            keyword_case: KeywordCase::Preserve,
            select_columns: ListLayout::Inline,
            blank_lines_between_statements: 2,
            ..SqlFormat::default()
        };
        let formatted_inline =
            format_range_with_config(multi, 0..multi.len(), 4, &inline_cfg).unwrap();
        assert_eq!(
            formatted_inline,
            "Select a, b\nFrom t1;\n\n\nselect c\nfrom t2;"
        );
        assert_eq!(
            formatted_inline,
            format_range_with_config(&formatted_inline, 0..formatted_inline.len(), 4, &inline_cfg)
                .unwrap()
        );
    }

    #[test]
    fn hardens_write_risk_clauses_statement_splitting_and_formatting() {
        // MySQL executable comment bypasses, DELIMITER scripts, PREPARE/EXECUTE, OUTFILE, CTE DML, and NO_BACKSLASH_ESCAPES
        assert!(matches!(
            write_statement_risk("/*!50000 DROP TABLE users */"),
            WriteRisk::Dangerous(_)
        ));
        assert!(matches!(
            write_statement_risk("DELIMITER $$\nDROP TABLE users$$\nDELIMITER ;"),
            WriteRisk::Dangerous(_)
        ));
        assert_eq!(
            write_statement_risk("PREPARE s FROM 'DROP TABLE u'; EXECUTE s;"),
            WriteRisk::SafeWrite
        );
        assert!(matches!(
            write_statement_risk("SELECT * FROM users INTO OUTFILE '/tmp/out.csv'"),
            WriteRisk::Dangerous(_)
        ));
        assert!(matches!(
            write_statement_risk("WITH c AS (SELECT 1) DELETE FROM users"),
            WriteRisk::Dangerous(_)
        ));
        assert!(matches!(
            write_statement_risk("EXPLAIN ANALYZE DELETE FROM users"),
            WriteRisk::Dangerous(_)
        ));
        assert!(matches!(
            write_statement_risk("SELECT '\\'; DROP TABLE users -- '"),
            WriteRisk::Dangerous(_)
        ));
        assert_eq!(
            write_statement_risk("WITH c AS (SELECT 1) SELECT * FROM c"),
            WriteRisk::ReadOnly
        );

        // Clause fragment injection validation
        assert!(validate_clause_fragment("status = 'active' AND id > 10").is_ok());
        assert!(validate_clause_fragment("1=1; DROP TABLE users").is_err());
        assert!(validate_clause_fragment("1=1 /*!50000 OR 1=1 */").is_err());
        assert!(validate_clause_fragment("name = 'unclosed").is_err());

        // Sensitive secret redaction detector
        assert!(contains_sensitive_secret(
            "ALTER USER 'app'@'%' IDENTIFIED BY 's3cr3t'"
        ));
        assert!(contains_sensitive_secret(
            "SET PASSWORD FOR 'u'@'localhost' = 'pw'"
        ));
        assert!(!contains_sensitive_secret("SELECT id, name FROM users"));

        // statement_at handles /*! ... */; and compound BEGIN..END without swallowing following query
        let dump_like = "/*!40101 SET NAMES utf8mb4 */;\nSELECT 1;";
        let second_pos = dump_like.find("SELECT 1").unwrap();
        let second_span = statement_at(dump_like, second_pos).unwrap();
        assert_eq!(dump_like[second_span].trim(), "SELECT 1");
        let routine_and_query = "CREATE PROCEDURE p() BEGIN SELECT 1; END;\nSELECT 2;";
        let query_span = statement_at(routine_and_query, routine_and_query.len() - 2).unwrap();
        assert_eq!(routine_and_query[query_span].trim(), "SELECT 2");
        let delim_script = "DELIMITER $$\nCREATE PROCEDURE p()\nBEGIN\n  SELECT 1;\nEND$$\nDELIMITER ;\n-- trailing comment only\n";
        let stmts = split_delimiter_script(delim_script).unwrap();
        assert_eq!(stmts.len(), 1);
        assert!(stmts[0].contains("CREATE PROCEDURE p()"));

        // Paginated select handles trailing comments after semicolon
        assert!(paginated_select("SELECT 1; -- trailing note", 0, 50).is_some());

        // Formatter preserves table identifiers after UPDATE and comma-joined FROM tables
        let upd = format_range_with_config(
            "update data set status = 1 where id = 2",
            0..39,
            4,
            &SqlFormat::default(),
        )
        .unwrap();
        assert!(upd.starts_with("UPDATE data"), "{upd}");
        let comma_from = format_range_with_config(
            "select * from users, event where users.id = event.id",
            0..52,
            4,
            &SqlFormat::default(),
        )
        .unwrap();
        assert!(comma_from.contains("users, event"), "{comma_from}");

        // transform_case_range preserves backticked identifiers and non-ASCII text
        let quoted = "select `KeepCase` from users -- 备注";
        assert_eq!(
            transform_case_range(quoted, 0..quoted.len(), true),
            "SELECT `KeepCase` FROM USERS -- 备注"
        );
    }
}
