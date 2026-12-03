use super::locale::tr;
use super::{Load, Session, request_objects};
use crate::{
    db::{Browse, ObjectKind},
    sql::completion::{Choice, ChoiceKind, Choices, CompletionOptions, Context, Position},
};

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Need {
    Objects(String, ObjectKind),
    Columns(String, String),
}

pub(super) fn load(session: &mut Session, need: Need) {
    match need {
        Need::Objects(schema, kind) => {
            let group = session
                .groups
                .entry(schema.clone())
                .or_default()
                .entry(kind)
                .or_default();
            if group.objects.is_none() {
                request_objects(&session.workers, &schema, kind, group);
            }
        }
        Need::Columns(schema, table) => {
            session
                .columns
                .entry((schema.clone(), table.clone()))
                .or_insert_with(|| {
                    if session
                        .workers
                        .browse
                        .send(Browse::ColumnNames { schema, table })
                        .is_ok()
                    {
                        Load::Loading
                    } else {
                        Load::Error(tr("Catalog connection ended").into())
                    }
                });
        }
    }
}

#[derive(Default)]
pub(super) struct Matches {
    pub items: Vec<Choice>,
    pub requests: Vec<Need>,
    pub status: Option<String>,
}

struct Catalog<'a> {
    session: &'a Session,
    choices: Choices<'a>,
    matches: Matches,
}
impl Catalog<'_> {
    fn columns(&mut self, schema: &str, table: &str, qualify: Option<&str>) {
        match self.session.columns.get(&(schema.into(), table.into())) {
            Some(Load::Ready(columns)) => {
                for col in columns {
                    self.choices
                        .identifier(&col.name, ChoiceKind::Column, qualify);
                }
            }
            Some(Load::Error(error)) => self.matches.status = Some(error.clone()),
            Some(Load::Loading) => self.matches.status = Some(tr("Loading columns…").into()),
            None => {
                self.matches
                    .requests
                    .push(Need::Columns(schema.into(), table.into()));
                self.matches.status = Some(tr("Loading columns…").into());
            }
        }
    }

    fn objects(&mut self, schema: &str, kind: ObjectKind, qualify: bool, fetch: bool) {
        let data = self
            .session
            .groups
            .get(schema)
            .and_then(|g| g.get(&kind))
            .and_then(|g| g.objects.as_ref());
        match data {
            Some(Load::Ready(objects)) => {
                let kind = match kind {
                    ObjectKind::Function => ChoiceKind::Function,
                    ObjectKind::Procedure => ChoiceKind::Procedure,
                    ObjectKind::View => ChoiceKind::View,
                    _ => ChoiceKind::Table,
                };
                for object in objects {
                    self.choices
                        .identifier(&object.name, kind, qualify.then_some(schema));
                }
            }
            Some(Load::Loading) => self.matches.status = Some(tr("Loading names…").into()),
            Some(Load::Error(error)) => self.matches.status = Some(error.clone()),
            None if fetch => {
                self.matches
                    .requests
                    .push(Need::Objects(schema.into(), kind));
                self.matches.status = Some(tr("Loading names…").into());
            }
            None => {}
        }
    }
}

pub(super) fn complete(
    context: &Context,
    session: Option<&Session>,
    tab_schema: Option<&str>,
    options: CompletionOptions,
) -> Matches {
    let choices = Choices::new_with_options(context, options);
    let Some(session) = session.filter(|s| s.info.is_some()) else {
        return Matches {
            items: choices.finish(),
            ..Default::default()
        };
    };
    let mut catalog = Catalog {
        session,
        choices,
        matches: Matches::default(),
    };
    let default = context
        .schema
        .as_deref()
        .or(tab_schema)
        .or(session.default_schema.as_deref());
    let schemas = match &session.schemas {
        Load::Ready(names) => names.as_slice(),
        _ => &[],
    };
    let kinds: &[ObjectKind] = match context.position {
        Position::Procedure => &[ObjectKind::Procedure],
        Position::Relation => &[ObjectKind::Table, ObjectKind::View],
        _ => &[ObjectKind::Table, ObjectKind::View, ObjectKind::Function],
    };
    if let Some(q) = &context.qualifier {
        let source = context
            .sources
            .iter()
            .find(|s| s.alias.as_ref().unwrap_or(&s.table).eq_ignore_ascii_case(q));
        if let Some(db) = &context.owner {
            catalog.columns(db, q, None);
        } else if context.position == Position::Expression
            && let Some(source) = source
        {
            if context.cte_columns(source).is_none()
                && let Some(schema) = source.schema.as_deref().or(default)
            {
                catalog.columns(schema, &source.table, None);
            }
        } else if let Some(schema) = schemas
            .iter()
            .find(|name| name.as_str() == q)
            .or_else(|| schemas.iter().find(|name| name.eq_ignore_ascii_case(q)))
        {
            for kind in kinds {
                catalog.objects(schema, *kind, false, true);
            }
        } else if context.position == Position::Expression
            && let Some(schema) = default
        {
            catalog.columns(schema, q, None);
        }
    } else if context.position != Position::Variable {
        for schema in schemas {
            catalog.choices.identifier(schema, ChoiceKind::Schema, None);
        }
        if context.position == Position::Schema {
            catalog.matches.items = catalog.choices.finish();
            return catalog.matches;
        }
        if context.position == Position::Expression {
            for source in &context.sources {
                if context.cte_columns(source).is_none()
                    && let Some(schema) = source.schema.as_deref().or(default)
                {
                    let qualifier = (context.sources.len() > 1)
                        .then_some(source.alias.as_deref().unwrap_or(&source.table));
                    catalog.columns(schema, &source.table, qualifier);
                }
            }
        }
        if let Some(schema) = default {
            for kind in kinds {
                catalog.objects(schema, *kind, false, true);
            }
        } else {
            for schema in session.groups.keys() {
                for kind in kinds {
                    catalog.objects(schema, *kind, true, false);
                }
            }
        }
    }
    catalog.matches.items = catalog.choices.finish();
    catalog.matches
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        db,
        profiles::Profile,
        ui::{Action, App},
    };
    use std::time::{Duration, Instant};

    #[test]
    #[ignore = "requires the isolated local MySQL fixture from README"]
    fn mysql_completes_metadata_without_expanding_the_tree() {
        let ctx = eframe::egui::Context::default();
        let p = Profile {
            id: "fixture".into(),
            database: "dockline_lab".into(),
            tls: false,
            port: std::env::var("DOCKLINE_TEST_PORT")
                .unwrap()
                .parse()
                .unwrap(),
            ..Default::default()
        };
        let mut app = App::new(&ctx);
        app.connect(&ctx, p, String::new());
        for (sql, marker, expected) in [
            ("SELECT * FROM dockline_lab.in", "lab.in", "`inventory`"),
            (
                "SELECT i.qu FROM dockline_lab.inventory AS i",
                "i.qu",
                "`quantity`",
            ),
            (
                "SELECT * FROM available_i",
                "available_i",
                "`available_inventory`",
            ),
            ("CALL inventory_s", "inventory_s", "`inventory_summary`()"),
        ] {
            let end = sql.find(marker).unwrap() + marker.len();
            let cursor = Context::at(sql, end).unwrap();
            let deadline = Instant::now() + Duration::from_secs(8);
            loop {
                app.process_events();
                let session = app.sessions.get("fixture").expect("connection failed");
                let result = complete(&cursor, Some(session), None, CompletionOptions::default());
                if result.items.iter().any(|item| item.insert == expected) {
                    break;
                }
                for request in result.requests {
                    app.action(&ctx, Action::Metadata("fixture".into(), request));
                }
                assert!(Instant::now() < deadline, "missing {expected} for {sql}");
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        let s = &app.sessions["fixture"];
        assert!(!s.groups["dockline_lab"][&db::ObjectKind::Table].expanded);
        assert!(s.expanded.is_empty());
    }
}
