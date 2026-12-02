pub mod completion;
pub mod navigation;

use sqlparser::{dialect::MySqlDialect, parser::Parser};
use std::ops::Range;

pub const INTERACTIVE_LIMIT: usize = 256 * 1024;

pub const KEYWORDS: &str = "SELECT FROM WHERE AS DISTINCT ALL JOIN INNER LEFT RIGHT OUTER CROSS NATURAL ON USING AND OR NOT IN IS NULL TRUE FALSE LIKE REGEXP BETWEEN EXISTS CASE WHEN THEN ELSE END GROUP BY HAVING ORDER ASC DESC LIMIT OFFSET UNION INTERSECT EXCEPT WITH RECURSIVE OVER PARTITION ROWS RANGE WINDOW INSERT INTO VALUES VALUE UPDATE SET DELETE REPLACE IGNORE DUPLICATE KEY CREATE ALTER DROP TRUNCATE RENAME ADD MODIFY CHANGE TABLE VIEW DATABASE SCHEMA INDEX UNIQUE PRIMARY FOREIGN REFERENCES CONSTRAINT DEFAULT AUTO_INCREMENT IF CHECK GENERATED ALWAYS VIRTUAL STORED UNSIGNED COLLATE CHARACTER CHARSET ENGINE PROCEDURE FUNCTION RETURNS TRIGGER EVENT BEFORE AFTER FOR EACH ROW BEGIN DECLARE RETURN CALL SHOW DESCRIBE EXPLAIN ANALYZE USE START TRANSACTION COMMIT ROLLBACK SAVEPOINT LOCK UNLOCK GRANT REVOKE CASCADE RESTRICT TEMPORARY PREPARE EXECUTE DEALLOCATE INTERVAL DIV MOD XOR ASCENDING SEPARATOR STRAIGHT_JOIN FORCE OUTFILE INFILE LOCAL LOAD DATA";
pub const TYPES: &str = "INT INTEGER BIGINT SMALLINT TINYINT MEDIUMINT DECIMAL NUMERIC FLOAT DOUBLE REAL BIT BOOLEAN BOOL CHAR VARCHAR TEXT TINYTEXT MEDIUMTEXT LONGTEXT BINARY VARBINARY BLOB TINYBLOB MEDIUMBLOB LONGBLOB DATE DATETIME TIMESTAMP TIME YEAR JSON ENUM SET GEOMETRY";
pub const FUNCTIONS: &str = "ABS AVG CAST CEIL COALESCE CONCAT CONCAT_WS CONVERT COUNT CURDATE CURRENT_DATE CURRENT_TIMESTAMP CURRENT_USER DATABASE DATE_ADD DATE_FORMAT DATE_SUB DATEDIFF DAY DENSE_RANK FLOOR FORMAT GROUP_CONCAT IF IFNULL JSON_ARRAY JSON_ARRAYAGG JSON_CONTAINS JSON_EXTRACT JSON_OBJECT JSON_OBJECTAGG JSON_UNQUOTE LAG LAST_INSERT_ID LEAD LEFT LENGTH LOWER LPAD LTRIM MAX MIN MOD MONTH NOW NULLIF RANK REPLACE RIGHT ROUND ROW_NUMBER RPAD RTRIM STR_TO_DATE SUBSTR SUBSTRING SUM TIMESTAMPDIFF TRIM UPPER UUID VERSION YEAR";
pub fn in_words(word: &str, list: &str) -> bool {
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
                } else if c == b'\\' && b != b'`' && i < bytes.len() {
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
/// Comments and strings are handled accurately; compound routine scripts return the whole buffer.
pub fn statement_at(sql: &str, byte: usize) -> Option<Range<usize>> {
    let tokens = lex(sql);
    if tokens.is_empty() {
        return None;
    }
    if server_script(&tokens) {
        let start = tokens.first()?.start;
        let end = tokens.last()?.end();
        return Some(start..end);
    }
    let mut statements: Vec<(usize, usize, usize)> = Vec::new();
    let mut begin: Option<usize> = None;
    let mut end = 0usize;
    let mut has_code = false;
    for token in &tokens {
        if token.text == ";" {
            if let Some(start) = begin
                && has_code
            {
                statements.push((start, end, token.end()));
            }
            begin = None;
            has_code = false;
            continue;
        }
        if begin.is_none() && token.kind != Kind::Comment {
            begin = Some(token.start);
        }
        if token.kind != Kind::Comment {
            has_code = true;
            end = token.end();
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

/// Classifies whether SQL writes data/schema or performs dangerous unguarded operations.
pub fn write_statement_risk(sql: &str) -> WriteRisk {
    let tokens = lex(sql);
    let mut risk = WriteRisk::ReadOnly;
    for stmt in tokens.split(|t| t.text == ";") {
        let code: Vec<_> = stmt.iter().filter(|t| t.kind != Kind::Comment).collect();
        let Some(first) = code.first() else {
            continue;
        };
        if first.is("DROP") {
            return WriteRisk::Dangerous("DROP statement");
        }
        if first.is("TRUNCATE") {
            return WriteRisk::Dangerous("TRUNCATE TABLE statement");
        }
        if first.is("DELETE") || first.is("UPDATE") {
            let mut depth = 0usize;
            let mut has_where = false;
            for t in &code {
                match t.text {
                    "(" => depth += 1,
                    ")" => depth = depth.saturating_sub(1),
                    _ if depth == 0 && t.kind == Kind::Word && t.is("WHERE") => {
                        has_where = true;
                        break;
                    }
                    _ => {}
                }
            }
            if !has_where {
                return WriteRisk::Dangerous(if first.is("DELETE") {
                    "DELETE without WHERE clause"
                } else {
                    "UPDATE without WHERE clause"
                });
            }
            risk = WriteRisk::SafeWrite;
        } else if in_words(
            first.text,
            "INSERT REPLACE ALTER CREATE RENAME GRANT REVOKE LOAD CALL LOCK",
        ) {
            risk = WriteRisk::SafeWrite;
        } else if first.is("WITH") {
            let mut depth = 0usize;
            for t in &code {
                match t.text {
                    "(" => depth += 1,
                    ")" => depth = depth.saturating_sub(1),
                    _ if depth == 0
                        && t.kind == Kind::Word
                        && in_words(t.text, "INSERT UPDATE DELETE REPLACE") =>
                    {
                        risk = WriteRisk::SafeWrite;
                        break;
                    }
                    _ => {}
                }
            }
        }
    }
    risk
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

// Retain original token spelling and adjacency for identifiers, operators, literals and comments.
// Only layout and unambiguous clause keywords change, including inside nested SELECTs.
#[allow(dead_code)]
pub fn format_range(sql: &str, range: Range<usize>) -> Result<String, &'static str> {
    format_range_with_options(sql, range, 4, true)
}

pub fn format_range_with_options(
    sql: &str,
    range: Range<usize>,
    tab_size: usize,
    uppercase_keywords: bool,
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
    let mut out = String::with_capacity(input.len());
    let mut depth = 0usize;
    let mut list = vec![false];
    out.push_str(&input[..tokens[0].start]);
    for (i, &t) in tokens.iter().enumerate() {
        let prev = i.checked_sub(1).map(|j| tokens[j]);
        let gap = prev.map_or("", |p| &input[p.end()..t.start]);
        let word = t.kind == Kind::Word && !prev.is_some_and(|p| p.text == "." || p.text == "@");
        let keyword = word
            && in_words(
                t.text,
                "SELECT FROM WHERE GROUP BY ORDER HAVING LIMIT INNER LEFT RIGHT CROSS OUTER JOIN ON UNION ALL AS AND OR UPDATE INSERT DELETE INTO VALUES SET WITH DISTINCT",
            );
        let joining = prev.is_some_and(|p| {
            in_words(p.text, "LEFT RIGHT INNER OUTER CROSS NATURAL STRAIGHT_JOIN")
        });
        let clause = keyword
            && (in_words(t.text, "FROM WHERE HAVING LIMIT UNION VALUES SET")
                || (in_words(t.text, "GROUP ORDER")
                    && tokens.get(i + 1).is_some_and(|n| n.is("BY")))
                || (in_words(t.text, "LEFT RIGHT CROSS INNER")
                    && tokens
                        .get(i + 1)
                        .is_some_and(|n| n.is("JOIN") || n.is("OUTER")))
                || (t.is("JOIN") && !joining));
        if t.text == ")" {
            depth = depth.saturating_sub(1);
            if list.len() > 1 {
                list.pop();
            }
        }
        if let Some(p) = prev {
            let line_comment = p.kind == Kind::Comment && !p.text.starts_with("/*");
            let list_break = p.text == "," && list.last() == Some(&true);
            if p.text == ";" && t.kind != Kind::Comment {
                out.push_str("\n\n");
            } else if line_comment
                || clause
                || list_break
                || (t.kind == Kind::Comment && gap.contains('\n'))
            {
                out.push('\n');
                out.push_str(&indent_unit.repeat((depth + usize::from(list_break)).min(24)));
            } else if !gap.is_empty() || p.text == "," || comparison(p.text) || comparison(t.text) {
                out.push(' ');
            }
        }
        // LEFT and RIGHT can be function names. Preserve original spelling for identifiers and calls.
        if uppercase_keywords
            && keyword
            && !tokens
                .get(i + 1)
                .is_some_and(|n| n.text == "." || n.text == "(")
        {
            out.push_str(&t.text.to_ascii_uppercase());
        } else {
            out.push_str(t.text);
        }
        if t.text == "(" {
            depth += 1;
            list.push(false);
        }
        if t.text == ";" {
            depth = 0;
            list.clear();
            list.push(false);
        }
        if word && (t.is("SELECT") || clause) {
            *list.last_mut().unwrap() = t.is("SELECT") || t.is("SET");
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
    let trimmed = sql.trim_end();
    let without_semi = trimmed.strip_suffix(';').unwrap_or(trimmed).trim_end();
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

/// Splits a client-side `DELIMITER` script (used by stored procedures, functions, triggers, events)
/// into individual SQL statements executable directly via MySQL wire protocol.
/// Returns `None` when the script does not contain any `DELIMITER` directive.
pub fn split_delimiter_script(sql: &str) -> Option<Vec<String>> {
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
    let mut statements = Vec::new();
    let mut current = String::new();
    let mut in_quote: Option<u8> = None;
    let mut in_block_comment = false;

    for raw_line in sql.split_inclusive('\n') {
        if in_quote.is_none() && !in_block_comment {
            let mut parts = raw_line.split_whitespace();
            if parts
                .next()
                .is_some_and(|w| w.eq_ignore_ascii_case("DELIMITER"))
                && let Some(new_delim) = parts.next()
            {
                let pending = current.trim();
                if !pending.is_empty() {
                    statements.push(pending.to_owned());
                }
                current.clear();
                delimiter = new_delim.to_owned();
                continue;
            }
        }

        let bytes = raw_line.as_bytes();
        let mut i = 0usize;
        let mut in_line_comment = false;
        while i < bytes.len() {
            if in_line_comment {
                current.push(raw_line[i..].chars().next().unwrap());
                i += raw_line[i..].chars().next().unwrap().len_utf8();
                continue;
            }
            if in_block_comment {
                if raw_line[i..].starts_with("*/") {
                    current.push_str("*/");
                    i += 2;
                    in_block_comment = false;
                } else {
                    let ch = raw_line[i..].chars().next().unwrap();
                    current.push(ch);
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
                    continue;
                }
                if b == q {
                    if bytes.get(i + 1) == Some(&q) {
                        current.push(q as char);
                        current.push(q as char);
                        i += 2;
                        continue;
                    }
                    in_quote = None;
                }
                let ch = raw_line[i..].chars().next().unwrap();
                current.push(ch);
                i += ch.len_utf8();
                continue;
            }

            if raw_line[i..].starts_with("/*") {
                current.push_str("/*");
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
                i += ch.len_utf8();
                continue;
            }
            if matches!(bytes[i], b'\'' | b'"' | b'`') {
                in_quote = Some(bytes[i]);
                current.push(bytes[i] as char);
                i += 1;
                continue;
            }
            if !delimiter.is_empty() && raw_line[i..].starts_with(&delimiter) {
                let stmt = current.trim();
                if !stmt.is_empty() {
                    statements.push(stmt.to_owned());
                }
                current.clear();
                i += delimiter.len();
                continue;
            }

            let ch = raw_line[i..].chars().next().unwrap();
            current.push(ch);
            i += ch.len_utf8();
        }
    }

    let trailing = current.trim();
    if !trailing.is_empty() {
        statements.push(trailing.to_owned());
    }
    Some(statements)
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
}
