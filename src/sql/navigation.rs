use super::{FUNCTIONS, KEYWORDS, Kind, TYPES, Token, completion::Context, in_words, lex};
use crate::db::{LookupKind, ObjectKind, ObjectLookup};
use std::ops::Range;

fn identifier(token: Token<'_>) -> bool {
    token.closed && matches!(token.kind, Kind::Word | Kind::Identifier)
}

fn enclosing_create_schema(tokens: &[Token<'_>], limit: usize) -> Option<String> {
    let mut i = limit.min(tokens.len());
    while i > 0 {
        i -= 1;
        if !tokens[i].is("CREATE") {
            continue;
        }
        let mut j = i + 1;
        let stop = limit.min(tokens.len()).min(i + 24);
        while j < stop {
            if in_words(tokens[j].text, "PROCEDURE FUNCTION TRIGGER EVENT VIEW") {
                if j + 3 < tokens.len()
                    && identifier(tokens[j + 1])
                    && tokens[j + 2].text == "."
                    && identifier(tokens[j + 3])
                {
                    return tokens[j + 1].name();
                }
                break;
            }
            if tokens[j].text == ";" {
                break;
            }
            j += 1;
        }
    }
    None
}

fn leading_kind(before: &[Token<'_>]) -> LookupKind {
    let Some(word) = before
        .iter()
        .rev()
        .copied()
        .find(|t| !in_words(t.text, "IF NOT EXISTS"))
    else {
        return LookupKind::Any;
    };
    for (keyword, kind) in [
        ("PROCEDURE", ObjectKind::Procedure),
        ("CALL", ObjectKind::Procedure),
        ("FUNCTION", ObjectKind::Function),
        ("TRIGGER", ObjectKind::Trigger),
        ("EVENT", ObjectKind::Event),
        ("VIEW", ObjectKind::View),
    ] {
        if word.is(keyword) {
            return LookupKind::Exact(kind);
        }
    }
    if in_words(
        word.text,
        "FROM JOIN STRAIGHT_JOIN UPDATE INTO TABLE REFERENCES DESCRIBE DESC",
    ) {
        LookupKind::Relation
    } else {
        LookupKind::Any
    }
}

#[cfg(test)]
pub fn object_at(sql: &str, byte: usize) -> Option<ObjectLookup> {
    object_span_at(sql, byte).map(|(lookup, _)| lookup)
}

pub fn object_span_at(sql: &str, byte: usize) -> Option<(ObjectLookup, Range<usize>)> {
    let tokens: Vec<_> = lex(sql)
        .into_iter()
        .filter(|t| t.kind != Kind::Comment)
        .collect();
    let hit = tokens.partition_point(|t| t.end() <= byte);
    let token = *tokens.get(hit)?;
    if byte < token.start || !identifier(token) {
        return None;
    }
    let mut first = hit;
    while first >= 2 && tokens[first - 1].text == "." && identifier(tokens[first - 2]) {
        first -= 2;
    }
    let mut last = hit;
    while last + 2 < tokens.len() && tokens[last + 1].text == "." && identifier(tokens[last + 2]) {
        last += 2;
    }
    let span = tokens[first].start..tokens[last].end();
    let names: Vec<_> = tokens[first..=last]
        .iter()
        .step_by(2)
        .map(|t| t.name().unwrap())
        .collect();
    let mut kind = leading_kind(&tokens[..first]);
    let is_call = tokens.get(last + 1).is_some_and(|t| t.text == "(");
    if kind == LookupKind::Any && is_call {
        kind = LookupKind::Exact(ObjectKind::Function);
    }
    if names.len() == 1
        && tokens[first].kind == Kind::Word
        && (in_words(&names[0], KEYWORDS)
            || (is_call && (in_words(&names[0], FUNCTIONS) || in_words(&names[0], TYPES))))
    {
        return None;
    }
    let context = Context::at(sql, token.end())?;
    let default = context
        .schema
        .clone()
        .or_else(|| enclosing_create_schema(&tokens, first));
    let head = &names[0];
    if kind == LookupKind::Any
        && names.len() <= 2
        && let Some(source) = context.sources.iter().find(|source| {
            source
                .alias
                .as_deref()
                .unwrap_or(&source.table)
                .eq_ignore_ascii_case(head)
        })
    {
        if context.cte_columns(source).is_some() {
            return None;
        }
        let explicit = source.schema.is_some();
        return Some((
            ObjectLookup {
                schema: source.schema.clone().or(default),
                name: source.table.clone(),
                kind: LookupKind::Relation,
                fallback_all_schemas: !explicit,
            },
            span,
        ));
    }
    if names.len() == 1
        && matches!(kind, LookupKind::Any | LookupKind::Relation)
        && context.cte(head).is_some()
    {
        return None;
    }

    let lookup = match names.as_slice() {
        [name] => ObjectLookup {
            schema: default,
            name: name.clone(),
            kind,
            fallback_all_schemas: true,
        },
        [schema, name] => ObjectLookup {
            schema: Some(schema.clone()),
            name: name.clone(),
            kind,
            fallback_all_schemas: false,
        },
        [schema, name, _] => ObjectLookup {
            schema: Some(schema.clone()),
            name: name.clone(),
            kind: LookupKind::Relation,
            fallback_all_schemas: false,
        },
        _ => return None,
    };
    Some((lookup, span))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(sql: &str, target: &str) -> Option<ObjectLookup> {
        object_at(sql, sql.find(target).unwrap())
    }

    #[test]
    fn resolves_catalog_references_without_treating_comments_or_ctes_as_objects() {
        let sql = "USE `应用`; SELECT a.id FROM `库`.`a.b` a WHERE a.id > 1";
        let object = find(sql, "a.id").unwrap();
        assert_eq!(
            (object.schema.as_deref(), object.name.as_str(), object.kind),
            (Some("库"), "a.b", LookupKind::Relation)
        );
        assert_eq!(find(sql, "`库`").unwrap(), object);
        assert_eq!(
            find("CALL sales.refresh_stock()", "refresh_stock")
                .unwrap()
                .kind,
            LookupKind::Exact(ObjectKind::Procedure)
        );
        assert_eq!(
            find("SELECT sales.total()", "total").unwrap().kind,
            LookupKind::Exact(ObjectKind::Function)
        );
        assert_eq!(
            find("SHOW CREATE TRIGGER sales.audit", "audit")
                .unwrap()
                .kind,
            LookupKind::Exact(ObjectKind::Trigger)
        );
        assert_eq!(
            find("USE sales; SELECT * FROM products", "products")
                .unwrap()
                .schema
                .as_deref(),
            Some("sales")
        );
        assert!(find("SELECT COUNT(*)", "COUNT").is_none());
        assert!(find("SELECT 'app.products'; -- app.orders", "app.products").is_none());
        assert!(find("SELECT 'app.products'; -- app.orders", "app.orders").is_none());
        assert!(
            find(
                "WITH products AS (SELECT 1 AS id) SELECT * FROM products p",
                "products p"
            )
            .is_none()
        );

        // Nested procedure and function calls inside a routine body inherit the routine schema.
        let routine = "\
CREATE DEFINER=`root`@`%` PROCEDURE `erow_biz`.`sp_main`()
BEGIN
    DECLARE v_name VARCHAR(64);
    SET v_name = fn_format_code(1);
    CALL sp_sync_child(v_name);
    CALL other_db.sp_remote;
    SELECT other_db.fn_tax(100);
END";
        assert!(find(routine, "VARCHAR").is_none());
        let fn_call = find(routine, "fn_format_code").unwrap();
        assert_eq!(fn_call.schema.as_deref(), Some("erow_biz"));
        assert_eq!(fn_call.name, "fn_format_code");
        assert_eq!(fn_call.kind, LookupKind::Exact(ObjectKind::Function));
        assert!(fn_call.fallback_all_schemas);

        let sp_call = find(routine, "sp_sync_child").unwrap();
        assert_eq!(sp_call.schema.as_deref(), Some("erow_biz"));
        assert_eq!(sp_call.name, "sp_sync_child");
        assert_eq!(sp_call.kind, LookupKind::Exact(ObjectKind::Procedure));

        let remote_sp = find(routine, "sp_remote").unwrap();
        assert_eq!(remote_sp.schema.as_deref(), Some("other_db"));
        assert_eq!(remote_sp.name, "sp_remote");
        assert_eq!(remote_sp.kind, LookupKind::Exact(ObjectKind::Procedure));
        assert!(!remote_sp.fallback_all_schemas);

        let remote_fn = find(routine, "fn_tax").unwrap();
        assert_eq!(remote_fn.schema.as_deref(), Some("other_db"));
        assert_eq!(remote_fn.name, "fn_tax");
        assert_eq!(remote_fn.kind, LookupKind::Exact(ObjectKind::Function));
    }
}
