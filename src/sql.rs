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
pub fn format_range(sql: &str, range: Range<usize>) -> Result<String, &'static str> {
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
                out.push_str(&"    ".repeat((depth + usize::from(list_break)).min(24)));
            } else if !gap.is_empty() || p.text == "," || comparison(p.text) || comparison(t.text) {
                out.push(' ');
            }
        }
        // LEFT and RIGHT can be function names. Preserve original spelling for identifiers and calls.
        if keyword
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
        items.identifier("Order`Lines", "Table", None);
        assert_eq!(items.finish()[0].insert, "`Order``Lines`");
    }
}
