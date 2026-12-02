use crate::profiles::{Profile, TlsMode};
use mysql::{Conn, LocalInfileHandler, Opts, OptsBuilder, SslOpts, Value, prelude::Queryable};
use std::{
    fmt::Write as _,
    io,
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};

pub const ROW_LIMIT: usize = 2_000;
pub const PREVIEW_LIMIT: usize = 200;
const SET_LIMIT: usize = 32;
const CELL_LIMIT: usize = 64 * 1024;
const RESULT_BUDGET: usize = 16 * 1024 * 1024;
const SESSION_ATTRIBUTE: &str = "dockline_query_session";

#[derive(Debug)]
pub struct Failure {
    pub message: String,
    pub disconnected: bool,
}

impl From<mysql::Error> for Failure {
    fn from(error: mysql::Error) -> Self {
        let detail = error.to_string();
        let cert_error = detail.contains("invalid peer certificate");
        let message = if cert_error && detail.contains("UnknownIssuer") {
            format!(
                "The server certificate authority is untrusted. Add the server's CA certificate. {detail}"
            )
        } else if cert_error && detail.contains("certificate not valid for name") {
            format!(
                "The server certificate does not match the connection host. Use a host listed on the certificate or select TLS · Verify CA. {detail}"
            )
        } else {
            detail
        };
        Self {
            disconnected: error.is_connectivity_error(),
            message,
        }
    }
}

#[derive(Clone, Debug)]
pub struct SessionInfo {
    pub version: String,
    pub id: u32,
    cancel_token: Option<String>,
}

impl SessionInfo {
    pub fn can_cancel(&self) -> bool {
        self.cancel_token.is_some()
    }
}

#[derive(Debug)]
pub enum Cell {
    Null,
    Text(String),
    Truncated(String),
}

impl Cell {
    pub fn text(&self) -> &str {
        match self {
            Cell::Null => "NULL",
            Cell::Text(text) | Cell::Truncated(text) => text,
        }
    }

    fn bytes(&self) -> usize {
        size_of::<Self>() + self.text().len()
    }
}

#[derive(Debug)]
pub struct Grid {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Cell>>,
    pub total_rows: usize,
    pub truncated_cells: bool,
}

#[derive(Debug)]
pub enum Output {
    Grid(Grid),
    Status {
        affected: u64,
        warnings: u16,
        insert_id: Option<u64>,
        info: String,
    },
}

#[derive(Debug)]
pub struct RunReport {
    pub outputs: Vec<Output>,
    pub failure: Option<Failure>,
    pub elapsed: Duration,
    pub omitted_sets: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ObjectKind {
    Table,
    View,
    Procedure,
    Function,
    Trigger,
    Event,
}

impl ObjectKind {
    pub const ALL: [Self; 6] = [
        Self::Table,
        Self::View,
        Self::Procedure,
        Self::Function,
        Self::Trigger,
        Self::Event,
    ];

    pub fn category(self) -> &'static str {
        match self {
            Self::Table => "Tables",
            Self::View => "Views",
            Self::Procedure => "Stored Procedures",
            Self::Function => "Functions",
            Self::Trigger => "Triggers",
            Self::Event => "Events",
        }
    }

    pub fn keyword(self) -> &'static str {
        match self {
            Self::Table => "TABLE",
            Self::View => "VIEW",
            Self::Procedure => "PROCEDURE",
            Self::Function => "FUNCTION",
            Self::Trigger => "TRIGGER",
            Self::Event => "EVENT",
        }
    }

    pub fn has_rows(self) -> bool {
        matches!(self, Self::Table | Self::View)
    }

    pub fn definition(self, grid: &Grid) -> Option<&Cell> {
        let column = match self {
            Self::Table => "Create Table",
            Self::View => "Create View",
            Self::Procedure => "Create Procedure",
            Self::Function => "Create Function",
            Self::Trigger => "SQL Original Statement",
            Self::Event => "Create Event",
        };
        let index = grid
            .columns
            .iter()
            .position(|name| name.eq_ignore_ascii_case(column))?;
        grid.rows
            .first()?
            .get(index)
            .filter(|value| !matches!(value, Cell::Null))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SchemaObject {
    pub schema: String,
    pub name: String,
    pub kind: ObjectKind,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LookupKind {
    Any,
    Relation,
    Exact(ObjectKind),
}

#[derive(Debug, Eq, PartialEq)]
pub struct ObjectLookup {
    pub schema: Option<String>,
    pub name: String,
    pub kind: LookupKind,
}

impl SchemaObject {
    pub fn qualified(&self) -> String {
        format!("{}.{}", identifier(&self.schema), identifier(&self.name))
    }
}

pub fn identifier(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Inspection {
    Columns,
    Data,
    Definition,
}

impl Inspection {
    pub fn supported_by(self, kind: ObjectKind) -> bool {
        self == Self::Definition || kind.has_rows()
    }
}

pub struct Run {
    pub tab: u64,
    pub sql: String,
    pub row_limit: usize,
}

pub enum Browse {
    Lookup {
        request: u64,
        object: ObjectLookup,
    },
    Schemas,
    ColumnNames {
        schema: String,
        table: String,
    },
    Objects {
        schema: String,
        kind: ObjectKind,
    },
    Inspect {
        tab: u64,
        object: SchemaObject,
        kind: Inspection,
        preview_limit: usize,
    },
}

pub enum Event {
    Lookup {
        request: u64,
        result: Result<Vec<SchemaObject>, Failure>,
    },
    ColumnNames {
        schema: String,
        table: String,
        result: Result<Vec<String>, Failure>,
    },
    Connected(Result<SessionInfo, Failure>),
    Executed {
        tab: u64,
        report: RunReport,
    },
    Schemas(Result<Vec<String>, Failure>),
    Objects {
        schema: String,
        kind: ObjectKind,
        result: Result<Vec<SchemaObject>, Failure>,
    },
    Inspected {
        tab: u64,
        kind: Inspection,
        result: Result<Grid, Failure>,
    },
    Cancelled(Result<(), String>),
}

#[derive(Clone)]
struct Events {
    sender: Sender<Event>,
    wake: eframe::egui::Context,
}

impl Events {
    fn send(&self, event: Event) {
        if self.sender.send(event).is_ok() {
            self.wake.request_repaint();
        }
    }
}

pub struct Workers {
    pub query: Sender<Run>,
    pub browse: Sender<Browse>,
    pub events: Receiver<Event>,
    cancel_opts: Opts,
    cancel_events: Events,
}

impl Workers {
    pub fn new(profile: &Profile, password: String, wake: eframe::egui::Context) -> Self {
        let query_opts = options(profile, password.clone(), true, Duration::from_secs(300));
        let browse_opts = options(profile, password, false, Duration::from_secs(25));
        let (sender, events) = mpsc::channel();
        let (query, jobs) = mpsc::channel::<Run>();
        let (browse, browsing) = mpsc::channel::<Browse>();
        let event_sink = Events { sender, wake };
        let sink = event_sink.clone();
        thread::spawn(move || match connect(query_opts) {
            Ok((mut conn, info)) => {
                sink.send(Event::Connected(Ok(info)));
                for job in jobs {
                    let report = execute(&mut conn, &job.sql, job.row_limit);
                    let disconnected = report.failure.as_ref().is_some_and(|e| e.disconnected);
                    sink.send(Event::Executed {
                        tab: job.tab,
                        report,
                    });
                    if disconnected {
                        break;
                    }
                }
            }
            Err(error) => sink.send(Event::Connected(Err(error))),
        });
        let sink = event_sink.clone();
        let opts = browse_opts.clone();
        thread::spawn(move || {
            let mut catalog = None;
            for job in browsing {
                let event = match job {
                    Browse::Lookup { request, object } => Event::Lookup {
                        request,
                        result: with_catalog(&mut catalog, &opts, |conn| {
                            lookup_objects(conn, &object)
                        }),
                    },
                    Browse::ColumnNames { schema, table } => {
                        let result = with_catalog(&mut catalog, &opts, |conn| {
                            Ok(conn.exec(
                            "SELECT COLUMN_NAME FROM INFORMATION_SCHEMA.COLUMNS WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? ORDER BY ORDINAL_POSITION",
                            (&schema, &table),
                        )?)
                        });
                        Event::ColumnNames {
                            schema,
                            table,
                            result,
                        }
                    }
                    Browse::Schemas => Event::Schemas(with_catalog(&mut catalog, &opts, schemas)),
                    Browse::Objects { schema, kind } => {
                        let result =
                            with_catalog(&mut catalog, &opts, |conn| objects(conn, &schema, kind));
                        Event::Objects {
                            schema,
                            kind,
                            result,
                        }
                    }
                    Browse::Inspect {
                        tab,
                        object,
                        kind,
                        preview_limit,
                    } => {
                        let result = with_catalog(&mut catalog, &opts, |conn| {
                            inspect(conn, &object, kind, preview_limit)
                        });
                        Event::Inspected { tab, kind, result }
                    }
                };
                sink.send(event);
            }
        });
        Self {
            query,
            browse,
            events,
            cancel_opts: browse_opts,
            cancel_events: event_sink,
        }
    }

    pub fn cancel(&self, info: SessionInfo) {
        let opts = self.cancel_opts.clone();
        let sink = self.cancel_events.clone();
        thread::spawn(move || sink.send(Event::Cancelled(cancel(opts, &info))));
    }
}

pub fn test_connection(profile: &Profile, password: String) -> Result<SessionInfo, Failure> {
    connect(options(profile, password, true, Duration::from_secs(10))).map(|(_, info)| info)
}

fn options(profile: &Profile, password: String, default_db: bool, timeout: Duration) -> Opts {
    let database = (default_db && !profile.database.is_empty()).then(|| profile.database.clone());
    let tls = match profile.tls_mode() {
        TlsMode::VerifyIdentity => {
            Some(SslOpts::default().with_root_cert_path(profile.ca_file.clone()))
        }
        TlsMode::VerifyCa => Some(
            SslOpts::default()
                .with_root_cert_path(profile.ca_file.clone())
                .with_danger_skip_domain_validation(true),
        ),
        TlsMode::Required => Some(SslOpts::default().with_danger_accept_invalid_certs(true)),
        TlsMode::Disabled => None,
    };
    let mut attrs = std::collections::HashMap::from([("program_name", "Dockline SQL".to_owned())]);
    if default_db {
        attrs.insert(
            SESSION_ATTRIBUTE,
            format!("{}-{}", std::process::id(), crate::profiles::new_id()),
        );
    }
    OptsBuilder::default()
        .ip_or_hostname(Some(profile.host.clone()))
        .tcp_port(profile.port)
        .user(Some(profile.user.clone()))
        .pass(Some(password))
        .db_name(database)
        .ssl_opts(tls)
        .prefer_socket(false)
        .tcp_connect_timeout(Some(Duration::from_secs(6)))
        .read_timeout(Some(timeout))
        .write_timeout(Some(Duration::from_secs(15)))
        .connect_attrs(Some(attrs))
        .local_infile_handler(Some(LocalInfileHandler::new(|_, _| {
            Err(io::Error::other("LOAD DATA LOCAL INFILE is disabled"))
        })))
        .into()
}

fn connect(opts: Opts) -> Result<(Conn, SessionInfo), Failure> {
    let token = opts
        .get_connect_attrs()
        .and_then(|attrs| attrs.get(SESSION_ATTRIBUTE))
        .cloned();
    let mut conn = Conn::new(opts)?;
    let (major, minor, patch) = conn.server_version();
    let id = conn.connection_id();
    let cancel_token = match token {
        Some(token) => match verify_session(&mut conn, id, &token) {
            Ok(true) => Some(token),
            Ok(false) | Err(mysql::Error::MySqlError(_)) => None,
            Err(error) => return Err(error.into()),
        },
        None => None,
    };
    let info = SessionInfo {
        version: format!("{major}.{minor}.{patch}"),
        id,
        cancel_token,
    };
    Ok((conn, info))
}

fn verify_session(conn: &mut Conn, id: u32, token: &str) -> Result<bool, mysql::Error> {
    // An upstream proxy or server restart can send the control connection to a different session ID space.
    let matched: Option<u8> = conn.exec_first(
        "SELECT 1 FROM performance_schema.session_account_connect_attrs \
         WHERE PROCESSLIST_ID = ? AND ATTR_NAME = ? AND ATTR_VALUE = ? LIMIT 1",
        (id, SESSION_ATTRIBUTE, token),
    )?;
    Ok(matched.is_some())
}

fn cancel(opts: Opts, info: &SessionInfo) -> Result<(), String> {
    let Some(token) = &info.cancel_token else {
        return Err("Session verification is unavailable on this server.".into());
    };
    let mut conn = Conn::new(opts).map_err(|error| error.to_string())?;
    if !verify_session(&mut conn, info.id, token).map_err(|error| error.to_string())? {
        return Err("Could not verify the target MySQL session.".into());
    }
    conn.query_drop(format!("KILL QUERY {}", info.id))
        .map_err(|error| error.to_string())
}

fn with_catalog<T>(
    catalog: &mut Option<Conn>,
    opts: &Opts,
    job: impl Fn(&mut Conn) -> Result<T, Failure>,
) -> Result<T, Failure> {
    if let Some(conn) = catalog {
        let result = job(conn);
        if !result.as_ref().is_err_and(|error| error.disconnected) {
            return result;
        }
        *catalog = None;
    }
    let mut conn = Conn::new(opts.clone())?;
    let result = job(&mut conn);
    if !result.as_ref().is_err_and(|error| error.disconnected) {
        *catalog = Some(conn);
    }
    result
}

fn schemas(conn: &mut Conn) -> Result<Vec<String>, Failure> {
    Ok(conn.query("SHOW DATABASES")?)
}

fn objects(conn: &mut Conn, schema: &str, kind: ObjectKind) -> Result<Vec<SchemaObject>, Failure> {
    catalog_objects(conn, Some(schema), None, kind)
}

fn lookup_objects(conn: &mut Conn, lookup: &ObjectLookup) -> Result<Vec<SchemaObject>, Failure> {
    let kinds: &[ObjectKind] = match &lookup.kind {
        LookupKind::Any => &ObjectKind::ALL,
        LookupKind::Relation => &[ObjectKind::Table, ObjectKind::View],
        LookupKind::Exact(kind) => std::slice::from_ref(kind),
    };
    let mut result = Vec::new();
    for &kind in kinds {
        result.extend(catalog_objects(
            conn,
            lookup.schema.as_deref(),
            Some(&lookup.name),
            kind,
        )?);
    }
    Ok(result)
}

fn catalog_objects(
    conn: &mut Conn,
    schema: Option<&str>,
    name: Option<&str>,
    kind: ObjectKind,
) -> Result<Vec<SchemaObject>, Failure> {
    let (catalog, schema_column, name_column, kind_filter) = match kind {
        ObjectKind::Table => (
            "TABLES",
            "TABLE_SCHEMA",
            "TABLE_NAME",
            "TABLE_TYPE NOT IN ('VIEW', 'SYSTEM VIEW')",
        ),
        ObjectKind::View => (
            "TABLES",
            "TABLE_SCHEMA",
            "TABLE_NAME",
            "TABLE_TYPE IN ('VIEW', 'SYSTEM VIEW')",
        ),
        ObjectKind::Procedure => (
            "ROUTINES",
            "ROUTINE_SCHEMA",
            "ROUTINE_NAME",
            "ROUTINE_TYPE = 'PROCEDURE'",
        ),
        ObjectKind::Function => (
            "ROUTINES",
            "ROUTINE_SCHEMA",
            "ROUTINE_NAME",
            "ROUTINE_TYPE = 'FUNCTION'",
        ),
        ObjectKind::Trigger => ("TRIGGERS", "TRIGGER_SCHEMA", "TRIGGER_NAME", "1=1"),
        ObjectKind::Event => ("EVENTS", "EVENT_SCHEMA", "EVENT_NAME", "1=1"),
    };
    let mut sql = format!(
        "SELECT {schema_column}, {name_column} FROM INFORMATION_SCHEMA.{catalog} WHERE {kind_filter}"
    );
    let mut params = Vec::new();
    if let Some(schema) = schema {
        sql.push_str(&format!(" AND {schema_column} = ?"));
        params.push(Value::from(schema));
    }
    if let Some(name) = name {
        sql.push_str(&format!(" AND {name_column} = ?"));
        params.push(Value::from(name));
    }
    sql.push_str(&format!(" ORDER BY {schema_column}, {name_column}"));
    Ok(
        conn.exec_map(sql, params, |(schema, name): (String, String)| {
            SchemaObject { schema, name, kind }
        })?,
    )
}

fn inspect(
    conn: &mut Conn,
    object: &SchemaObject,
    kind: Inspection,
    preview_limit: usize,
) -> Result<Grid, Failure> {
    let name = object.qualified();
    let sql = match kind {
        Inspection::Columns => format!("SHOW FULL COLUMNS FROM {name}"),
        Inspection::Data => format!("SELECT * FROM {name} LIMIT {preview_limit}"),
        Inspection::Definition => format!("SHOW CREATE {} {name}", object.kind.keyword()),
    };
    let report = execute(
        conn,
        &sql,
        if kind == Inspection::Data {
            preview_limit
        } else {
            ROW_LIMIT
        },
    );
    if let Some(error) = report.failure {
        return Err(error);
    }
    match report.outputs.into_iter().next() {
        Some(Output::Grid(grid)) => Ok(grid),
        _ => Err(Failure {
            message: "The server returned no object information.".into(),
            disconnected: false,
        }),
    }
}

fn execute(conn: &mut Conn, sql: &str, row_limit: usize) -> RunReport {
    let started = Instant::now();
    let mut report = RunReport {
        outputs: Vec::new(),
        failure: None,
        elapsed: Duration::ZERO,
        omitted_sets: 0,
    };
    match conn.query_iter(sql) {
        Ok(mut results) => collect_results(&mut results, row_limit, &mut report),
        Err(error) => report.failure = Some(error.into()),
    }
    report.elapsed = started.elapsed();
    report
}

fn collect_results(
    results: &mut mysql::QueryResult<'_, '_, '_, mysql::Text>,
    row_limit: usize,
    report: &mut RunReport,
) {
    let mut budget = RESULT_BUDGET;
    while let Some(mut set) = results.iter() {
        let keep = report.outputs.len() < SET_LIMIT;
        let columns = set.columns();
        let columns = columns.as_ref();
        let mut grid = (!columns.is_empty() && keep).then(|| Grid {
            columns: columns
                .iter()
                .map(|column| column.name_str().into_owned())
                .collect(),
            rows: Vec::new(),
            total_rows: 0,
            truncated_cells: false,
        });
        let binary: Vec<_> = columns
            .iter()
            .map(|column| {
                column.character_set() == 63
                    && matches!(
                        column.column_type(),
                        mysql::consts::ColumnType::MYSQL_TYPE_STRING
                            | mysql::consts::ColumnType::MYSQL_TYPE_VAR_STRING
                            | mysql::consts::ColumnType::MYSQL_TYPE_VARCHAR
                            | mysql::consts::ColumnType::MYSQL_TYPE_BLOB
                            | mysql::consts::ColumnType::MYSQL_TYPE_TINY_BLOB
                            | mysql::consts::ColumnType::MYSQL_TYPE_MEDIUM_BLOB
                            | mysql::consts::ColumnType::MYSQL_TYPE_LONG_BLOB
                            | mysql::consts::ColumnType::MYSQL_TYPE_BIT
                            | mysql::consts::ColumnType::MYSQL_TYPE_GEOMETRY
                            | mysql::consts::ColumnType::MYSQL_TYPE_VECTOR
                    )
            })
            .collect();
        let status = grid.is_none().then(|| Output::Status {
            affected: set.affected_rows(),
            warnings: set.warnings(),
            insert_id: set.last_insert_id(),
            info: set.info_str().into_owned(),
        });
        let mut failed = false;
        for row in &mut set {
            match row {
                Ok(row) => {
                    if let Some(grid) = &mut grid {
                        grid.total_rows += 1;
                        if grid.rows.len() >= row_limit || budget == 0 {
                            continue;
                        }
                        let row: Vec<_> = row
                            .unwrap()
                            .into_iter()
                            .zip(&binary)
                            .map(|(value, &binary)| cell(value, binary))
                            .collect();
                        let size =
                            row.iter().map(Cell::bytes).sum::<usize>() + size_of::<Vec<Cell>>();
                        if size <= budget {
                            budget -= size;
                            grid.truncated_cells |=
                                row.iter().any(|cell| matches!(cell, Cell::Truncated(_)));
                            grid.rows.push(row);
                        } else {
                            budget = 0;
                        }
                    }
                }
                Err(error) => {
                    failed = true;
                    if report.failure.is_none() || error.is_connectivity_error() {
                        report.failure = Some(error.into());
                    }
                }
            }
        }
        if let Some(grid) = grid {
            report.outputs.push(Output::Grid(grid));
        } else if !failed {
            if keep {
                report.outputs.extend(status);
            } else {
                report.omitted_sets += 1;
            }
        }
    }
}

fn cell(value: Value, binary: bool) -> Cell {
    match value {
        Value::NULL => Cell::Null,
        Value::Bytes(bytes) if binary => {
            let limit = (CELL_LIMIT - 2) / 2;
            let mut text = String::from("0x");
            text.reserve(2 * bytes.len().min(limit));
            for byte in bytes.iter().take(limit) {
                let _ = write!(text, "{byte:02X}");
            }
            if bytes.len() > limit {
                text.push('…');
                Cell::Truncated(text)
            } else {
                Cell::Text(text)
            }
        }
        Value::Bytes(bytes) => {
            let limit = CELL_LIMIT.min(bytes.len());
            let mut end = limit;
            if limit < bytes.len() {
                while end > limit - 4 && bytes[end] & 0b1100_0000 == 0b1000_0000 {
                    end -= 1;
                }
            }
            let mut text = String::from_utf8_lossy(&bytes[..end]).into_owned();
            if end < bytes.len() {
                text.push('…');
                Cell::Truncated(text)
            } else {
                Cell::Text(text)
            }
        }
        Value::Int(value) => Cell::Text(value.to_string()),
        Value::UInt(value) => Cell::Text(value.to_string()),
        Value::Float(value) => Cell::Text(value.to_string()),
        Value::Double(value) => Cell::Text(value.to_string()),
        value => Cell::Text(value.as_sql(true)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires the automatically generated certificates of a local MySQL fixture; see README"]
    fn mysql_automatic_certificate_modes() {
        let port = std::env::var("DOCKLINE_TEST_PORT")
            .unwrap()
            .parse()
            .unwrap();
        let mut profile = Profile {
            port,
            user: "dockline_tls_fixture".into(),
            ..Profile::default()
        };
        let password = "dockline-local-fixture";
        let error = test_connection(&profile, password.into()).unwrap_err();
        assert!(
            error.message.contains("certificate authority is untrusted"),
            "{error:?}"
        );

        profile.ca_file = Some(std::env::var_os("DOCKLINE_TEST_CA").unwrap().into());
        let error = test_connection(&profile, password.into()).unwrap_err();
        assert!(
            error.message.contains("does not match the connection host"),
            "{error:?}"
        );

        for mode in [TlsMode::VerifyCa, TlsMode::Required] {
            profile.set_tls_mode(mode);
            assert!(test_connection(&profile, password.into()).is_ok());
            let workers = Workers::new(&profile, password.into(), eframe::egui::Context::default());
            let event = || {
                workers
                    .events
                    .recv_timeout(Duration::from_secs(10))
                    .unwrap()
            };
            assert!(matches!(event(), Event::Connected(Ok(_))));
            workers
                .query
                .send(Run {
                    tab: 1,
                    row_limit: ROW_LIMIT,
                    sql:
                        "SHOW SESSION STATUS LIKE 'Ssl_version'; SELECT @@character_set_connection"
                            .into(),
                })
                .unwrap();
            let Event::Executed { report, .. } = event() else {
                panic!("missing query report")
            };
            assert!(report.failure.is_none(), "{report:?}");
            let [Output::Grid(tls), Output::Grid(charset)] = report.outputs.as_slice() else {
                panic!("missing connection status")
            };
            assert!(tls.rows[0][1].text().starts_with("TLSv1."));
            assert_eq!(charset.rows[0][0].text(), "utf8mb4");
            workers.browse.send(Browse::Schemas).unwrap();
            let Event::Schemas(Ok(schemas)) = event() else {
                panic!("schema listing failed")
            };
            assert!(schemas.contains(&"dockline_lab".to_owned()));
        }
    }

    #[test]
    #[ignore = "requires an isolated local MySQL fixture; see README"]
    fn mysql_session_and_catalog() {
        let port = std::env::var("DOCKLINE_TEST_PORT")
            .unwrap()
            .parse()
            .unwrap();
        let ca_file = std::env::var_os("DOCKLINE_TEST_CA").map(std::path::PathBuf::from);
        let profile = Profile {
            port,
            tls: ca_file.is_some(),
            ca_file,
            database: "dockline_lab".into(),
            ..Profile::default()
        };
        let ctx = eframe::egui::Context::default();
        let workers = Workers::new(&profile, String::new(), ctx);
        let event = || {
            workers
                .events
                .recv_timeout(Duration::from_secs(10))
                .unwrap()
        };
        let info = match event() {
            Event::Connected(result) => result.expect("could not connect to the MySQL fixture"),
            _ => panic!("missing connection result"),
        };
        assert!(info.can_cancel());

        workers.browse.send(Browse::Schemas).unwrap();
        let Event::Schemas(Ok(schemas)) = event() else {
            panic!("schema listing failed")
        };
        assert!(schemas.contains(&profile.database));
        for (object_kind, name) in [
            (ObjectKind::Table, "inventory"),
            (ObjectKind::View, "available_inventory"),
            (ObjectKind::Procedure, "inventory_summary"),
            (ObjectKind::Function, "inventory_threshold"),
            (ObjectKind::Trigger, "inventory_quantity"),
            (ObjectKind::Event, "inventory_check"),
        ] {
            workers
                .browse
                .send(Browse::Objects {
                    schema: profile.database.clone(),
                    kind: object_kind,
                })
                .unwrap();
            let Event::Objects {
                schema,
                kind: listed_kind,
                result,
            } = event()
            else {
                panic!("missing listing for {object_kind:?}");
            };
            assert_eq!(schema, profile.database);
            assert_eq!(listed_kind, object_kind);
            let objects = result.expect("list category");
            assert_eq!(
                objects
                    .iter()
                    .map(|object| object.name.as_str())
                    .collect::<Vec<_>>(),
                [name]
            );
            let object = &objects[0];
            workers
                .browse
                .send(Browse::Lookup {
                    request: 32,
                    object: ObjectLookup {
                        schema: Some(profile.database.clone()),
                        name: name.into(),
                        kind: LookupKind::Any,
                    },
                })
                .unwrap();
            let Event::Lookup {
                request: 32,
                result,
            } = event()
            else {
                panic!("missing source lookup")
            };
            assert_eq!(result.expect("object lookup"), objects);
            for kind in [
                Inspection::Definition,
                Inspection::Columns,
                Inspection::Data,
            ]
            .into_iter()
            .filter(|kind| kind.supported_by(object_kind))
            {
                workers
                    .browse
                    .send(Browse::Inspect {
                        tab: 7,
                        preview_limit: 1,
                        object: object.clone(),
                        kind,
                    })
                    .unwrap();
                let Event::Inspected {
                    tab: 7,
                    kind: inspected_kind,
                    result,
                } = event()
                else {
                    panic!("missing inspector result for {object_kind:?} / {kind:?}");
                };
                assert_eq!(inspected_kind, kind);
                let grid = result.expect("inspect object");
                assert!(!grid.rows.is_empty());
                if kind == Inspection::Data {
                    assert_eq!(grid.rows.len(), 1);
                }
                if kind == Inspection::Definition {
                    let sql = object_kind
                        .definition(&grid)
                        .expect("find the definition column")
                        .text();
                    assert!(
                        sql.starts_with("CREATE ")
                            && sql.contains(object_kind.keyword())
                            && sql.contains(name),
                        "{sql}"
                    );
                }
            }
        }
        workers
            .browse
            .send(Browse::Objects {
                schema: "information_schema".into(),
                kind: ObjectKind::View,
            })
            .unwrap();
        let Event::Objects {
            result: Ok(views), ..
        } = event()
        else {
            panic!("missing system views")
        };
        assert!(
            views
                .iter()
                .any(|view| view.name.eq_ignore_ascii_case("TABLES"))
        );

        let send_with_limit = |sql: &str, row_limit| {
            workers
                .query
                .send(Run {
                    tab: 1,
                    row_limit,
                    sql: sql.to_owned(),
                })
                .unwrap()
        };
        let send = |sql: &str| send_with_limit(sql, ROW_LIMIT);
        let run = |sql: &str| {
            send(sql);
            let Event::Executed { tab: 1, report } = event() else {
                panic!("missing query report")
            };
            report
        };
        let encryption = run("SHOW SESSION STATUS LIKE 'Ssl_cipher'");
        let Output::Grid(grid) = &encryption.outputs[0] else {
            panic!("missing connection encryption status")
        };
        assert_eq!(!grid.rows[0][1].text().is_empty(), profile.tls);
        let report = run(
            "CREATE TEMPORARY TABLE dockline_check (id INT); START TRANSACTION; INSERT INTO dockline_check VALUES (8)",
        );
        assert!(report.failure.is_none(), "{report:?}");
        assert!(matches!(
            report.outputs[2],
            Output::Status { affected: 1, .. }
        ));
        let report = run(
            "SELECT id, '中文', NULL, _binary 'abc' FROM dockline_check; SELECT nonexistent_name",
        );
        assert!(
            report
                .failure
                .as_ref()
                .is_some_and(|error| !error.disconnected)
        );
        let Output::Grid(grid) = &report.outputs[0] else {
            panic!("missing partial result")
        };
        assert_eq!(grid.rows[0][0].text(), "8");
        assert_eq!(grid.rows[0][1].text(), "中文");
        assert!(matches!(grid.rows[0][2], Cell::Null));
        assert_eq!(grid.rows[0][3].text(), "0x616263");
        let report = run("ROLLBACK; SELECT COUNT(*) FROM dockline_check");
        let Output::Grid(grid) = &report.outputs[1] else {
            panic!("missing rollback result")
        };
        assert_eq!(grid.rows[0][0].text(), "0");
        let report = run(
            "SET SESSION cte_max_recursion_depth=2500; WITH RECURSIVE x(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM x WHERE n<2100) SELECT n FROM x",
        );
        let Output::Grid(grid) = &report.outputs[1] else {
            panic!("missing limited result")
        };
        assert_eq!((grid.rows.len(), grid.total_rows), (ROW_LIMIT, 2100));

        send_with_limit("SELECT 1 UNION ALL SELECT 2 UNION ALL SELECT 3", 2);
        let Event::Executed { tab: 1, report } = event() else {
            panic!("missing query report with configured row limit");
        };
        let Output::Grid(grid) = &report.outputs[0] else {
            panic!("missing result with configured row limit");
        };
        assert_eq!((grid.rows.len(), grid.total_rows), (2, 3));

        send("SELECT id FROM inventory WHERE SLEEP(25) = 0; SELECT 1");
        let (mut monitor, _) = connect(options(
            &profile,
            String::new(),
            true,
            Duration::from_secs(5),
        ))
        .unwrap();
        let start = Instant::now();
        while monitor.exec_first::<String, _, _>("SELECT INFO FROM information_schema.PROCESSLIST WHERE ID=? AND INFO LIKE 'SELECT id FROM inventory WHERE SLEEP(%'", (info.id,)).unwrap().is_none() {
            assert!(start.elapsed() < Duration::from_secs(5), "query did not start");
            thread::sleep(Duration::from_millis(20));
        }
        workers.cancel(info);
        let mut cancelled_query = false;
        for _ in 0..2 {
            match event() {
                Event::Cancelled(result) => assert!(result.is_ok(), "{result:?}"),
                Event::Executed { report, .. } => {
                    assert!(report.failure.is_some_and(|error| !error.disconnected));
                    cancelled_query = true;
                }
                _ => panic!("unexpected event after cancellation"),
            }
        }
        assert!(cancelled_query);
        assert!(run("SELECT 1").failure.is_none());
    }
}
