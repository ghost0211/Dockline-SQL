use super::{FUNCTIONS, KEYWORDS, Kind, TYPES, Token, in_words, lex};
use crate::db::identifier;
use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub schema: Option<String>,
    pub table: String,
    pub alias: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Position {
    Schema,
    Expression,
    Relation,
    Procedure,
    Variable,
}

pub struct Context {
    pub range: Range<usize>,
    pub prefix: String,
    pub position: Position,
    pub qualifier: Option<String>,
    pub owner: Option<String>,
    pub sources: Vec<Source>,
    ctes: Vec<(String, Vec<String>)>,
    variables: Vec<String>,
    pub schema: Option<String>,
    pub next_paren: bool,
    pub next_dot: bool,
    quoted: bool,
}

fn parenthesized<'a, 's>(
    tokens: &'a [Token<'s>],
    start: usize,
) -> Option<(&'a [Token<'s>], usize)> {
    if tokens.get(start)?.text != "(" {
        return None;
    }
    let mut depth = 1;
    for (i, t) in tokens.iter().enumerate().skip(start + 1) {
        match t.text {
            "(" => depth += 1,
            ")" => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return Some((&tokens[start + 1..i], i + 1));
        }
    }
    None
}

fn extract_select_columns(body: &[Token<'_>]) -> Vec<String> {
    let mut columns = Vec::new();
    let Some(select_pos) = body.iter().position(|t| t.is("SELECT")) else {
        return columns;
    };
    let mut depth = 0;
    let mut begin = select_pos + 1;
    if body
        .get(begin)
        .is_some_and(|t| in_words(t.text, "DISTINCT ALL"))
    {
        begin += 1;
    }
    let mut field_start = begin;
    for end in begin..=body.len() {
        let current = body.get(end);
        if depth == 0 && current.is_none_or(|t| t.text == "," || t.is("FROM")) {
            let field = &body[field_start..end];
            if let Some(last) = field.last().and_then(|last| last.name())
                && (field.len() == 1
                    || field
                        .get(field.len().saturating_sub(2))
                        .is_some_and(|t| t.is("AS") || t.text == ".")
                    || (field.len() >= 2 && alias_name(*field.last().unwrap()).is_some()))
            {
                columns.push(last);
            }
            if !current.is_some_and(|t| t.text == ",") {
                break;
            }
            field_start = end + 1;
        }
        match current.map(|t| t.text) {
            Some("(") => depth += 1,
            Some(")") => depth -= 1,
            _ => {}
        }
    }
    columns
}

fn common_tables(tokens: &[Token<'_>]) -> Vec<(String, Vec<String>)> {
    let mut tables = Vec::new();
    if !tokens.first().is_some_and(|t| t.is("WITH")) {
        return tables;
    }
    let mut i = 1 + usize::from(tokens.get(1).is_some_and(|t| t.is("RECURSIVE")));
    while let Some(name) = tokens.get(i).and_then(|t| t.name()) {
        i += 1;
        let mut columns = Vec::new();
        if let Some((names, next)) = parenthesized(tokens, i) {
            columns.extend(names.iter().filter_map(|t| t.name()));
            i = next;
        }
        if !tokens.get(i).is_some_and(|t| t.is("AS")) {
            break;
        }
        let Some((body, next)) = parenthesized(tokens, i + 1) else {
            break;
        };
        if columns.is_empty() && body.first().is_some_and(|t| t.is("SELECT")) {
            columns = extract_select_columns(body);
        }
        tables.push((name, columns));
        if !tokens.get(next).is_some_and(|t| t.text == ",") {
            break;
        }
        i = next + 1;
    }
    tables
}

fn alias_name(token: Token<'_>) -> Option<String> {
    if token.kind == Kind::Identifier
        || (token.kind == Kind::Word && !in_words(token.text, KEYWORDS))
    {
        token.name()
    } else {
        None
    }
}

// A subquery can see its enclosing aliases, but aliases inside a sibling subquery are hidden.
fn query_scopes(tokens: &[Token<'_>], caret: usize) -> (Vec<usize>, Vec<Option<usize>>) {
    let mut parents = vec![0];
    let mut token_scopes = Vec::with_capacity(tokens.len());
    let mut brackets = Vec::new();
    let mut scope = 0;
    let mut active = 0;
    for (i, token) in tokens.iter().enumerate() {
        if token.text == ")" {
            scope = brackets.pop().unwrap_or(0);
        }
        token_scopes.push(scope);
        if token.text == "(" {
            brackets.push(scope);
            if tokens
                .get(i + 1)
                .is_some_and(|t| t.is("SELECT") || t.is("WITH"))
            {
                parents.push(scope);
                scope = parents.len() - 1;
            }
        }
        if token.start < caret {
            active = scope;
        }
    }
    let mut distance = vec![None; parents.len()];
    for depth in 0..parents.len() {
        distance[active] = Some(depth);
        if active == 0 {
            break;
        }
        active = parents[active];
    }
    (token_scopes, distance)
}

fn relations(tokens: &[Token<'_>], caret: usize) -> (Vec<Source>, Vec<(String, Vec<String>)>) {
    let (scopes, distance) = query_scopes(tokens, caret);
    let mut sources = Vec::new();
    let mut derived = Vec::new();
    for (i, t) in tokens.iter().enumerate() {
        let Some(depth) = distance[scopes[i]] else {
            continue;
        };
        if !in_words(t.text, "FROM JOIN UPDATE INTO STRAIGHT_JOIN") {
            continue;
        }
        let mut index = i + 1;
        loop {
            if let Some((body, next)) = parenthesized(tokens, index)
                && body
                    .first()
                    .is_some_and(|tok| tok.is("SELECT") || tok.is("WITH"))
            {
                let mut alias_idx = next;
                if tokens.get(alias_idx).is_some_and(|tok| tok.is("AS")) {
                    alias_idx += 1;
                }
                if let Some(alias) = tokens.get(alias_idx).and_then(|tok| alias_name(*tok)) {
                    let cols = extract_select_columns(body);
                    derived.push((alias.clone(), cols));
                    sources.push((
                        depth,
                        Source {
                            schema: None,
                            table: alias.clone(),
                            alias: Some(alias),
                        },
                    ));
                    index = alias_idx + 1;
                } else {
                    break;
                }
            } else if let Some(first) = tokens.get(index).and_then(|t| t.name()) {
                index += 1;
                let (schema, table) = if tokens.get(index).is_some_and(|t| t.text == ".") {
                    let Some(name) = tokens.get(index + 1).and_then(|t| t.name()) else {
                        break;
                    };
                    index += 2;
                    (Some(first), name)
                } else {
                    (None, first)
                };
                if tokens.get(index).is_some_and(|t| t.is("AS")) {
                    index += 1;
                }
                let alias = tokens.get(index).and_then(|t| alias_name(*t));
                if alias.is_some() {
                    index += 1;
                }
                let source = Source {
                    schema,
                    table,
                    alias,
                };
                sources.push((depth, source));
            } else {
                break;
            }
            if !t.is("FROM") || !tokens.get(index).is_some_and(|t| t.text == ",") {
                break;
            }
            index += 1;
        }
    }
    sources.sort_by_key(|(depth, _)| *depth);
    let mut aliases = std::collections::HashSet::new();
    let mut visible = Vec::new();
    for (_, source) in sources {
        if source
            .alias
            .as_ref()
            .is_some_and(|alias| !aliases.insert(alias.to_lowercase()))
            || visible.contains(&source)
        {
            continue;
        }
        visible.push(source);
        if visible.len() == 12 {
            break;
        }
    }
    (visible, derived)
}

fn in_from_comma_list(statement: &[Token<'_>], idx: usize) -> bool {
    if idx == 0 || statement[idx - 1].text != "," {
        return false;
    }
    let mut depth = 0usize;
    for tok in statement[..idx].iter().rev() {
        match tok.text {
            ")" => depth += 1,
            "(" => {
                if depth == 0 {
                    return false;
                }
                depth -= 1;
            }
            _ if depth == 0 && tok.kind == Kind::Word => {
                if tok.is("FROM") {
                    return true;
                }
                if in_words(
                    tok.text,
                    "SELECT WHERE GROUP HAVING ORDER LIMIT UNION SET VALUES INSERT UPDATE DELETE WITH",
                ) {
                    return false;
                }
            }
            _ => {}
        }
    }
    false
}

pub fn last_use(sql: &str) -> Option<String> {
    if !sql
        .as_bytes()
        .windows(3)
        .any(|s| s.eq_ignore_ascii_case(b"use"))
    {
        return None;
    }
    let tokens = lex(sql);
    tokens
        .split(|t| t.text == ";")
        .filter_map(|s| {
            let mut code = s.iter().filter(|t| t.kind != Kind::Comment);
            if !code.next()?.is("USE") {
                return None;
            }
            let name = code.next()?.name()?;
            code.next().is_none().then_some(name)
        })
        .next_back()
}

impl Context {
    pub(super) fn cte(&self, table: &str) -> Option<&[String]> {
        self.ctes
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(table))
            .map(|(_, cols)| cols.as_slice())
    }

    pub fn cte_columns(&self, source: &Source) -> Option<&[String]> {
        if source.schema.is_some() {
            return None;
        }
        self.cte(&source.table)
    }
    pub fn at(sql: &str, caret: usize) -> Option<Self> {
        let mut tokens = lex(sql);
        let current = tokens.iter().find(|t| t.start < caret && caret <= t.end());
        let mut prefix = String::new();
        let mut range = caret..caret;
        let mut quoted = false;
        if let Some(t) = current {
            match t.kind {
                Kind::Comment if caret < t.end() || !t.closed || !t.text.starts_with("/*") => {
                    return None;
                }
                Kind::String if caret < t.end() || !t.closed => return None,
                Kind::Word | Kind::Identifier | Kind::Variable => {
                    quoted = t.kind == Kind::Identifier;
                    let raw = &sql[t.start..caret];
                    prefix = if quoted {
                        let contents = &raw[1..];
                        let contents = if t.closed && caret == t.end() {
                            &contents[..contents.len() - 1]
                        } else {
                            contents
                        };
                        contents.replace("``", "`")
                    } else {
                        raw.into()
                    };
                    range = t.start..if quoted && t.closed { t.end() } else { caret };
                }
                Kind::Number => return None,
                _ => {}
            }
        }
        if quoted && range.end == caret && current.is_some_and(|t| !t.closed) && caret < sql.len() {
            tokens.retain(|t| t.start < range.start);
            tokens.extend(lex(&sql[caret..]).into_iter().map(|mut t| {
                t.start += caret;
                t
            }));
        }
        let start = tokens
            .iter()
            .rfind(|t| t.text == ";" && t.end() <= range.start)
            .map_or(0, |t| t.end());
        let statement: Vec<_> = tokens
            .iter()
            .copied()
            .skip_while(|t| t.start < start)
            .take_while(|t| t.text != ";")
            .filter(|t| t.kind != Kind::Comment)
            .collect();
        let before = statement.partition_point(|t| t.end() <= range.start);
        let mut idx = before;
        let mut qualifiers = Vec::new();
        while idx >= 2 && statement[idx - 1].text == "." {
            let Some(name) = statement[idx - 2].name() else {
                break;
            };
            qualifiers.push(name);
            idx -= 2;
        }
        let position = if prefix.starts_with('@') {
            Position::Variable
        } else if idx > 0 && statement[idx - 1].is("USE") {
            Position::Schema
        } else if idx > 0 && statement[idx - 1].is("CALL") {
            Position::Procedure
        } else if (idx > 0
            && in_words(
                statement[idx - 1].text,
                "FROM JOIN UPDATE INTO STRAIGHT_JOIN TABLE",
            ))
            || in_from_comma_list(&statement, idx)
        {
            Position::Relation
        } else {
            Position::Expression
        };
        let after = sql[range.end..].trim_start();
        let (sources, derived) = relations(&statement, caret);
        let mut ctes = common_tables(&statement);
        ctes.extend(derived);
        Some(Self {
            range: range.clone(),
            prefix,
            position,
            qualifier: qualifiers.first().cloned(),
            owner: qualifiers.get(1).cloned(),
            schema: last_use(&sql[..start]),
            sources,
            ctes,
            variables: tokens
                .iter()
                .filter(|t| t.kind == Kind::Variable && t.end() <= range.start)
                .map(|t| t.text.to_owned())
                .collect(),
            next_paren: after.starts_with('('),
            next_dot: after.starts_with('.'),
            quoted,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChoiceKind {
    Column,
    Alias,
    Variable,
    Table,
    View,
    Cte,
    Schema,
    Procedure,
    Function,
    Keyword,
    BuiltIn,
    Type,
    Snippet,
}

impl ChoiceKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Column => "Column",
            Self::Alias => "Alias",
            Self::Variable => "Variable",
            Self::Table => "Table",
            Self::View => "View",
            Self::Cte => "CTE",
            Self::Schema => "Schema",
            Self::Procedure => "Procedure",
            Self::Function => "Function",
            Self::Keyword => "Keyword",
            Self::BuiltIn => "Built-in",
            Self::Type => "Type",
            Self::Snippet => "Snippet",
        }
    }

    pub fn tag(self) -> &'static str {
        match self {
            Self::Column => "COL",
            Self::Alias => "ALS",
            Self::Variable => "VAR",
            Self::Table => "TBL",
            Self::View => "VW",
            Self::Cte => "CTE",
            Self::Schema => "DB",
            Self::Procedure => "SP",
            Self::Function => "FN",
            Self::Keyword => "KW",
            Self::BuiltIn => "FX",
            Self::Type => "TYP",
            Self::Snippet => "SNP",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Choice {
    pub label: String,
    pub kind: ChoiceKind,
    pub insert: String,
    pub back: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CompletionOptions {
    pub uppercase_keywords: bool,
    pub quote_identifiers: crate::preferences::IdentifierQuote,
    pub auto_parens: bool,
}

impl Default for CompletionOptions {
    fn default() -> Self {
        Self {
            uppercase_keywords: true,
            quote_identifiers: crate::preferences::IdentifierQuote::Always,
            auto_parens: true,
        }
    }
}

fn needs_backticks(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return true;
    };
    if first.is_ascii_digit() {
        return true;
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
    {
        return true;
    }
    in_words(name, KEYWORDS)
}

fn format_identifier(
    name: &str,
    mode: crate::preferences::IdentifierQuote,
    already_quoted: bool,
) -> String {
    if already_quoted {
        return identifier(name);
    }
    match mode {
        crate::preferences::IdentifierQuote::Always => identifier(name),
        crate::preferences::IdentifierQuote::Needed => {
            if needs_backticks(name) {
                identifier(name)
            } else {
                name.to_owned()
            }
        }
        crate::preferences::IdentifierQuote::Never => name.to_owned(),
    }
}

pub struct Choices<'a> {
    pub context: &'a Context,
    options: CompletionOptions,
    entries: Vec<Choice>,
    counts: std::collections::HashMap<ChoiceKind, usize>,
}
impl<'a> Choices<'a> {
    #[cfg(test)]
    pub fn new(context: &'a Context) -> Self {
        Self::new_with_options(context, CompletionOptions::default())
    }

    pub fn new_with_options(context: &'a Context, options: CompletionOptions) -> Self {
        Self {
            context,
            options,
            entries: Vec::new(),
            counts: Default::default(),
        }
    }

    fn matches(&self, label: &str) -> bool {
        let prefix = &self.context.prefix;
        prefix.is_empty()
            || label.get(..prefix.len()).is_some_and(|s| {
                s.eq_ignore_ascii_case(prefix) || s.to_lowercase() == prefix.to_lowercase()
            })
    }

    pub fn identifier(&mut self, name: &str, kind: ChoiceKind, qualified: Option<&str>) {
        if !self.matches(name) {
            return;
        }
        let count = self.counts.entry(kind).or_default();
        if *count >= 50 && !name.eq_ignore_ascii_case(&self.context.prefix) {
            return;
        }
        *count += 1;
        let quote_mode = self.options.quote_identifiers;
        let mut insert = format_identifier(name, quote_mode, self.context.quoted);
        if let Some(schema) = qualified {
            insert = format!("{}.{insert}", format_identifier(schema, quote_mode, false));
        }
        let label = qualified.map_or_else(|| name.to_owned(), |schema| format!("{schema}.{name}"));
        let mut back = 0;
        if (kind == ChoiceKind::Alias
            || (kind == ChoiceKind::Schema && self.context.position != Position::Schema))
            && !self.context.next_dot
        {
            insert.push('.');
        }
        if self.options.auto_parens
            && matches!(kind, ChoiceKind::Function | ChoiceKind::Procedure)
            && !self.context.next_paren
        {
            insert.push_str("()");
            back = 1;
        }
        self.entries.push(Choice {
            label,
            kind,
            insert,
            back,
        });
    }

    pub fn finish(mut self) -> Vec<Choice> {
        let context = self.context;
        if context.position == Position::Relation && context.qualifier.is_none() {
            for (name, _) in &context.ctes {
                self.identifier(name, ChoiceKind::Cte, None);
            }
        }
        if context.position == Position::Expression {
            for source in &context.sources {
                let alias = source.alias.as_deref().unwrap_or(&source.table);
                if context.qualifier.is_none() && source.alias.is_some() {
                    self.identifier(alias, ChoiceKind::Alias, None);
                }
                if context.owner.is_none()
                    && context
                        .qualifier
                        .as_deref()
                        .is_none_or(|q| alias.eq_ignore_ascii_case(q))
                    && let Some(columns) = context.cte_columns(source)
                {
                    for col in columns {
                        self.identifier(
                            col,
                            ChoiceKind::Column,
                            (context.qualifier.is_none() && context.sources.len() > 1)
                                .then_some(alias),
                        );
                    }
                }
            }
        }
        self.entries.sort_by_key(|item| item.label.to_lowercase());
        if !self.context.quoted && self.context.qualifier.is_none() {
            if self.context.position == Position::Variable {
                for name in &context.variables {
                    if self.matches(name) {
                        self.entries.push(Choice {
                            label: name.clone(),
                            kind: ChoiceKind::Variable,
                            insert: name.clone(),
                            back: 0,
                        });
                    }
                }
                for name in [
                    "@@session.sql_mode",
                    "@@global.sql_mode",
                    "@@version",
                    "@@autocommit",
                    "@@character_set_connection",
                    "@@collation_connection",
                    "@@transaction_isolation",
                ] {
                    if self.matches(name) {
                        self.entries.push(Choice {
                            label: name.into(),
                            kind: ChoiceKind::Variable,
                            insert: name.into(),
                            back: 0,
                        });
                    }
                }
            } else if self.context.position == Position::Expression {
                for (words, kind) in [
                    (KEYWORDS, ChoiceKind::Keyword),
                    (FUNCTIONS, ChoiceKind::BuiltIn),
                    (TYPES, ChoiceKind::Type),
                ] {
                    for name in words.split_ascii_whitespace() {
                        if !self.matches(name) {
                            continue;
                        }
                        let cased = if self.options.uppercase_keywords {
                            name.to_owned()
                        } else {
                            name.to_ascii_lowercase()
                        };
                        let call = self.options.auto_parens
                            && kind == ChoiceKind::BuiltIn
                            && !self.context.next_paren;
                        self.entries.push(Choice {
                            label: cased.clone(),
                            kind,
                            insert: if call { format!("{cased}()") } else { cased },
                            back: usize::from(call),
                        });
                    }
                }
                for (name, before, after) in [
                    ("SELECT … FROM", "SELECT ", "\nFROM "),
                    ("INSERT INTO …", "INSERT INTO ", " ()\nVALUES ();"),
                    ("UPDATE … SET", "UPDATE ", "\nSET \nWHERE "),
                ] {
                    if self.matches(name) {
                        let (label, before, after) = if self.options.uppercase_keywords {
                            (name.to_owned(), before.to_owned(), after.to_owned())
                        } else {
                            (
                                name.to_ascii_lowercase(),
                                before.to_ascii_lowercase(),
                                after.to_ascii_lowercase(),
                            )
                        };
                        self.entries.push(Choice {
                            label,
                            kind: ChoiceKind::Snippet,
                            insert: format!("{before}{after}"),
                            back: after.chars().count(),
                        });
                    }
                }
            }
        }
        let mut seen = std::collections::HashSet::new();
        self.entries.sort_by_key(|entry| {
            let priority = match entry.kind {
                ChoiceKind::Column | ChoiceKind::Alias | ChoiceKind::Variable => 0,
                ChoiceKind::Keyword
                | ChoiceKind::BuiltIn
                | ChoiceKind::Snippet
                | ChoiceKind::Type => 1,
                ChoiceKind::Schema if self.context.position == Position::Relation => 3,
                _ => 2,
            };
            (
                !entry.label.eq_ignore_ascii_case(&self.context.prefix),
                priority,
            )
        });
        self.entries
            .retain(|entry| seen.insert(entry.insert.clone()));
        self.entries.truncate(50);
        self.entries
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cte_columns_and_nested_aliases_follow_the_cursor() {
        let sql = "WITH totals(region, amount) AS (SELECT code, SUM(cost) FROM sales GROUP BY code) SELECT t.am FROM totals t";
        let ctx = Context::at(sql, sql.find("t.am").unwrap() + 4).unwrap();
        assert_eq!(ctx.sources.len(), 1);
        assert!(
            Choices::new(&ctx)
                .finish()
                .iter()
                .any(|item| item.insert == "`amount`")
        );
        let sql = "SELECT (SELECT i.id FROM hidden i), i. FROM visible i";
        let ctx = Context::at(sql, sql.rfind("i.").unwrap() + 2).unwrap();
        assert_eq!(
            ctx.sources
                .iter()
                .map(|s| s.table.as_str())
                .collect::<Vec<_>>(),
            ["visible"]
        );
    }

    #[test]
    fn completing_unfinished_quoted_names_preserves_following_sql() {
        let sql = "SELECT a.`fi FROM t AS a";
        let caret = sql.find("fi").unwrap() + 2;
        let ctx = Context::at(sql, caret).unwrap();
        assert_eq!(&sql[ctx.range.clone()], "`fi");
        assert_eq!(ctx.sources[0].table, "t");
        let mut choices = Choices::new(&ctx);
        choices.identifier("first name", ChoiceKind::Column, None);
        let mut result = sql.to_owned();
        result.replace_range(ctx.range.clone(), &choices.finish()[0].insert);
        assert_eq!(result, "SELECT a.`first name` FROM t AS a");
    }

    #[test]
    fn choice_kind_drives_suffixes_and_priority_independent_of_locale() {
        let ctx = Context::at("SELECT s", 8).unwrap();
        let mut choices = Choices::new(&ctx);
        choices.identifier("sales_db", ChoiceKind::Schema, None);
        choices.identifier("status", ChoiceKind::Column, None);
        choices.identifier("sum_total", ChoiceKind::Function, None);
        let items = choices.finish();
        assert_eq!(items[0].kind, ChoiceKind::Column);
        assert!(items.iter().any(|c| c.insert == "`sales_db`."));
        assert!(
            items
                .iter()
                .any(|c| c.insert == "`sum_total`()" && c.back == 1)
        );
    }

    #[test]
    fn completion_options_control_keyword_case_backticks_and_parens() {
        use crate::preferences::IdentifierQuote;

        let ctx = Context::at("SELECT s", 8).unwrap();
        let opts = CompletionOptions {
            uppercase_keywords: false,
            quote_identifiers: IdentifierQuote::Needed,
            auto_parens: false,
        };
        let mut choices = Choices::new_with_options(&ctx, opts);
        choices.identifier("status", ChoiceKind::Column, None);
        choices.identifier("select", ChoiceKind::Column, None);
        choices.identifier("sales report", ChoiceKind::Table, None);
        choices.identifier("sum_total", ChoiceKind::Function, None);
        let items = choices.finish();

        // Plain identifier stays unquoted under `Needed`, while keyword & space names get backticks.
        assert!(items.iter().any(|c| c.insert == "status"));
        assert!(items.iter().any(|c| c.insert == "`select`"));
        assert!(items.iter().any(|c| c.insert == "`sales report`"));
        // Routine omits `()` when `auto_parens` is false.
        assert!(items.iter().any(|c| c.insert == "sum_total" && c.back == 0));
        // Keywords and built-ins are lowercase when `uppercase_keywords` is false.
        assert!(
            items
                .iter()
                .any(|c| c.kind == ChoiceKind::Keyword && c.insert == "select")
        );
        assert!(
            items
                .iter()
                .any(|c| c.kind == ChoiceKind::BuiltIn && c.insert == "sum" && c.back == 0)
        );

        // `Never` omits backticks even for keyword names.
        let mut never = Choices::new_with_options(
            &ctx,
            CompletionOptions {
                uppercase_keywords: true,
                quote_identifiers: IdentifierQuote::Never,
                auto_parens: true,
            },
        );
        never.identifier("status", ChoiceKind::Column, None);
        never.identifier("select", ChoiceKind::Column, None);
        let never_items = never.finish();
        assert!(never_items.iter().any(|c| c.insert == "status"));
        assert!(never_items.iter().any(|c| c.insert == "select"));
    }

    #[test]
    fn prepending_schema_or_alias_preserves_following_identifier() {
        use crate::preferences::IdentifierQuote;

        let opts = CompletionOptions {
            uppercase_keywords: true,
            quote_identifiers: IdentifierQuote::Needed,
            auto_parens: true,
        };

        // Prepending schema prefix directly before an existing table name.
        let sql = "SELECT menu_id FROM erowscr_menu WHERE delete_flag = 0";
        let caret = sql.find("scr_menu").unwrap();
        let ctx = Context::at(sql, caret).unwrap();
        assert_eq!(&sql[ctx.range.clone()], "erow");
        assert!(!ctx.next_dot);
        let mut choices = Choices::new_with_options(&ctx, opts);
        choices.identifier("erow_biz", ChoiceKind::Schema, None);
        let items = choices.finish();
        let schema = items
            .iter()
            .find(|c| c.kind == ChoiceKind::Schema && c.label == "erow_biz")
            .expect("schema suggestion should match typed prefix");
        assert_eq!(schema.insert, "erow_biz.");
        let mut applied = sql.to_owned();
        applied.replace_range(ctx.range.clone(), &schema.insert);
        assert_eq!(
            applied,
            "SELECT menu_id FROM erow_biz.scr_menu WHERE delete_flag = 0"
        );

        // Prepending a table alias before an existing column name.
        let alias_sql = "SELECT usrname FROM users usr";
        let alias_caret = alias_sql.find("name").unwrap();
        let alias_ctx = Context::at(alias_sql, alias_caret).unwrap();
        assert_eq!(&alias_sql[alias_ctx.range.clone()], "usr");
        let alias_items = Choices::new_with_options(&alias_ctx, opts).finish();
        let alias = alias_items
            .iter()
            .find(|c| c.kind == ChoiceKind::Alias && c.label == "usr")
            .expect("alias suggestion should match typed prefix");
        let mut alias_applied = alias_sql.to_owned();
        alias_applied.replace_range(alias_ctx.range.clone(), &alias.insert);
        assert_eq!(alias_applied, "SELECT usr.name FROM users usr");

        // Existing dot after prefix does not get duplicated.
        let dotted_sql = "SELECT menu_id FROM erow.scr_menu";
        let dotted_caret = dotted_sql.find(".scr_menu").unwrap();
        let dotted_ctx = Context::at(dotted_sql, dotted_caret).unwrap();
        assert!(dotted_ctx.next_dot);
        let mut dotted_choices = Choices::new_with_options(&dotted_ctx, opts);
        dotted_choices.identifier("erow_biz", ChoiceKind::Schema, None);
        let dotted_item = dotted_choices
            .finish()
            .into_iter()
            .find(|c| c.kind == ChoiceKind::Schema)
            .unwrap();
        let mut dotted_applied = dotted_sql.to_owned();
        dotted_applied.replace_range(dotted_ctx.range.clone(), &dotted_item.insert);
        assert_eq!(dotted_applied, "SELECT menu_id FROM erow_biz.scr_menu");

        // Closed backtick-quoted identifier still replaces the full quoted token to stay balanced.
        let quoted_sql = "SELECT `menuold` FROM scr_menu";
        let quoted_caret = quoted_sql.find("old`").unwrap();
        let quoted_ctx = Context::at(quoted_sql, quoted_caret).unwrap();
        assert_eq!(&quoted_sql[quoted_ctx.range.clone()], "`menuold`");
        let mut quoted_choices = Choices::new_with_options(&quoted_ctx, opts);
        quoted_choices.identifier("menu_id", ChoiceKind::Column, None);
        let quoted_item = quoted_choices
            .finish()
            .into_iter()
            .find(|c| c.kind == ChoiceKind::Column)
            .unwrap();
        let mut quoted_applied = quoted_sql.to_owned();
        quoted_applied.replace_range(quoted_ctx.range.clone(), &quoted_item.insert);
        assert_eq!(quoted_applied, "SELECT `menu_id` FROM scr_menu");
    }
}
