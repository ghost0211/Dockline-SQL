use crate::{
    profiles::{Profile, TlsMode},
    ssh,
};
use mysql::{Conn, LocalInfileHandler, Opts, OptsBuilder, SslOpts, Value, prelude::Queryable};
use std::{
    fmt::Write as _,
    fs,
    io::{self, BufWriter, Write as _},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};

pub const ROW_LIMIT: usize = 2_000;
pub const PREVIEW_LIMIT: usize = 200;
pub const DEFAULT_PAGE_SIZE: usize = 100;
const SET_LIMIT: usize = 32;
const CELL_LIMIT: usize = 64 * 1024;
const RESULT_BUDGET: usize = 16 * 1024 * 1024;
const SESSION_ATTRIBUTE: &str = "dockline_query_session";

#[derive(Clone, Debug)]
pub struct Failure {
    pub code: Option<u16>,
    pub sql_state: Option<String>,
    pub message: String,
    pub disconnected: bool,
}

impl Failure {
    pub fn local(message: impl Into<String>, disconnected: bool) -> Self {
        Self {
            code: None,
            sql_state: None,
            message: message.into(),
            disconnected,
        }
    }

    pub fn display_text(&self) -> String {
        match (self.code, self.sql_state.as_deref()) {
            (Some(code), Some(state)) if !state.is_empty() => {
                format!("ERROR {code} ({state}): {}", self.message)
            }
            (Some(code), _) => format!("ERROR {code}: {}", self.message),
            _ => self.message.clone(),
        }
    }

    /// Returns `(title_key, hint_key)` for well-known MySQL error codes so the UI can
    /// render clear localized explanations alongside the raw server message.
    pub fn diagnosis(&self) -> Option<(&'static str, &'static str)> {
        let code = self.code?;
        Some(match code {
            1007 => (
                "Database already exists",
                "Use CREATE DATABASE IF NOT EXISTS or choose another database name.",
            ),
            1008 => (
                "Database does not exist",
                "Verify the schema name or use DROP DATABASE IF EXISTS.",
            ),
            1044 | 1045 => (
                "Access denied",
                "Check the username, password, client host, and privileges for this server.",
            ),
            1046 => (
                "No database selected",
                "Double-click or right-click a database in the sidebar to set it active, or run USE `schema`;",
            ),
            1048 => (
                "Column cannot be NULL",
                "Provide a non-NULL value for this column or allow NULL in the table definition.",
            ),
            1049 => (
                "Unknown database",
                "Refresh the sidebar and verify the schema name spelling.",
            ),
            1050 => (
                "Table already exists",
                "Use CREATE TABLE IF NOT EXISTS or import into the existing table instead.",
            ),
            1051 | 1146 => (
                "Table or view does not exist",
                "Check the active database and verify table spelling and case sensitivity.",
            ),
            1052 => (
                "Ambiguous column name",
                "Qualify the column with its table name or alias (for example `u.id`).",
            ),
            1054 => (
                "Unknown column",
                "Check the column spelling and make sure the right table or alias is referenced.",
            ),
            1055 => (
                "GROUP BY expression error (ONLY_FULL_GROUP_BY)",
                "Include non-aggregated SELECT columns in GROUP BY or wrap them in an aggregate function such as ANY_VALUE().",
            ),
            1060 => (
                "Duplicate column name",
                "Choose a unique column name or alias in this table or query.",
            ),
            1062 => (
                "Duplicate key value",
                "A row with this primary or unique key already exists. Update the key or use INSERT IGNORE / ON DUPLICATE KEY UPDATE.",
            ),
            1064 => (
                "SQL syntax error",
                "Inspect the SQL near the quoted fragment and line number for missing commas, quotes, parentheses, or reserved words.",
            ),
            1096 => (
                "No tables used",
                "Specify a table in FROM when using SELECT *, or select explicit expressions instead (for example SELECT 1 FROM DUAL).",
            ),
            1111 => (
                "Invalid use of group function",
                "Aggregate functions such as COUNT() or SUM() cannot be placed in WHERE; use HAVING instead.",
            ),
            1136 => (
                "Column count does not match value count",
                "Make sure the number of values in VALUES (...) matches the listed target columns.",
            ),
            1142 => (
                "Insufficient privileges",
                "Your MySQL account lacks permission for this operation. Ask an administrator to GRANT the required privilege.",
            ),
            1205 => (
                "Lock wait timeout exceeded",
                "Another session is holding a row or table lock. Check Active sessions (PROCESSLIST) or retry the statement.",
            ),
            1213 => (
                "Deadlock detected",
                "MySQL rolled back this transaction due to conflicting lock order. Re-run the transaction.",
            ),
            1264 => (
                "Numeric value out of range",
                "The value exceeds the column's numeric type range. Widen the column type or check the input value.",
            ),
            1265 | 1406 => (
                "Data too long or truncated",
                "The input value exceeds the column length or allowed ENUM/SET values.",
            ),
            1290 => (
                "Server option or read-only restriction",
                "The server is running in read-only mode or restricts this operation (such as secure_file_priv).",
            ),
            1292 => (
                "Incorrect date, time, or numeric value",
                "Verify date/time format (YYYY-MM-DD HH:MM:SS) and numeric literals.",
            ),
            1305 => (
                "Function or procedure does not exist",
                "Check the routine name, schema prefix, and that there is no stray space before `(`.",
            ),
            1364 => (
                "Field has no default value",
                "Supply a value for every NOT NULL column without a DEFAULT value.",
            ),
            1366 => (
                "Incorrect string or encoding value",
                "The column charset may not support these characters (e.g., emoji requires utf8mb4).",
            ),
            1451 | 1452 => (
                "Foreign key constraint violation",
                "Referenced parent or child rows violate a foreign key rule. Update related rows first.",
            ),
            2002 | 2003 => (
                "Cannot connect to MySQL server",
                "Verify the host, port, firewall, SSH tunnel, and that MySQL is running.",
            ),
            2006 | 2013 => (
                "Connection to MySQL server lost",
                "The server closed the connection or query exceeded wait_timeout / max_allowed_packet. Reconnect and retry.",
            ),
            3024 => (
                "Query execution timeout (max_execution_time)",
                "The statement exceeded the session max_execution_time limit. Increase the query timeout in the toolbar or optimize the query.",
            ),
            3140 | 3141 => (
                "Invalid JSON document",
                "Validate that the JSON string uses double-quoted keys and valid JSON syntax.",
            ),
            _ => return None,
        })
    }
}

impl From<mysql::Error> for Failure {
    fn from(error: mysql::Error) -> Self {
        let disconnected = error.is_connectivity_error();
        if let mysql::Error::MySqlError(server) = error {
            return Self {
                code: Some(server.code),
                sql_state: (!server.state.is_empty()).then_some(server.state),
                message: server.message,
                disconnected,
            };
        }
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
            code: None,
            sql_state: None,
            message,
            disconnected,
        }
    }
}

#[derive(Clone, Debug)]
pub struct SessionInfo {
    pub version: String,
    pub id: u32,
    pub(crate) cancel_token: Option<String>,
    pub tls_tunnel_downgraded: bool,
}

impl SessionInfo {
    pub fn can_cancel(&self) -> bool {
        self.cancel_token.is_some()
    }
}

#[derive(Clone, Debug)]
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

#[allow(dead_code)]
#[derive(Clone, Debug, Default)]
pub struct ColumnMeta {
    pub name: String,
    pub type_name: String,
    pub comment: String,
    pub is_numeric: bool,
    pub is_json: bool,
    pub is_binary: bool,
    pub is_primary_key: bool,
    pub schema: String,
    pub table: String,
    pub org_table: String,
    pub org_name: String,
}

#[derive(Clone, Debug, Default)]
pub struct ColumnInfo {
    pub name: String,
    pub column_type: String,
    pub comment: String,
    pub is_primary_key: bool,
}

#[derive(Clone, Debug, Default)]
pub struct SchemaMeta {
    pub name: String,
    pub charset: String,
    pub collation: String,
}

#[derive(Clone, Debug, Default)]
pub struct TableColumnDef {
    pub name: String,
    pub column_type: String,
    pub nullable: bool,
    pub default_value: Option<String>,
    pub extra: String,
    pub comment: String,
    pub charset: String,
    pub collation: String,
    pub generation_expression: String,
}

#[derive(Clone, Debug, Default)]
pub struct TableIndexDef {
    pub name: String,
    pub unique: bool,
    pub columns: Vec<String>,
    pub sub_parts: Vec<Option<u32>>,
    pub index_type: String,
    pub has_expression: bool,
}

#[derive(Clone, Debug, Default)]
pub struct TableStructure {
    pub schema: String,
    pub name: String,
    pub engine: String,
    pub collation: String,
    pub comment: String,
    pub columns: Vec<TableColumnDef>,
    pub indexes: Vec<TableIndexDef>,
}

#[derive(Clone, Debug, Default)]
pub struct TableForeignKeyDef {
    pub name: String,
    pub table: String,
    pub columns: Vec<String>,
    pub referenced_schema: String,
    pub referenced_table: String,
    pub referenced_columns: Vec<String>,
    pub on_delete: String,
    pub on_update: String,
}

#[derive(Clone, Debug, Default)]
pub struct ErTableInfo {
    pub name: String,
    pub columns: Vec<ColumnInfo>,
}

#[derive(Clone, Debug, Default)]
pub struct SchemaErData {
    pub schema: String,
    pub tables: Vec<ErTableInfo>,
    pub foreign_keys: Vec<TableForeignKeyDef>,
}

pub struct DedicatedSession {
    pub query: Sender<QueryJob>,
    pub events: Receiver<Event>,
    pub info: Option<SessionInfo>,
    pub running: bool,
    pub in_transaction: bool,
    pub no_backslash_escapes: bool,
}

#[derive(Clone, Debug)]
pub struct Grid {
    pub columns: Vec<String>,
    pub column_meta: Vec<ColumnMeta>,
    pub rows: Vec<Vec<Cell>>,
    pub total_rows: usize,
    pub truncated_cells: bool,
    pub more_rows: bool,
}

impl Grid {
    /// Returns a copy of this grid with columns reordered according to `order`
    /// (`display_col -> source_col`).
    pub fn reordered(&self, order: &[usize]) -> Self {
        if order.len() != self.columns.len() {
            return self.clone();
        }
        Self {
            columns: order
                .iter()
                .filter_map(|&src| self.columns.get(src).cloned())
                .collect(),
            column_meta: order
                .iter()
                .filter_map(|&src| self.column_meta.get(src).cloned())
                .collect(),
            rows: self
                .rows
                .iter()
                .map(|row| {
                    order
                        .iter()
                        .map(|&src| row.get(src).cloned().unwrap_or(Cell::Null))
                        .collect()
                })
                .collect(),
            total_rows: self.total_rows,
            truncated_cells: self.truncated_cells,
            more_rows: self.more_rows,
        }
    }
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
    pub server_page: Option<(usize, usize)>,
    pub in_transaction: Option<bool>,
    pub no_backslash_escapes: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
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

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ObjectLookup {
    pub schema: Option<String>,
    pub name: String,
    pub kind: LookupKind,
    pub fallback_all_schemas: bool,
}

impl SchemaObject {
    pub fn qualified(&self) -> String {
        format!("{}.{}", identifier(&self.schema), identifier(&self.name))
    }
}

pub fn identifier(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
}

pub fn build_edit_object_sql(object: &SchemaObject, raw_ddl: &str) -> String {
    let trimmed = raw_ddl.trim().trim_end_matches(';').trim();
    let use_line = format!("USE {};", identifier(&object.schema));
    match object.kind {
        ObjectKind::View => {
            let rewritten = if let Some(rest) = trimmed
                .strip_prefix("CREATE ")
                .or_else(|| trimmed.strip_prefix("create "))
            {
                if rest
                    .get(..11)
                    .is_some_and(|p| p.eq_ignore_ascii_case("OR REPLACE "))
                {
                    trimmed.to_owned()
                } else {
                    format!("CREATE OR REPLACE {rest}")
                }
            } else {
                trimmed.to_owned()
            };
            format!("{use_line}\n\n{rewritten};\n")
        }
        ObjectKind::Procedure | ObjectKind::Function | ObjectKind::Trigger | ObjectKind::Event => {
            format!(
                "{use_line}\nDROP {} IF EXISTS {};\nDELIMITER $$\n{trimmed}\n$$\nDELIMITER ;\n",
                object.kind.keyword(),
                object.qualified(),
            )
        }
        ObjectKind::Table => format!("{use_line}\n\n{trimmed};\n"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MonitorKind {
    Processes,
    Variables,
    Status,
    Locks,
    SlowSql,
    TableHealth,
    Replication,
}

impl MonitorKind {
    pub const ALL: [Self; 7] = [
        Self::Processes,
        Self::Variables,
        Self::Status,
        Self::Locks,
        Self::SlowSql,
        Self::TableHealth,
        Self::Replication,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Processes => "Active sessions",
            Self::Variables => "Server variables",
            Self::Status => "Server status",
            Self::Locks => "Locks & deadlocks",
            Self::SlowSql => "Slow / Top SQL",
            Self::TableHealth => "Tables & indexes",
            Self::Replication => "Replication & binlog",
        }
    }

    pub fn supports_scope(self) -> bool {
        matches!(self, Self::Variables | Self::Status)
    }

    pub fn supports_auto_refresh(self) -> bool {
        matches!(
            self,
            Self::Processes | Self::Status | Self::Locks | Self::Replication
        )
    }

    pub fn export_stem(self) -> &'static str {
        match self {
            Self::Processes => "processlist",
            Self::Variables => "server_variables",
            Self::Status => "server_status",
            Self::Locks => "lock_waits",
            Self::SlowSql => "slow_top_sql",
            Self::TableHealth => "table_index_health",
            Self::Replication => "replication_status",
        }
    }
}

#[derive(Clone, Debug)]
pub struct MonitorPayload {
    pub grid: Grid,
    pub secondary: Vec<(String, Grid)>,
    pub detail_text: Option<String>,
    pub notes: Vec<String>,
}

impl MonitorPayload {
    pub fn simple(grid: Grid) -> Self {
        Self {
            grid,
            secondary: Vec::new(),
            detail_text: None,
            notes: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableMaintenanceOp {
    Analyze,
    Check,
    Optimize,
    Repair,
}

impl TableMaintenanceOp {
    pub const ALL: [Self; 4] = [Self::Analyze, Self::Check, Self::Optimize, Self::Repair];

    pub fn keyword(self) -> &'static str {
        match self {
            Self::Analyze => "ANALYZE TABLE",
            Self::Check => "CHECK TABLE",
            Self::Optimize => "OPTIMIZE TABLE",
            Self::Repair => "REPAIR TABLE",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Analyze => "Analyze table",
            Self::Check => "Check table",
            Self::Optimize => "Optimize table",
            Self::Repair => "Repair table",
        }
    }

    pub fn is_mutating(self) -> bool {
        matches!(self, Self::Optimize | Self::Repair)
    }

    pub fn build_sql(self, schema: &str, table: &str) -> String {
        format!(
            "{} {}.{};",
            self.keyword(),
            identifier(schema),
            identifier(table)
        )
    }
}

pub fn format_set_variable_sql(name: &str, value: &str, global: bool) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return Err("Invalid MySQL system variable name.".into());
    }
    let scope = if global { "GLOBAL" } else { "SESSION" };
    let trimmed = value.trim();
    let rhs = if trimmed.eq_ignore_ascii_case("DEFAULT") {
        "DEFAULT".to_owned()
    } else if trimmed.eq_ignore_ascii_case("ON") {
        "ON".to_owned()
    } else if trimmed.eq_ignore_ascii_case("OFF") {
        "OFF".to_owned()
    } else if !trimmed.is_empty()
        && (trimmed.parse::<i64>().is_ok()
            || trimmed.parse::<u64>().is_ok()
            || (trimmed.contains('.') && trimmed.parse::<f64>().is_ok()))
    {
        trimmed.to_owned()
    } else {
        sql_quote(value)
    };
    Ok(format!("SET {scope} `{name}` = {rhs}"))
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AccountEntry {
    pub user: String,
    pub host: String,
    pub plugin: String,
    pub locked: bool,
    pub password_expired: bool,
    pub is_role: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RoleEdge {
    pub from_user: String,
    pub from_host: String,
    pub to_user: String,
    pub to_host: String,
    pub with_admin: bool,
}

#[derive(Clone, Debug)]
pub struct UsersSnapshot {
    pub accounts: Vec<AccountEntry>,
    pub role_edges: Vec<RoleEdge>,
    pub supports_roles: bool,
}

pub fn format_account_ref(user: &str, host: &str) -> String {
    format!("{}@{}", sql_quote(user), sql_quote(host))
}

fn validate_plugin_name(plugin: &str) -> Result<Option<&str>, String> {
    let p = plugin.trim();
    if p.is_empty() {
        return Ok(None);
    }
    if p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        Ok(Some(p))
    } else {
        Err("Invalid authentication plugin name.".into())
    }
}

pub fn build_create_user_sql(
    user: &str,
    host: &str,
    password: &str,
    plugin: &str,
    locked: bool,
) -> Result<String, String> {
    let user = user.trim();
    let host = if host.trim().is_empty() {
        "%"
    } else {
        host.trim()
    };
    if user.is_empty() {
        return Err("Username cannot be empty.".into());
    }
    let account = format_account_ref(user, host);
    let mut sql = format!("CREATE USER {account}");
    if let Some(plugin) = validate_plugin_name(plugin)? {
        sql.push_str(&format!(" IDENTIFIED WITH {plugin}"));
        if !password.is_empty() {
            sql.push_str(&format!(" BY {}", sql_quote(password)));
        }
    } else if !password.is_empty() {
        sql.push_str(&format!(" IDENTIFIED BY {}", sql_quote(password)));
    }
    if locked {
        sql.push_str(" ACCOUNT LOCK");
    }
    Ok(sql)
}

pub fn build_alter_user_password_sql(
    user: &str,
    host: &str,
    password: &str,
    plugin: &str,
) -> Result<String, String> {
    let account = format_account_ref(user, host);
    let mut sql = format!("ALTER USER {account}");
    if let Some(plugin) = validate_plugin_name(plugin)? {
        sql.push_str(&format!(
            " IDENTIFIED WITH {plugin} BY {}",
            sql_quote(password)
        ));
    } else {
        sql.push_str(&format!(" IDENTIFIED BY {}", sql_quote(password)));
    }
    Ok(sql)
}

pub fn build_alter_user_lock_sql(user: &str, host: &str, lock: bool) -> String {
    format!(
        "ALTER USER {} ACCOUNT {}",
        format_account_ref(user, host),
        if lock { "LOCK" } else { "UNLOCK" }
    )
}

pub fn build_drop_account_sql(user: &str, host: &str, is_role: bool) -> String {
    let keyword = if is_role { "ROLE" } else { "USER" };
    format!("DROP {keyword} {}", format_account_ref(user, host))
}

pub fn build_create_role_sql(name: &str, host: &str) -> Result<String, String> {
    let name = name.trim();
    let host = if host.trim().is_empty() {
        "%"
    } else {
        host.trim()
    };
    if name.is_empty() {
        return Err("Role name cannot be empty.".into());
    }
    Ok(format!("CREATE ROLE {}", format_account_ref(name, host)))
}

pub fn build_privilege_sql(
    grant: bool,
    privileges: &[&str],
    schema: &str,
    table: &str,
    user: &str,
    host: &str,
    with_grant_option: bool,
) -> Result<String, String> {
    if privileges.is_empty() {
        return Err("Select at least one privilege.".into());
    }
    let priv_list = if privileges.contains(&"ALL PRIVILEGES") {
        "ALL PRIVILEGES".to_owned()
    } else {
        privileges.join(", ")
    };
    let schema = schema.trim();
    let table = table.trim();
    let target = if schema.is_empty() || schema == "*" {
        "*.*".to_owned()
    } else if table.is_empty() || table == "*" {
        format!("{}.*", identifier(schema))
    } else {
        format!("{}.{}", identifier(schema), identifier(table))
    };
    let account = format_account_ref(user, host);
    if grant {
        let mut sql = format!("GRANT {priv_list} ON {target} TO {account}");
        if with_grant_option {
            sql.push_str(" WITH GRANT OPTION");
        }
        Ok(sql)
    } else {
        Ok(format!("REVOKE {priv_list} ON {target} FROM {account}"))
    }
}

pub fn build_role_assignment_sql(
    grant: bool,
    role_user: &str,
    role_host: &str,
    target_user: &str,
    target_host: &str,
    with_admin: bool,
) -> String {
    let role_ref = format_account_ref(role_user, role_host);
    let target_ref = format_account_ref(target_user, target_host);
    if grant {
        let mut sql = format!("GRANT {role_ref} TO {target_ref}");
        if with_admin {
            sql.push_str(" WITH ADMIN OPTION");
        }
        sql
    } else {
        format!("REVOKE {role_ref} FROM {target_ref}")
    }
}

pub fn build_default_role_all_sql(user: &str, host: &str) -> String {
    format!("SET DEFAULT ROLE ALL TO {}", format_account_ref(user, host))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Inspection {
    Columns,
    Indexes,
    ForeignKeys,
    Triggers,
    Stats,
    Data,
    Definition,
}

impl Inspection {
    pub fn supported_by(self, kind: ObjectKind) -> bool {
        match self {
            Self::Definition => true,
            Self::Columns | Self::Data => kind.has_rows(),
            Self::Indexes | Self::ForeignKeys | Self::Triggers | Self::Stats => {
                kind == ObjectKind::Table
            }
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct DataQuery {
    pub filter: String,
    pub order_by: String,
    pub limit: usize,
    pub offset: usize,
}

pub struct Run {
    pub tab: u64,
    pub sql: String,
    pub schema: Option<String>,
    pub row_limit: usize,
    pub auto_limit: bool,
    pub server_page: Option<(usize, usize)>,
    /// Optional per-run server-side `SET SESSION max_execution_time` in milliseconds.
    /// `None` uses the connection default; `Some(0)` disables the server timeout.
    pub max_execution_time_ms: Option<u64>,
}

#[derive(Clone, Debug)]
pub struct TableEditStmt {
    pub sql: String,
    /// When true (UPDATE/DELETE), verifies `affected_rows() == 1` and rolls back otherwise.
    pub expect_one_row: bool,
}

pub enum QueryJob {
    Execute(Run),
    ApplyTableEdits {
        tab: u64,
        statements: Vec<TableEditStmt>,
    },
    CountRows {
        tab: u64,
        sql: String,
        schema: Option<String>,
    },
    UseSchema {
        schema: String,
        notify: bool,
    },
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
    SearchObjects {
        query: String,
        include_system: bool,
    },
    Inspect {
        tab: u64,
        object: SchemaObject,
        kind: Inspection,
        data: DataQuery,
    },
    SchemaMetadata {
        schema: String,
    },
    TableStructure {
        schema: String,
        table: String,
    },
    EditObjectDdl {
        object: SchemaObject,
    },
    Monitor {
        tab: u64,
        kind: MonitorKind,
        global: bool,
    },
    SetVariable {
        tab: u64,
        name: String,
        value: String,
        global: bool,
    },
    LoadUsers {
        tab: u64,
    },
    LoadGrants {
        tab: u64,
        user: String,
        host: String,
    },
    RunAccountSql {
        tab: u64,
        sql: String,
        summary: String,
        reload_users: bool,
        reload_grants_for: Option<(String, String)>,
    },
    TableMaintenance {
        schema: String,
        table: String,
        op: TableMaintenanceOp,
    },
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportFormat {
    #[default]
    Csv,
    Xlsx,
    Xls,
    Json,
    SqlInsert,
    Markdown,
}

impl ExportFormat {
    pub const ALL: [Self; 6] = [
        Self::Csv,
        Self::Xlsx,
        Self::Xls,
        Self::Json,
        Self::SqlInsert,
        Self::Markdown,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Csv => "CSV (.csv)",
            Self::Xlsx => "Excel (.xlsx)",
            Self::Xls => "Excel 97-2003 (.xls)",
            Self::Json => "JSON (.json)",
            Self::SqlInsert => "SQL INSERT (.sql)",
            Self::Markdown => "Markdown (.md)",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Xlsx => "xlsx",
            Self::Xls => "xls",
            Self::Json => "json",
            Self::SqlInsert => "sql",
            Self::Markdown => "md",
        }
    }
}

#[derive(Clone, Debug)]
pub struct ExportOptions {
    pub format: ExportFormat,
    pub csv_bom: bool,
    pub csv_null_literal: bool,
    pub table_name: Option<String>,
}

pub enum Event {
    Lookup {
        request: u64,
        result: Result<Vec<SchemaObject>, Failure>,
    },
    ColumnNames {
        schema: String,
        table: String,
        result: Result<Vec<ColumnInfo>, Failure>,
    },
    Connected(Result<SessionInfo, Failure>),
    Reconnected(SessionInfo),
    Executed {
        tab: u64,
        report: RunReport,
    },
    RowCounted {
        tab: u64,
        result: Result<u64, Failure>,
    },
    SchemaChanged {
        schema: String,
        notify: bool,
        result: Result<(), Failure>,
    },
    Schemas(Result<Vec<String>, Failure>),
    Objects {
        schema: String,
        kind: ObjectKind,
        result: Result<Vec<SchemaObject>, Failure>,
    },
    SearchObjects {
        query: String,
        result: Result<Vec<SchemaObject>, Failure>,
    },
    Inspected {
        tab: u64,
        kind: Inspection,
        result: Result<Grid, Failure>,
    },
    SchemaMetadata {
        schema: String,
        result: Result<SchemaMeta, Failure>,
    },
    TableStructure {
        schema: String,
        table: String,
        result: Result<TableStructure, Failure>,
    },
    EditObjectDdl {
        object: SchemaObject,
        result: Result<String, Failure>,
    },
    MonitorData {
        tab: u64,
        kind: MonitorKind,
        global: bool,
        result: Result<MonitorPayload, Failure>,
    },
    MonitorAction {
        tab: u64,
        result: Result<String, Failure>,
    },
    TableMaintenance {
        schema: String,
        table: String,
        op: TableMaintenanceOp,
        result: Result<Grid, Failure>,
    },
    UsersLoaded {
        tab: u64,
        result: Result<UsersSnapshot, Failure>,
    },
    GrantsLoaded {
        tab: u64,
        user: String,
        host: String,
        result: Result<Vec<String>, Failure>,
    },
    UsersAction {
        tab: u64,
        reload_users: bool,
        reload_grants_for: Option<(String, String)>,
        result: Result<String, Failure>,
    },
    Cancelled(Result<(), String>),
    Exported(Result<(usize, PathBuf), String>),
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

#[derive(Clone)]
struct EndpointInfo {
    query_opts: Opts,
    browse_opts: Opts,
    bulk_opts: Opts,
    read_only: bool,
    tls_tunnel_downgraded: bool,
    tunnel: Option<Arc<ssh::Tunnel>>,
    keepalive_secs: u16,
    auto_reconnect: bool,
    default_timeout_ms: Option<u64>,
}

type SharedEndpoint = Arc<Mutex<Option<EndpointInfo>>>;

fn apply_max_execution_time(
    conn: &mut Conn,
    desired_ms: Option<u64>,
    applied_ms: &mut Option<u64>,
    supported: &mut bool,
) {
    if !*supported {
        return;
    }
    let Some(ms) = desired_ms else {
        return;
    };
    if *applied_ms == Some(ms) {
        return;
    }
    match conn.query_drop(format!("SET SESSION max_execution_time = {ms}")) {
        Ok(()) => *applied_ms = Some(ms),
        Err(_) => *supported = false,
    }
}

fn enforce_read_only(conn: &mut Conn) -> Result<(), Failure> {
    if conn
        .query_drop("SET SESSION TRANSACTION READ ONLY")
        .is_err()
    {
        conn.query_drop("SET SESSION transaction_read_only = 1")?;
    }
    Ok(())
}

fn query_server_tx_state(conn: &mut Conn) -> Option<(bool, bool)> {
    let row: Option<(u8, u8)> = conn
        .query_first("SELECT @@in_transaction, @@autocommit")
        .ok()
        .flatten();
    row.map(|(tx, ac)| (tx != 0, ac != 0))
}

fn is_timeout_error(failure: &Failure) -> bool {
    let lower = failure.message.to_ascii_lowercase();
    lower.contains("timed out") || lower.contains("timeout")
}

pub type TableStructureWithFkSamples = (
    TableStructure,
    Vec<TableForeignKeyDef>,
    std::collections::HashMap<String, Vec<String>>,
);

pub struct Workers {
    pub query: Sender<QueryJob>,
    pub browse: Sender<Browse>,
    pub events: Receiver<Event>,
    endpoint: SharedEndpoint,
    cancel_events: Events,
}

impl Workers {
    #[cfg(test)]
    pub fn new(
        profile: &Profile,
        password: String,
        query_timeout: Duration,
        wake: eframe::egui::Context,
    ) -> Self {
        Self::new_with_ssh_secret(profile, password, None, query_timeout, wake)
    }

    pub fn new_with_ssh_secret(
        profile: &Profile,
        password: String,
        ssh_secret: Option<String>,
        query_timeout: Duration,
        wake: eframe::egui::Context,
    ) -> Self {
        let profile_clone = profile.clone();
        let (sender, events) = mpsc::channel();
        let (query, jobs) = mpsc::channel::<QueryJob>();
        let (browse, browsing) = mpsc::channel::<Browse>();
        let (ready_tx, ready_rx) = mpsc::channel::<EndpointInfo>();
        let endpoint: SharedEndpoint = Arc::new(Mutex::new(None));
        let event_sink = Events { sender, wake };
        let sink = event_sink.clone();
        let ep_query = Arc::clone(&endpoint);

        thread::spawn(move || {
            let tunnel = match profile_clone.ssh.as_ref().filter(|s| s.enabled) {
                Some(cfg) => {
                    let open_res = match ssh_secret.as_deref().filter(|s| !s.is_empty()) {
                        Some(sec) => ssh::Tunnel::open_with_secret(
                            cfg,
                            &profile_clone.host,
                            profile_clone.port,
                            Some(sec),
                        ),
                        None => ssh::Tunnel::open(cfg, &profile_clone.host, profile_clone.port),
                    };
                    match open_res {
                        Ok(t) => Some(Arc::new(t)),
                        Err(message) => {
                            sink.send(Event::Connected(Err(Failure::local(message, true))));
                            return;
                        }
                    }
                }
                None => None,
            };
            let local_port = tunnel.as_ref().map(|t| t.local_port);
            let read_only = profile_clone.read_only;
            let keepalive_secs = profile_clone.keepalive_secs.min(600);
            let auto_reconnect = profile_clone.auto_reconnect;
            let effective_timeout_secs: Option<u64> = match profile_clone.query_timeout_secs {
                Some(0) => None,
                Some(secs) => Some(u64::from(secs.max(5))),
                None => Some(query_timeout.as_secs().max(5)),
            };
            let default_timeout_ms = Some(effective_timeout_secs.map_or(0, |s| s * 1000));
            // Give the TCP socket read_timeout a 5s buffer above server-side max_execution_time
            // so MySQL can cleanly return ERROR 3024 without tearing down the connection.
            let socket_read_timeout =
                effective_timeout_secs.map(|s| Duration::from_secs(s.saturating_add(5)));
            let tls_tunnel_downgraded =
                local_port.is_some() && profile_clone.tls_mode() == TlsMode::VerifyIdentity;
            let query_opts = options(
                &profile_clone,
                password.clone(),
                true,
                socket_read_timeout,
                local_port,
            );
            let browse_opts = options(
                &profile_clone,
                password.clone(),
                false,
                Some(Duration::from_secs(25)),
                local_port,
            );
            let bulk_opts = options(&profile_clone, password, false, None, local_port);
            match connect(query_opts.clone(), read_only, tls_tunnel_downgraded) {
                Ok((mut conn, mut session_info)) => {
                    let ep_info = EndpointInfo {
                        query_opts: query_opts.clone(),
                        browse_opts: browse_opts.clone(),
                        bulk_opts,
                        read_only,
                        tls_tunnel_downgraded,
                        tunnel: tunnel.clone(),
                        keepalive_secs,
                        auto_reconnect,
                        default_timeout_ms,
                    };
                    if let Ok(mut guard) = ep_query.lock() {
                        *guard = Some(ep_info.clone());
                    }
                    let _ = ready_tx.send(ep_info);
                    sink.send(Event::Connected(Ok(session_info.clone())));

                    let mut active_schema = (!profile_clone.database.is_empty())
                        .then(|| profile_clone.database.clone());
                    let mut in_tx = false;
                    let mut autocommit = true;
                    let mut last_used = Instant::now();
                    let mut applied_max_exec: Option<u64> = None;
                    let mut max_exec_supported = true;
                    let keepalive_interval = (keepalive_secs > 0)
                        .then(|| Duration::from_secs(u64::from(keepalive_secs.max(5))));

                    loop {
                        let job = match keepalive_interval {
                            Some(interval) => match jobs.recv_timeout(interval) {
                                Ok(job) => job,
                                Err(mpsc::RecvTimeoutError::Timeout) => {
                                    if !in_tx && last_used.elapsed() >= interval {
                                        if conn.ping().is_ok() {
                                            last_used = Instant::now();
                                        } else if auto_reconnect
                                            && tunnel.as_ref().is_none_or(|t| t.is_alive())
                                        {
                                            if let Ok((mut new_conn, new_info)) = connect(
                                                query_opts.clone(),
                                                read_only,
                                                tls_tunnel_downgraded,
                                            ) {
                                                if let Some(schema) = &active_schema {
                                                    let _ = new_conn.query_drop(format!(
                                                        "USE {}",
                                                        identifier(schema)
                                                    ));
                                                }
                                                conn = new_conn;
                                                session_info = new_info.clone();
                                                in_tx = false;
                                                autocommit = true;
                                                applied_max_exec = None;
                                                max_exec_supported = true;
                                                last_used = Instant::now();
                                                sink.send(Event::Reconnected(new_info));
                                            } else {
                                                last_used = Instant::now();
                                            }
                                        }
                                    }
                                    continue;
                                }
                                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                            },
                            None => match jobs.recv() {
                                Ok(job) => job,
                                Err(_) => break,
                            },
                        };
                        if !in_tx
                            && last_used.elapsed() > Duration::from_secs(25)
                            && conn.ping().is_err()
                        {
                            if let Some(t) = &tunnel
                                && !t.is_alive()
                            {
                                let detail = t
                                    .last_error()
                                    .unwrap_or_else(|| "SSH tunnel process exited.".into());
                                let failure =
                                    Failure::local(format!("SSH tunnel closed: {detail}"), true);
                                match job {
                                    QueryJob::Execute(run) => sink.send(Event::Executed {
                                        tab: run.tab,
                                        report: RunReport {
                                            outputs: Vec::new(),
                                            failure: Some(failure),
                                            elapsed: Duration::ZERO,
                                            omitted_sets: 0,
                                            server_page: run.server_page,
                                            in_transaction: Some(false),
                                            no_backslash_escapes: false,
                                        },
                                    }),
                                    QueryJob::ApplyTableEdits { tab, .. } => {
                                        sink.send(Event::Executed {
                                            tab,
                                            report: RunReport {
                                                outputs: Vec::new(),
                                                failure: Some(failure),
                                                elapsed: Duration::ZERO,
                                                omitted_sets: 0,
                                                server_page: None,
                                                in_transaction: Some(false),
                                                no_backslash_escapes: false,
                                            },
                                        });
                                    }
                                    QueryJob::CountRows { tab, .. } => {
                                        sink.send(Event::RowCounted {
                                            tab,
                                            result: Err(failure),
                                        });
                                    }
                                    QueryJob::UseSchema { schema, notify } => {
                                        sink.send(Event::SchemaChanged {
                                            schema,
                                            notify,
                                            result: Err(failure),
                                        });
                                    }
                                }
                                break;
                            }
                            if auto_reconnect
                                && let Ok((mut new_conn, new_info)) =
                                    connect(query_opts.clone(), read_only, tls_tunnel_downgraded)
                            {
                                if let Some(schema) = &active_schema {
                                    let _ =
                                        new_conn.query_drop(format!("USE {}", identifier(schema)));
                                }
                                conn = new_conn;
                                session_info = new_info.clone();
                                in_tx = false;
                                autocommit = true;
                                applied_max_exec = None;
                                max_exec_supported = true;
                                sink.send(Event::Reconnected(new_info));
                            }
                        }
                        match job {
                            QueryJob::Execute(run) => {
                                if let Some(target) = &run.schema
                                    && active_schema.as_deref() != Some(target.as_str())
                                {
                                    match conn.query_drop(format!("USE {}", identifier(target))) {
                                        Ok(()) => {
                                            active_schema = Some(target.clone());
                                            sink.send(Event::SchemaChanged {
                                                schema: target.clone(),
                                                notify: false,
                                                result: Ok(()),
                                            });
                                        }
                                        Err(error) => {
                                            let failure = Failure::from(error);
                                            let disconnected = failure.disconnected;
                                            sink.send(Event::Executed {
                                                tab: run.tab,
                                                report: RunReport {
                                                    outputs: Vec::new(),
                                                    failure: Some(failure),
                                                    elapsed: Duration::ZERO,
                                                    omitted_sets: 0,
                                                    server_page: run.server_page,
                                                    in_transaction: Some(in_tx),
                                                    no_backslash_escapes: conn
                                                        .no_backslash_escape(),
                                                },
                                            });
                                            if disconnected {
                                                break;
                                            }
                                            continue;
                                        }
                                    }
                                }
                                let desired_timeout_ms =
                                    run.max_execution_time_ms.or(default_timeout_ms);
                                apply_max_execution_time(
                                    &mut conn,
                                    desired_timeout_ms,
                                    &mut applied_max_exec,
                                    &mut max_exec_supported,
                                );
                                let mut report = execute(
                                    &mut conn,
                                    &run.sql,
                                    run.row_limit,
                                    run.auto_limit,
                                    run.server_page,
                                );
                                last_used = Instant::now();
                                let disconnected =
                                    report.failure.as_ref().is_some_and(|e| e.disconnected);
                                let timed_out =
                                    report.failure.as_ref().is_some_and(is_timeout_error);
                                if report.failure.is_none()
                                    && let Some(schema) = crate::sql::completion::last_use(&run.sql)
                                {
                                    active_schema = Some(schema);
                                }
                                if !disconnected {
                                    let tx_hint = crate::sql::transaction_change(&run.sql);
                                    let need_probe = in_tx
                                        || !autocommit
                                        || tx_hint.is_some()
                                        || report.failure.is_some()
                                        || run.sql.contains(';');
                                    if need_probe {
                                        if let Some((srv_tx, srv_ac)) =
                                            query_server_tx_state(&mut conn)
                                        {
                                            in_tx = srv_tx;
                                            autocommit = srv_ac;
                                        } else if report.failure.is_none()
                                            && let Some(tx) = tx_hint
                                        {
                                            in_tx = tx;
                                        }
                                    }
                                    report.in_transaction = Some(in_tx);
                                    report.no_backslash_escapes = conn.no_backslash_escape();
                                } else if timed_out && session_info.can_cancel() {
                                    let opts_kill = browse_opts.clone();
                                    let info_kill = session_info.clone();
                                    thread::spawn(move || {
                                        let _ = cancel(opts_kill, &info_kill);
                                    });
                                }
                                sink.send(Event::Executed {
                                    tab: run.tab,
                                    report,
                                });
                                if disconnected {
                                    break;
                                }
                            }
                            QueryJob::ApplyTableEdits { tab, statements } => {
                                let started = Instant::now();
                                let mut report = RunReport {
                                    outputs: Vec::new(),
                                    failure: None,
                                    elapsed: Duration::ZERO,
                                    omitted_sets: 0,
                                    server_page: None,
                                    in_transaction: Some(in_tx),
                                    no_backslash_escapes: conn.no_backslash_escape(),
                                };
                                if read_only {
                                    report.failure = Some(Failure::local(
                                        "Connection is in read-only mode.",
                                        false,
                                    ));
                                } else if in_tx {
                                    report.failure = Some(Failure::local(
                                        "Commit or roll back the active transaction before applying table edits.",
                                        false,
                                    ));
                                } else {
                                    match conn.query_drop("START TRANSACTION") {
                                        Ok(()) => {
                                            let mut total_affected = 0u64;
                                            let mut err_out: Option<Failure> = None;
                                            for (idx, stmt) in statements.iter().enumerate() {
                                                match conn.query_drop(&stmt.sql) {
                                                    Ok(()) => {
                                                        let aff = conn.affected_rows();
                                                        if stmt.expect_one_row && aff != 1 {
                                                            err_out = Some(Failure::local(
                                                                format!(
                                                                    "Statement #{} matched {aff} row(s) instead of 1; rolled back all changes to protect data integrity.",
                                                                    idx + 1
                                                                ),
                                                                false,
                                                            ));
                                                            break;
                                                        }
                                                        total_affected =
                                                            total_affected.saturating_add(aff);
                                                    }
                                                    Err(err) => {
                                                        err_out = Some(Failure::from(err));
                                                        break;
                                                    }
                                                }
                                            }
                                            if let Some(fail) = err_out {
                                                if !fail.disconnected {
                                                    let _ = conn.query_drop("ROLLBACK");
                                                }
                                                report.failure = Some(fail);
                                            } else if let Err(err) = conn.query_drop("COMMIT") {
                                                let fail = Failure::from(err);
                                                if !fail.disconnected {
                                                    let _ = conn.query_drop("ROLLBACK");
                                                }
                                                report.failure = Some(fail);
                                            } else {
                                                report.outputs.push(Output::Status {
                                                    affected: total_affected,
                                                    warnings: conn.warnings(),
                                                    insert_id: None,
                                                    info: format!(
                                                        "{} change statement(s) committed",
                                                        statements.len()
                                                    ),
                                                });
                                            }
                                        }
                                        Err(err) => {
                                            report.failure = Some(Failure::from(err));
                                        }
                                    }
                                }
                                last_used = Instant::now();
                                let disconnected =
                                    report.failure.as_ref().is_some_and(|e| e.disconnected);
                                if !disconnected {
                                    if let Some((srv_tx, srv_ac)) = query_server_tx_state(&mut conn)
                                    {
                                        in_tx = srv_tx;
                                        autocommit = srv_ac;
                                    }
                                    report.in_transaction = Some(in_tx);
                                    report.no_backslash_escapes = conn.no_backslash_escape();
                                }
                                report.elapsed = started.elapsed();
                                sink.send(Event::Executed { tab, report });
                                if disconnected {
                                    break;
                                }
                            }
                            QueryJob::CountRows { tab, sql, schema } => {
                                let mut pre_err: Option<Failure> = None;
                                if let Some(target) = &schema
                                    && active_schema.as_deref() != Some(target.as_str())
                                {
                                    match conn.query_drop(format!("USE {}", identifier(target))) {
                                        Ok(()) => {
                                            active_schema = Some(target.clone());
                                            sink.send(Event::SchemaChanged {
                                                schema: target.clone(),
                                                notify: false,
                                                result: Ok(()),
                                            });
                                        }
                                        Err(error) => {
                                            pre_err = Some(Failure::from(error));
                                        }
                                    }
                                }
                                let result = if let Some(failure) = pre_err {
                                    Err(failure)
                                } else {
                                    match crate::sql::count_query_sql(&sql) {
                                        Some(count_sql) => conn
                                            .query_first::<u64, _>(count_sql)
                                            .map(|n| n.unwrap_or(0))
                                            .map_err(Failure::from),
                                        None => Err(Failure::local(
                                            "Total count is only available for plain SELECT queries.",
                                            false,
                                        )),
                                    }
                                };
                                last_used = Instant::now();
                                let disconnected =
                                    result.as_ref().is_err_and(|error| error.disconnected);
                                sink.send(Event::RowCounted { tab, result });
                                if disconnected {
                                    break;
                                }
                            }
                            QueryJob::UseSchema { schema, notify } => {
                                let result = conn
                                    .query_drop(format!("USE {}", identifier(&schema)))
                                    .map(|()| {
                                        active_schema = Some(schema.clone());
                                    })
                                    .map_err(Failure::from);
                                last_used = Instant::now();
                                let disconnected =
                                    result.as_ref().is_err_and(|error| error.disconnected);
                                sink.send(Event::SchemaChanged {
                                    schema,
                                    notify,
                                    result,
                                });
                                if disconnected {
                                    break;
                                }
                            }
                        }
                    }
                }
                Err(error) => sink.send(Event::Connected(Err(error))),
            }
        });

        let sink = event_sink.clone();
        thread::spawn(move || {
            let Ok(ep_info) = ready_rx.recv() else {
                return;
            };
            let opts = ep_info.browse_opts;
            let read_only = ep_info.read_only;
            let _tunnel = ep_info.tunnel;
            let mut catalog = None;
            for job in browsing {
                let event = match job {
                    Browse::Lookup { request, object } => Event::Lookup {
                        request,
                        result: with_catalog(&mut catalog, &opts, read_only, |conn| {
                            lookup_objects(conn, &object)
                        }),
                    },
                    Browse::ColumnNames { schema, table } => {
                        let result = with_catalog(&mut catalog, &opts, read_only, |conn| {
                            Ok(conn.exec_map(
                                "SELECT COLUMN_NAME, COALESCE(COLUMN_TYPE, ''), COALESCE(COLUMN_COMMENT, ''), COALESCE(COLUMN_KEY, '') \
                                 FROM INFORMATION_SCHEMA.COLUMNS \
                                 WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? \
                                 ORDER BY ORDINAL_POSITION",
                                (&schema, &table),
                                |(name, column_type, comment, key): (String, String, String, String)| {
                                    ColumnInfo {
                                        name,
                                        column_type,
                                        comment,
                                        is_primary_key: key.eq_ignore_ascii_case("PRI"),
                                    }
                                },
                            )?)
                        });
                        Event::ColumnNames {
                            schema,
                            table,
                            result,
                        }
                    }
                    Browse::Schemas => {
                        Event::Schemas(with_catalog(&mut catalog, &opts, read_only, schemas))
                    }
                    Browse::Objects { schema, kind } => {
                        let result = with_catalog(&mut catalog, &opts, read_only, |conn| {
                            objects(conn, &schema, kind)
                        });
                        Event::Objects {
                            schema,
                            kind,
                            result,
                        }
                    }
                    Browse::SearchObjects {
                        query,
                        include_system,
                    } => {
                        let result = with_catalog(&mut catalog, &opts, read_only, |conn| {
                            search_catalog_objects(conn, &query, include_system)
                        });
                        Event::SearchObjects { query, result }
                    }
                    Browse::Inspect {
                        tab,
                        object,
                        kind,
                        data,
                    } => {
                        let result = with_catalog(&mut catalog, &opts, read_only, |conn| {
                            inspect(conn, &object, kind, &data)
                        });
                        Event::Inspected { tab, kind, result }
                    }
                    Browse::SchemaMetadata { schema } => {
                        let result = with_catalog(&mut catalog, &opts, read_only, |conn| {
                            load_schema_meta(conn, &schema)
                        });
                        Event::SchemaMetadata { schema, result }
                    }
                    Browse::TableStructure { schema, table } => {
                        let result = with_catalog(&mut catalog, &opts, read_only, |conn| {
                            load_table_structure(conn, &schema, &table)
                        });
                        Event::TableStructure {
                            schema,
                            table,
                            result,
                        }
                    }
                    Browse::EditObjectDdl { object } => {
                        let result = with_catalog(&mut catalog, &opts, read_only, |conn| {
                            let grid = inspect(
                                conn,
                                &object,
                                Inspection::Definition,
                                &DataQuery::default(),
                            )?;
                            let raw =
                                object
                                    .kind
                                    .definition(&grid)
                                    .map(Cell::text)
                                    .ok_or_else(|| {
                                        Failure::local(
                                            "MySQL did not return a definition for this object.",
                                            false,
                                        )
                                    })?;
                            Ok(build_edit_object_sql(&object, raw))
                        });
                        Event::EditObjectDdl { object, result }
                    }
                    Browse::Monitor { tab, kind, global } => {
                        let result = with_catalog(&mut catalog, &opts, read_only, |conn| {
                            load_monitor(conn, kind, global)
                        });
                        Event::MonitorData {
                            tab,
                            kind,
                            global,
                            result,
                        }
                    }
                    Browse::SetVariable {
                        tab,
                        name,
                        value,
                        global,
                    } => {
                        let result =
                            with_catalog_no_retry(&mut catalog, &opts, read_only, |conn| {
                                let sql = format_set_variable_sql(&name, &value, global)
                                    .map_err(|message| Failure::local(message, false))?;
                                conn.query_drop(&sql)?;
                                Ok(format!("Updated {name} = {value}"))
                            });
                        Event::MonitorAction { tab, result }
                    }
                    Browse::LoadUsers { tab } => {
                        let result =
                            with_catalog(&mut catalog, &opts, read_only, load_users_snapshot);
                        Event::UsersLoaded { tab, result }
                    }
                    Browse::LoadGrants { tab, user, host } => {
                        let result = with_catalog(&mut catalog, &opts, read_only, |conn| {
                            load_account_grants(conn, &user, &host)
                        });
                        Event::GrantsLoaded {
                            tab,
                            user,
                            host,
                            result,
                        }
                    }
                    Browse::RunAccountSql {
                        tab,
                        sql,
                        summary,
                        reload_users,
                        reload_grants_for,
                    } => {
                        // Never auto-replay write DDL/DCL on disconnect to avoid duplicate GRANT/CREATE USER.
                        let result =
                            with_catalog_no_retry(&mut catalog, &opts, read_only, |conn| {
                                conn.query_drop(&sql)?;
                                Ok(summary.clone())
                            });
                        Event::UsersAction {
                            tab,
                            reload_users,
                            reload_grants_for,
                            result,
                        }
                    }
                    Browse::TableMaintenance { schema, table, op } => {
                        let sql = op.build_sql(&schema, &table);
                        let result =
                            with_catalog_no_retry(&mut catalog, &opts, read_only, |conn| {
                                let report = execute(conn, &sql, 500, false, None);
                                if let Some(err) = report.failure {
                                    return Err(err);
                                }
                                match report.outputs.into_iter().next() {
                                    Some(Output::Grid(grid)) => Ok(grid),
                                    _ => Err(Failure::local(
                                        "MySQL returned no maintenance result rows.",
                                        false,
                                    )),
                                }
                            });
                        Event::TableMaintenance {
                            schema,
                            table,
                            op,
                            result,
                        }
                    }
                };
                sink.send(event);
            }
        });

        Self {
            query,
            browse,
            events,
            endpoint,
            cancel_events: event_sink,
        }
    }

    #[cfg(test)]
    pub fn dummy(wake: eframe::egui::Context) -> Self {
        let (query, _qrx) = mpsc::channel();
        let (browse, _brx) = mpsc::channel();
        let (sender, events) = mpsc::channel();
        Self {
            query,
            browse,
            events,
            endpoint: Arc::new(Mutex::new(None)),
            cancel_events: Events { sender, wake },
        }
    }

    #[cfg(test)]
    pub fn dummy_with_channels(
        wake: eframe::egui::Context,
    ) -> (
        Self,
        mpsc::Receiver<QueryJob>,
        mpsc::Receiver<Browse>,
        mpsc::Sender<Event>,
    ) {
        let (query, qrx) = mpsc::channel();
        let (browse, brx) = mpsc::channel();
        let (sender, events) = mpsc::channel();
        let workers = Self {
            query,
            browse,
            events,
            endpoint: Arc::new(Mutex::new(None)),
            cancel_events: Events {
                sender: sender.clone(),
                wake,
            },
        };
        (workers, qrx, brx, sender)
    }

    pub fn cancel(&self, info: SessionInfo) {
        let ep = self.endpoint.lock().ok().and_then(|g| g.clone());
        let sink = self.cancel_events.clone();
        thread::spawn(move || {
            let Some(ep) = ep else {
                sink.send(Event::Cancelled(Err("Connection is not active.".into())));
                return;
            };
            let _keep_tunnel = ep.tunnel;
            sink.send(Event::Cancelled(cancel(ep.browse_opts, &info)));
        });
    }

    /// Runs `KILL` / `KILL QUERY` on a dedicated short-lived connection so it never queues behind slow previews.
    pub fn kill_process_now(&self, tab: u64, process_id: u64, query_only: bool) {
        let ep = self.endpoint.lock().ok().and_then(|g| g.clone());
        let sink = self.cancel_events.clone();
        thread::spawn(move || {
            let Some(ep) = ep else {
                sink.send(Event::MonitorAction {
                    tab,
                    result: Err(Failure::local("Connection is not active.", false)),
                });
                return;
            };
            let _keep_tunnel = ep.tunnel;
            let result = (|| -> Result<String, Failure> {
                let mut conn = Conn::new(ep.browse_opts)?;
                let sql = if query_only {
                    format!("KILL QUERY {process_id}")
                } else {
                    format!("KILL {process_id}")
                };
                conn.query_drop(&sql)?;
                Ok(if query_only {
                    format!("Sent KILL QUERY {process_id}")
                } else {
                    format!("Terminated session #{process_id}")
                })
            })();
            sink.send(Event::MonitorAction { tab, result });
        });
    }

    pub fn export_grid_async(&self, grid: Grid, path: PathBuf, opts_cfg: ExportOptions) {
        let sink = self.cancel_events.clone();
        thread::spawn(move || {
            let result = export_grid(&grid, &path, &opts_cfg).map(|rows| (rows, path));
            sink.send(Event::Exported(result));
        });
    }

    pub fn stream_export(
        &self,
        sql: String,
        default_schema: Option<String>,
        path: PathBuf,
        opts_cfg: ExportOptions,
    ) {
        let ep = self.endpoint.lock().ok().and_then(|g| g.clone());
        let sink = self.cancel_events.clone();
        thread::spawn(move || {
            let Some(ep) = ep else {
                sink.send(Event::Exported(Err("Connection is not active.".into())));
                return;
            };
            let _keep_tunnel = ep.tunnel;
            let result = run_stream_export(
                ep.bulk_opts,
                ep.read_only,
                default_schema.as_deref(),
                &sql,
                &path,
                &opts_cfg,
            )
            .map(|rows| (rows, path));
            sink.send(Event::Exported(result));
        });
    }

    pub fn start_import(
        &self,
        job: crate::import::ImportJob,
        cancel: Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<Receiver<crate::import::ImportProgress>, String> {
        let ep = self.endpoint.lock().ok().and_then(|g| g.clone());
        let Some(ep) = ep else {
            return Err("Connection is not active.".into());
        };
        if ep.read_only {
            return Err("Import is blocked because this connection is in read-only mode.".into());
        }
        let wake = self.cancel_events.wake.clone();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _keep_tunnel = ep.tunnel;
            crate::import::run_import(ep.bulk_opts, job, tx, wake, cancel);
        });
        Ok(rx)
    }

    pub fn load_schema_snapshot_async(
        &self,
        schema: String,
    ) -> Result<Receiver<Result<crate::schema_diff::SchemaSnapshot, Failure>>, String> {
        let ep = self
            .endpoint
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .ok_or_else(|| "Connection is not active.".to_owned())?;
        let wake = self.cancel_events.wake.clone();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _keep_tunnel = ep.tunnel;
            let res = (|| -> Result<crate::schema_diff::SchemaSnapshot, Failure> {
                let mut conn = Conn::new(ep.bulk_opts)?;
                if ep.read_only {
                    enforce_read_only(&mut conn)?;
                }
                load_schema_snapshot(&mut conn, &schema)
            })();
            let _ = tx.send(res);
            wake.request_repaint();
        });
        Ok(rx)
    }

    pub fn load_er_diagram_async(
        &self,
        schema: String,
    ) -> Result<Receiver<Result<SchemaErData, Failure>>, String> {
        let ep = self
            .endpoint
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .ok_or_else(|| "Connection is not active.".to_owned())?;
        let wake = self.cancel_events.wake.clone();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _keep_tunnel = ep.tunnel;
            let res = (|| -> Result<SchemaErData, Failure> {
                let mut conn = Conn::new(ep.browse_opts)?;
                if ep.read_only {
                    enforce_read_only(&mut conn)?;
                }
                load_schema_er_data(&mut conn, &schema)
            })();
            let _ = tx.send(res);
            wake.request_repaint();
        });
        Ok(rx)
    }

    pub fn load_table_fks_async(
        &self,
        schema: String,
        table: String,
    ) -> Result<Receiver<Result<Vec<TableForeignKeyDef>, Failure>>, String> {
        let ep = self
            .endpoint
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .ok_or_else(|| "Connection is not active.".to_owned())?;
        let wake = self.cancel_events.wake.clone();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _keep_tunnel = ep.tunnel;
            let res = (|| -> Result<Vec<TableForeignKeyDef>, Failure> {
                let mut conn = Conn::new(ep.browse_opts)?;
                if ep.read_only {
                    enforce_read_only(&mut conn)?;
                }
                load_table_foreign_keys(&mut conn, &schema, Some(&table))
            })();
            let _ = tx.send(res);
            wake.request_repaint();
        });
        Ok(rx)
    }

    pub fn start_backup(
        &self,
        job: crate::backup::BackupJob,
        cancel: Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<Receiver<crate::backup::BackupProgress>, String> {
        let ep = self
            .endpoint
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .ok_or_else(|| "Connection is not active.".to_owned())?;
        let wake = self.cancel_events.wake.clone();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _keep_tunnel = ep.tunnel;
            match Conn::new(ep.bulk_opts) {
                Ok(mut conn) => {
                    if ep.read_only
                        && let Err(e) = enforce_read_only(&mut conn)
                    {
                        let _ = tx.send(crate::backup::BackupProgress::Error(e.message));
                        wake.request_repaint();
                        return;
                    }
                    crate::backup::run_backup(&mut conn, &job, &cancel, |p| {
                        let _ = tx.send(p);
                        wake.request_repaint();
                    });
                }
                Err(err) => {
                    let _ = tx.send(crate::backup::BackupProgress::Error(err.to_string()));
                    wake.request_repaint();
                }
            }
        });
        Ok(rx)
    }

    pub fn start_restore(
        &self,
        job: crate::backup::RestoreJob,
        cancel: Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<Receiver<crate::backup::RestoreProgress>, String> {
        let ep = self
            .endpoint
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .ok_or_else(|| "Connection is not active.".to_owned())?;
        if ep.read_only {
            return Err(
                "Script restore is blocked because this connection is in read-only mode.".into(),
            );
        }
        let wake = self.cancel_events.wake.clone();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _keep_tunnel = ep.tunnel;
            match Conn::new(ep.bulk_opts) {
                Ok(mut conn) => {
                    crate::backup::run_restore(&mut conn, &job, &cancel, |p| {
                        let _ = tx.send(p);
                        wake.request_repaint();
                    });
                }
                Err(err) => {
                    let _ = tx.send(crate::backup::RestoreProgress::Fatal(err.to_string()));
                    wake.request_repaint();
                }
            }
        });
        Ok(rx)
    }

    pub fn list_schema_tables_async(
        &self,
        schema: String,
    ) -> Result<Receiver<Result<Vec<String>, Failure>>, String> {
        let ep = self
            .endpoint
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .ok_or_else(|| "Connection is not active.".to_owned())?;
        let wake = self.cancel_events.wake.clone();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _keep_tunnel = ep.tunnel;
            let res = (|| -> Result<Vec<String>, Failure> {
                let mut conn = Conn::new(ep.browse_opts)?;
                if ep.read_only {
                    enforce_read_only(&mut conn)?;
                }
                let tables: Vec<String> = conn.exec(
                    "SELECT TABLE_NAME FROM INFORMATION_SCHEMA.TABLES \
                     WHERE TABLE_SCHEMA = ? AND TABLE_TYPE = 'BASE TABLE' \
                     ORDER BY TABLE_NAME",
                    (&schema,),
                )?;
                Ok(tables)
            })();
            let _ = tx.send(res);
            wake.request_repaint();
        });
        Ok(rx)
    }

    pub fn start_global_search(
        &self,
        req: crate::data_tools::SearchRequest,
        cancel: Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<Receiver<crate::data_tools::SearchProgress>, String> {
        let ep = self
            .endpoint
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .ok_or_else(|| "Connection is not active.".to_owned())?;
        let wake = self.cancel_events.wake.clone();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _keep_tunnel = ep.tunnel;
            match Conn::new(ep.bulk_opts) {
                Ok(mut conn) => {
                    if let Err(err) = enforce_read_only(&mut conn) {
                        let _ = tx.send(crate::data_tools::SearchProgress::Error(err.message));
                        wake.request_repaint();
                        return;
                    }
                    crate::data_tools::run_global_search(&mut conn, &req, &cancel, |p| {
                        let _ = tx.send(p);
                        wake.request_repaint();
                    });
                }
                Err(err) => {
                    let _ = tx.send(crate::data_tools::SearchProgress::Error(err.to_string()));
                    wake.request_repaint();
                }
            }
        });
        Ok(rx)
    }

    pub fn start_data_transfer(
        source: &Workers,
        target: &Workers,
        job: crate::data_tools::TransferJob,
        cancel: Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<Receiver<crate::data_tools::TransferProgress>, String> {
        let src_ep = source
            .endpoint
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .ok_or_else(|| "Source connection is not active.".to_owned())?;
        let tgt_ep = target
            .endpoint
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .ok_or_else(|| "Target connection is not active.".to_owned())?;
        if tgt_ep.read_only {
            return Err(
                "Data transfer is blocked because the target connection is read-only.".into(),
            );
        }
        let wake = source.cancel_events.wake.clone();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _keep_src_tunnel = src_ep.tunnel;
            let _keep_tgt_tunnel = tgt_ep.tunnel;
            let mut src_conn = match Conn::new(src_ep.bulk_opts) {
                Ok(c) => c,
                Err(err) => {
                    let _ = tx.send(crate::data_tools::TransferProgress::Error(format!(
                        "Source connection failed: {err}"
                    )));
                    wake.request_repaint();
                    return;
                }
            };
            if src_ep.read_only
                && let Err(err) = enforce_read_only(&mut src_conn)
            {
                let _ = tx.send(crate::data_tools::TransferProgress::Error(err.message));
                wake.request_repaint();
                return;
            }
            let mut tgt_conn = match Conn::new(tgt_ep.bulk_opts) {
                Ok(c) => c,
                Err(err) => {
                    let _ = tx.send(crate::data_tools::TransferProgress::Error(format!(
                        "Target connection failed: {err}"
                    )));
                    wake.request_repaint();
                    return;
                }
            };
            crate::data_tools::run_data_transfer(
                &mut src_conn,
                &mut tgt_conn,
                &job,
                &cancel,
                |p| {
                    let _ = tx.send(p);
                    wake.request_repaint();
                },
            );
        });
        Ok(rx)
    }

    pub fn load_table_data_snapshot_async(
        &self,
        schema: String,
        table: String,
        row_limit: usize,
    ) -> Result<Receiver<Result<crate::data_tools::TableDataSnapshot, Failure>>, String> {
        let ep = self
            .endpoint
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .ok_or_else(|| "Connection is not active.".to_owned())?;
        let wake = self.cancel_events.wake.clone();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _keep_tunnel = ep.tunnel;
            let res = (|| -> Result<crate::data_tools::TableDataSnapshot, Failure> {
                let mut conn = Conn::new(ep.bulk_opts)?;
                if ep.read_only {
                    enforce_read_only(&mut conn)?;
                }
                crate::data_tools::load_table_data_snapshot(&mut conn, &schema, &table, row_limit)
            })();
            let _ = tx.send(res);
            wake.request_repaint();
        });
        Ok(rx)
    }

    pub fn load_table_structure_with_fk_samples_async(
        &self,
        schema: String,
        table: String,
    ) -> Result<Receiver<Result<TableStructureWithFkSamples, Failure>>, String> {
        let ep = self
            .endpoint
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .ok_or_else(|| "Connection is not active.".to_owned())?;
        let wake = self.cancel_events.wake.clone();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _keep_tunnel = ep.tunnel;
            let res = (|| {
                let mut conn = Conn::new(ep.browse_opts)?;
                if ep.read_only {
                    enforce_read_only(&mut conn)?;
                }
                let structure = load_table_structure(&mut conn, &schema, &table)?;
                let fks =
                    load_table_foreign_keys(&mut conn, &schema, Some(&table)).unwrap_or_default();
                let mut fk_samples = std::collections::HashMap::new();
                for fk in &fks {
                    if fk.columns.len() == 1 && fk.referenced_columns.len() == 1 {
                        let ref_sc = if fk.referenced_schema.is_empty() {
                            schema.as_str()
                        } else {
                            fk.referenced_schema.as_str()
                        };
                        let sql = format!(
                            "SELECT DISTINCT CAST({} AS CHAR) FROM {}.{} WHERE {} IS NOT NULL LIMIT 500",
                            identifier(&fk.referenced_columns[0]),
                            identifier(ref_sc),
                            identifier(&fk.referenced_table),
                            identifier(&fk.referenced_columns[0]),
                        );
                        if let Ok(vals) = conn.query::<String, _>(sql)
                            && !vals.is_empty()
                        {
                            fk_samples.insert(fk.columns[0].to_ascii_lowercase(), vals);
                        }
                    }
                }
                Ok((structure, fks, fk_samples))
            })();
            let _ = tx.send(res);
            wake.request_repaint();
        });
        Ok(rx)
    }

    pub fn start_mock_insert(
        &self,
        plan: crate::dev_tools::MockPlan,
        cancel: Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<Receiver<crate::dev_tools::MockProgress>, String> {
        let ep = self
            .endpoint
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .ok_or_else(|| "Connection is not active.".to_owned())?;
        if ep.read_only {
            return Err(
                "Mock data insert is blocked because this connection is in read-only mode.".into(),
            );
        }
        let wake = self.cancel_events.wake.clone();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _keep_tunnel = ep.tunnel;
            match Conn::new(ep.bulk_opts) {
                Ok(mut conn) => {
                    crate::dev_tools::run_mock_insert(&mut conn, &plan, &cancel, |p| {
                        let _ = tx.send(p);
                        wake.request_repaint();
                    });
                }
                Err(err) => {
                    let _ = tx.send(crate::dev_tools::MockProgress::Error(err.to_string()));
                    wake.request_repaint();
                }
            }
        });
        Ok(rx)
    }

    pub fn run_scheduled_task_async(
        &self,
        task: crate::scheduler::ScheduledTask,
        export_csv_bom: bool,
        export_csv_null_literal: bool,
    ) -> Result<Receiver<crate::scheduler::TaskRunLog>, String> {
        let ep = self
            .endpoint
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .ok_or_else(|| "Connection is not active.".to_owned())?;
        let wake = self.cancel_events.wake.clone();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _keep_tunnel = ep.tunnel;
            let started_unix = crate::scheduler::now_unix_secs();
            let started = Instant::now();
            let log = match task.kind {
                crate::scheduler::TaskActionKind::RunSql => {
                    if ep.read_only
                        && crate::sql::write_statement_risk(&task.sql)
                            != crate::sql::WriteRisk::ReadOnly
                    {
                        crate::scheduler::TaskRunLog {
                            started_unix,
                            elapsed_ms: started.elapsed().as_millis() as u64,
                            success: false,
                            summary: "Blocked on read-only connection".into(),
                            output_path: None,
                            error: Some("Write SQL is blocked on read-only connections.".into()),
                        }
                    } else {
                        match Conn::new(ep.query_opts) {
                            Ok(mut conn) => {
                                if ep.read_only
                                    && let Err(err) = enforce_read_only(&mut conn)
                                {
                                    crate::scheduler::TaskRunLog {
                                        started_unix,
                                        elapsed_ms: started.elapsed().as_millis() as u64,
                                        success: false,
                                        summary: "Failed to enforce read-only".into(),
                                        output_path: None,
                                        error: Some(err.display_text()),
                                    }
                                } else {
                                    if !task.schema.is_empty() {
                                        let _ = conn.query_drop(format!(
                                            "USE {};",
                                            identifier(&task.schema)
                                        ));
                                    }
                                    let report = execute(&mut conn, &task.sql, 2_000, false, None);
                                    if let Some(err) = report.failure {
                                        crate::scheduler::TaskRunLog {
                                            started_unix,
                                            elapsed_ms: started.elapsed().as_millis() as u64,
                                            success: false,
                                            summary: "SQL error".into(),
                                            output_path: None,
                                            error: Some(err.display_text()),
                                        }
                                    } else {
                                        let mut rows = 0usize;
                                        let mut affected = 0u64;
                                        for o in &report.outputs {
                                            match o {
                                                Output::Grid(g) => rows += g.total_rows,
                                                Output::Status { affected: a, .. } => {
                                                    affected += *a
                                                }
                                            }
                                        }
                                        crate::scheduler::TaskRunLog {
                                            started_unix,
                                            elapsed_ms: started.elapsed().as_millis() as u64,
                                            success: true,
                                            summary: format!(
                                                "{} statement(s) · {rows} rows · {affected} affected",
                                                report.outputs.len()
                                            ),
                                            output_path: None,
                                            error: None,
                                        }
                                    }
                                }
                            }
                            Err(err) => crate::scheduler::TaskRunLog {
                                started_unix,
                                elapsed_ms: started.elapsed().as_millis() as u64,
                                success: false,
                                summary: "Connection error".into(),
                                output_path: None,
                                error: Some(err.to_string()),
                            },
                        }
                    }
                }
                crate::scheduler::TaskActionKind::ExportQuery => {
                    let out_path =
                        task.build_output_path(started_unix, task.export_format.extension());
                    let dir_ok = out_path
                        .parent()
                        .map_or(Ok(()), fs::create_dir_all)
                        .map_err(|e| format!("Could not create output directory: {e}"));
                    match dir_ok {
                        Err(err) => crate::scheduler::TaskRunLog {
                            started_unix,
                            elapsed_ms: started.elapsed().as_millis() as u64,
                            success: false,
                            summary: "Output dir error".into(),
                            output_path: None,
                            error: Some(err),
                        },
                        Ok(()) => {
                            let cfg = ExportOptions {
                                format: task.export_format,
                                csv_bom: export_csv_bom,
                                csv_null_literal: export_csv_null_literal,
                                table_name: None,
                            };
                            let schema_ref =
                                (!task.schema.is_empty()).then_some(task.schema.as_str());
                            match run_stream_export(
                                ep.bulk_opts,
                                ep.read_only,
                                schema_ref,
                                &task.sql,
                                &out_path,
                                &cfg,
                            ) {
                                Ok(rows) => crate::scheduler::TaskRunLog {
                                    started_unix,
                                    elapsed_ms: started.elapsed().as_millis() as u64,
                                    success: true,
                                    summary: format!("Exported {rows} rows"),
                                    output_path: Some(out_path),
                                    error: None,
                                },
                                Err(err) => crate::scheduler::TaskRunLog {
                                    started_unix,
                                    elapsed_ms: started.elapsed().as_millis() as u64,
                                    success: false,
                                    summary: "Export failed".into(),
                                    output_path: None,
                                    error: Some(err),
                                },
                            }
                        }
                    }
                }
                crate::scheduler::TaskActionKind::BackupSchema => {
                    let out_path = task.build_output_path(started_unix, "sql");
                    let dir_ok = out_path
                        .parent()
                        .map_or(Ok(()), fs::create_dir_all)
                        .map_err(|e| format!("Could not create output directory: {e}"));
                    match dir_ok {
                        Err(err) => crate::scheduler::TaskRunLog {
                            started_unix,
                            elapsed_ms: started.elapsed().as_millis() as u64,
                            success: false,
                            summary: "Output dir error".into(),
                            output_path: None,
                            error: Some(err),
                        },
                        Ok(()) => match Conn::new(ep.bulk_opts) {
                            Ok(mut conn) => {
                                if ep.read_only {
                                    let _ = enforce_read_only(&mut conn);
                                }
                                let tables: Vec<String> = conn
                                    .exec(
                                        "SELECT TABLE_NAME FROM INFORMATION_SCHEMA.TABLES \
                                         WHERE TABLE_SCHEMA = ? AND TABLE_TYPE = 'BASE TABLE' \
                                         ORDER BY TABLE_NAME",
                                        (&task.schema,),
                                    )
                                    .unwrap_or_default();
                                let job = crate::backup::BackupJob {
                                    schema: task.schema.clone(),
                                    tables,
                                    include_views: true,
                                    include_routines: true,
                                    include_triggers: true,
                                    include_events: true,
                                    include_structure: task.backup_include_structure,
                                    include_data: task.backup_include_data,
                                    drop_if_exists: true,
                                    disable_fk_checks: true,
                                    batch_rows: 500,
                                    path: out_path.clone(),
                                };
                                let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
                                let mut outcome: Result<(usize, usize), String> = Ok((0, 0));
                                crate::backup::run_backup(&mut conn, &job, &cancel, |p| match p {
                                    crate::backup::BackupProgress::Done {
                                        objects, rows, ..
                                    } => outcome = Ok((objects, rows)),
                                    crate::backup::BackupProgress::Error(e) => outcome = Err(e),
                                    crate::backup::BackupProgress::Running { .. } => {}
                                });
                                match outcome {
                                    Ok((objs, rows)) => crate::scheduler::TaskRunLog {
                                        started_unix,
                                        elapsed_ms: started.elapsed().as_millis() as u64,
                                        success: true,
                                        summary: format!(
                                            "Backed up {objs} object(s) · {rows} rows"
                                        ),
                                        output_path: Some(out_path),
                                        error: None,
                                    },
                                    Err(err) => crate::scheduler::TaskRunLog {
                                        started_unix,
                                        elapsed_ms: started.elapsed().as_millis() as u64,
                                        success: false,
                                        summary: "Backup failed".into(),
                                        output_path: None,
                                        error: Some(err),
                                    },
                                }
                            }
                            Err(err) => crate::scheduler::TaskRunLog {
                                started_unix,
                                elapsed_ms: started.elapsed().as_millis() as u64,
                                success: false,
                                summary: "Connection error".into(),
                                output_path: None,
                                error: Some(err.to_string()),
                            },
                        },
                    }
                }
            };
            let _ = tx.send(log);
            wake.request_repaint();
        });
        Ok(rx)
    }

    pub fn run_explain_async(
        &self,
        sql: String,
        schema: Option<String>,
        analyze: bool,
    ) -> Result<Receiver<Result<crate::explain::ExplainPlan, Failure>>, String> {
        let ep = self
            .endpoint
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .ok_or_else(|| "Connection is not active.".to_owned())?;
        let wake = self.cancel_events.wake.clone();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _keep_tunnel = ep.tunnel;
            let res = (|| -> Result<crate::explain::ExplainPlan, Failure> {
                let mut conn = Conn::new(ep.query_opts)?;
                if ep.read_only {
                    enforce_read_only(&mut conn)?;
                }
                if let Some(db) = schema.as_deref().filter(|s| !s.is_empty()) {
                    conn.query_drop(format!("USE {};", identifier(db)))?;
                }
                let trimmed = sql.trim().trim_end_matches(';');
                if analyze {
                    let text: Option<String> =
                        conn.query_first(format!("EXPLAIN ANALYZE {trimmed}"))?;
                    let body = text.ok_or_else(|| {
                        Failure::local("MySQL returned no EXPLAIN ANALYZE output.", false)
                    })?;
                    crate::explain::ExplainPlan::parse_analyze_tree(&body)
                        .map_err(|e| Failure::local(e, false))
                } else {
                    let json: Option<String> =
                        conn.query_first(format!("EXPLAIN FORMAT=JSON {trimmed}"))?;
                    let body = json.ok_or_else(|| {
                        Failure::local("MySQL returned no EXPLAIN JSON output.", false)
                    })?;
                    crate::explain::ExplainPlan::parse_json(&body)
                        .map_err(|e| Failure::local(e, false))
                }
            })();
            let _ = tx.send(res);
            wake.request_repaint();
        });
        Ok(rx)
    }

    /// Executes a user-approved read-only SQL probe for the AI assistant on a dedicated
    /// `SET SESSION TRANSACTION READ ONLY` connection, capped to 20 rows and 6 KiB output.
    pub fn run_read_only_probe_async(
        &self,
        sql: String,
        schema: Option<String>,
    ) -> Result<Receiver<Result<String, Failure>>, String> {
        if crate::sql::write_statement_risk(&sql) != crate::sql::WriteRisk::ReadOnly {
            return Err("AI probe rejected: only read-only statements are allowed.".into());
        }
        let ep = self
            .endpoint
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .ok_or_else(|| "Connection is not active.".to_owned())?;
        let wake = self.cancel_events.wake.clone();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _keep_tunnel = ep.tunnel;
            let res = (|| -> Result<String, Failure> {
                let mut conn = Conn::new(ep.browse_opts)?;
                enforce_read_only(&mut conn)?;
                if let Some(db) = schema.as_deref().filter(|s| !s.is_empty()) {
                    conn.query_drop(format!("USE {};", identifier(db)))?;
                }
                let report = execute(&mut conn, &sql, 20, false, None);
                if let Some(failure) = report.failure {
                    return Err(failure);
                }
                let mut out = String::new();
                for output in &report.outputs {
                    if let Output::Grid(grid) = output {
                        out.push_str(&grid.columns.join(" | "));
                        out.push('\n');
                        out.push_str(
                            &grid
                                .columns
                                .iter()
                                .map(|_| "---")
                                .collect::<Vec<_>>()
                                .join(" | "),
                        );
                        out.push('\n');
                        for row in grid.rows.iter().take(20) {
                            let line = row
                                .iter()
                                .map(|c| {
                                    let t = c.text().replace(['\r', '\n'], " ");
                                    if t.chars().count() > 160 {
                                        format!("{}…", t.chars().take(160).collect::<String>())
                                    } else {
                                        t
                                    }
                                })
                                .collect::<Vec<_>>()
                                .join(" | ");
                            out.push_str(&line);
                            out.push('\n');
                            if out.len() >= 6000 {
                                out.push_str("... [truncated]\n");
                                break;
                            }
                        }
                    }
                }
                if out.is_empty() {
                    out.push_str("(0 rows returned)");
                }
                Ok(out)
            })();
            let _ = tx.send(res);
            wake.request_repaint();
        });
        Ok(rx)
    }

    /// Spawns a dedicated independent MySQL query connection for a single query tab
    /// so long-running queries or transactions do not block other tabs on the same server.
    pub fn spawn_dedicated_session(&self) -> Result<DedicatedSession, String> {
        let ep = self
            .endpoint
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .ok_or_else(|| "Connection is not active.".to_owned())?;
        let (query_tx, jobs) = mpsc::channel::<QueryJob>();
        let (ev_tx, ev_rx) = mpsc::channel::<Event>();
        let sink = Events {
            sender: ev_tx,
            wake: self.cancel_events.wake.clone(),
        };
        thread::spawn(move || {
            let tunnel = ep.tunnel.clone();
            let (mut conn, mut _session_info) = match connect(
                ep.query_opts.clone(),
                ep.read_only,
                ep.tls_tunnel_downgraded,
            ) {
                Ok(pair) => pair,
                Err(err) => {
                    sink.send(Event::Connected(Err(err)));
                    return;
                }
            };
            sink.send(Event::Connected(Ok(_session_info.clone())));
            let mut active_schema: Option<String> = None;
            let mut in_tx = false;
            let mut autocommit = true;
            let mut last_used = Instant::now();
            let mut applied_max_exec: Option<u64> = None;
            let mut max_exec_supported = true;
            let keepalive_interval = (ep.keepalive_secs > 0)
                .then(|| Duration::from_secs(u64::from(ep.keepalive_secs.max(5))));

            loop {
                let job = match keepalive_interval {
                    Some(interval) => match jobs.recv_timeout(interval) {
                        Ok(job) => job,
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            if !in_tx && last_used.elapsed() >= interval {
                                if conn.ping().is_ok() {
                                    last_used = Instant::now();
                                } else if ep.auto_reconnect
                                    && tunnel.as_ref().is_none_or(|t| t.is_alive())
                                {
                                    if let Ok((mut new_conn, new_info)) = connect(
                                        ep.query_opts.clone(),
                                        ep.read_only,
                                        ep.tls_tunnel_downgraded,
                                    ) {
                                        if let Some(schema) = &active_schema {
                                            let _ = new_conn
                                                .query_drop(format!("USE {}", identifier(schema)));
                                        }
                                        conn = new_conn;
                                        _session_info = new_info.clone();
                                        in_tx = false;
                                        autocommit = true;
                                        applied_max_exec = None;
                                        max_exec_supported = true;
                                        last_used = Instant::now();
                                        sink.send(Event::Reconnected(new_info));
                                    } else {
                                        last_used = Instant::now();
                                    }
                                }
                            }
                            continue;
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    },
                    None => match jobs.recv() {
                        Ok(job) => job,
                        Err(_) => break,
                    },
                };
                if !in_tx
                    && last_used.elapsed() > Duration::from_secs(25)
                    && conn.ping().is_err()
                    && ep.auto_reconnect
                    && tunnel.as_ref().is_none_or(|t| t.is_alive())
                    && let Ok((mut new_conn, new_info)) = connect(
                        ep.query_opts.clone(),
                        ep.read_only,
                        ep.tls_tunnel_downgraded,
                    )
                {
                    if let Some(schema) = &active_schema {
                        let _ = new_conn.query_drop(format!("USE {}", identifier(schema)));
                    }
                    conn = new_conn;
                    _session_info = new_info.clone();
                    in_tx = false;
                    autocommit = true;
                    applied_max_exec = None;
                    max_exec_supported = true;
                    sink.send(Event::Reconnected(new_info));
                }
                match job {
                    QueryJob::UseSchema { schema, notify } => {
                        let res = conn
                            .query_drop(format!("USE {};", identifier(&schema)))
                            .map_err(Failure::from);
                        if res.is_ok() {
                            active_schema = Some(schema.clone());
                        }
                        last_used = Instant::now();
                        sink.send(Event::SchemaChanged {
                            schema,
                            notify,
                            result: res,
                        });
                    }
                    QueryJob::CountRows { tab, sql, schema } => {
                        if let Some(target) = &schema
                            && active_schema.as_deref() != Some(target.as_str())
                            && conn
                                .query_drop(format!("USE {};", identifier(target)))
                                .is_ok()
                        {
                            active_schema = Some(target.clone());
                        }
                        let result = match crate::sql::count_query_sql(&sql) {
                            Some(count_sql) => conn
                                .query_first::<u64, _>(count_sql)
                                .map(|n| n.unwrap_or(0))
                                .map_err(Failure::from),
                            None => Err(Failure::local(
                                "Cannot count rows for this statement.",
                                false,
                            )),
                        };
                        last_used = Instant::now();
                        sink.send(Event::RowCounted { tab, result });
                    }
                    QueryJob::Execute(run) => {
                        if let Some(target) = &run.schema
                            && active_schema.as_deref() != Some(target.as_str())
                            && conn
                                .query_drop(format!("USE {};", identifier(target)))
                                .is_ok()
                        {
                            active_schema = Some(target.clone());
                        }
                        let desired_timeout_ms =
                            run.max_execution_time_ms.or(ep.default_timeout_ms);
                        apply_max_execution_time(
                            &mut conn,
                            desired_timeout_ms,
                            &mut applied_max_exec,
                            &mut max_exec_supported,
                        );
                        let mut report = execute(
                            &mut conn,
                            &run.sql,
                            run.row_limit,
                            run.auto_limit,
                            run.server_page,
                        );
                        last_used = Instant::now();
                        report.no_backslash_escapes = conn.no_backslash_escape();
                        let tx_hint = crate::sql::transaction_change(&run.sql);
                        if in_tx
                            || !autocommit
                            || tx_hint.is_some()
                            || report.failure.is_some()
                            || run.sql.contains(';')
                        {
                            if let Some((srv_tx, srv_ac)) = query_server_tx_state(&mut conn) {
                                in_tx = srv_tx;
                                autocommit = srv_ac;
                                report.in_transaction = Some(srv_tx);
                            }
                        } else {
                            report.in_transaction = Some(false);
                        }
                        sink.send(Event::Executed {
                            tab: run.tab,
                            report,
                        });
                    }
                    QueryJob::ApplyTableEdits { tab, .. } => {
                        sink.send(Event::Executed {
                            tab,
                            report: RunReport {
                                outputs: Vec::new(),
                                failure: Some(Failure::local(
                                    "Table edits must run on the primary table session.",
                                    false,
                                )),
                                elapsed: Duration::ZERO,
                                omitted_sets: 0,
                                server_page: None,
                                in_transaction: Some(in_tx),
                                no_backslash_escapes: conn.no_backslash_escape(),
                            },
                        });
                    }
                }
            }
        });
        Ok(DedicatedSession {
            query: query_tx,
            events: ev_rx,
            info: None,
            running: false,
            in_transaction: false,
            no_backslash_escapes: false,
        })
    }
}

fn load_table_foreign_keys(
    conn: &mut Conn,
    schema: &str,
    table: Option<&str>,
) -> Result<Vec<TableForeignKeyDef>, Failure> {
    type RawFkRow = (
        String,
        String,
        String,
        String,
        String,
        String,
        String,
        String,
    );
    let rows: Vec<RawFkRow> = if let Some(tbl) = table {
        conn.exec(
            "SELECT k.CONSTRAINT_NAME, k.TABLE_NAME, k.COLUMN_NAME, \
                    k.REFERENCED_TABLE_SCHEMA, k.REFERENCED_TABLE_NAME, k.REFERENCED_COLUMN_NAME, \
                    COALESCE(r.DELETE_RULE, 'RESTRICT'), COALESCE(r.UPDATE_RULE, 'RESTRICT') \
             FROM INFORMATION_SCHEMA.KEY_COLUMN_USAGE k \
             LEFT JOIN INFORMATION_SCHEMA.REFERENTIAL_CONSTRAINTS r \
               ON r.CONSTRAINT_SCHEMA = k.TABLE_SCHEMA \
              AND r.TABLE_NAME = k.TABLE_NAME \
              AND r.CONSTRAINT_NAME = k.CONSTRAINT_NAME \
             WHERE k.TABLE_SCHEMA = ? AND k.TABLE_NAME = ? AND k.REFERENCED_TABLE_NAME IS NOT NULL \
             ORDER BY k.TABLE_NAME, k.CONSTRAINT_NAME, k.ORDINAL_POSITION",
            (schema, tbl),
        )?
    } else {
        conn.exec(
            "SELECT k.CONSTRAINT_NAME, k.TABLE_NAME, k.COLUMN_NAME, \
                    k.REFERENCED_TABLE_SCHEMA, k.REFERENCED_TABLE_NAME, k.REFERENCED_COLUMN_NAME, \
                    COALESCE(r.DELETE_RULE, 'RESTRICT'), COALESCE(r.UPDATE_RULE, 'RESTRICT') \
             FROM INFORMATION_SCHEMA.KEY_COLUMN_USAGE k \
             LEFT JOIN INFORMATION_SCHEMA.REFERENTIAL_CONSTRAINTS r \
               ON r.CONSTRAINT_SCHEMA = k.TABLE_SCHEMA \
              AND r.TABLE_NAME = k.TABLE_NAME \
              AND r.CONSTRAINT_NAME = k.CONSTRAINT_NAME \
             WHERE k.TABLE_SCHEMA = ? AND k.REFERENCED_TABLE_NAME IS NOT NULL \
             ORDER BY k.TABLE_NAME, k.CONSTRAINT_NAME, k.ORDINAL_POSITION",
            (schema,),
        )?
    };
    let mut out: Vec<TableForeignKeyDef> = Vec::new();
    for (name, tbl, col, ref_schema, ref_tbl, ref_col, on_del, on_upd) in rows {
        if let Some(last) = out.last_mut().filter(|f| f.table == tbl && f.name == name) {
            last.columns.push(col);
            last.referenced_columns.push(ref_col);
        } else {
            out.push(TableForeignKeyDef {
                name,
                table: tbl,
                columns: vec![col],
                referenced_schema: ref_schema,
                referenced_table: ref_tbl,
                referenced_columns: vec![ref_col],
                on_delete: on_del,
                on_update: on_upd,
            });
        }
    }
    Ok(out)
}

fn load_schema_er_data(conn: &mut Conn, schema: &str) -> Result<SchemaErData, Failure> {
    type RawColRow = (String, String, String, String, String);
    let rows: Vec<RawColRow> = conn.exec(
        "SELECT c.TABLE_NAME, c.COLUMN_NAME, COALESCE(c.COLUMN_TYPE, ''), \
                COALESCE(c.COLUMN_COMMENT, ''), COALESCE(c.COLUMN_KEY, '') \
         FROM INFORMATION_SCHEMA.COLUMNS c \
         JOIN INFORMATION_SCHEMA.TABLES t \
           ON t.TABLE_SCHEMA = c.TABLE_SCHEMA AND t.TABLE_NAME = c.TABLE_NAME \
         WHERE c.TABLE_SCHEMA = ? AND t.TABLE_TYPE = 'BASE TABLE' \
         ORDER BY c.TABLE_NAME, c.ORDINAL_POSITION",
        (schema,),
    )?;
    let mut tables: Vec<ErTableInfo> = Vec::new();
    for (tbl, col, ty, comment, key) in rows {
        let info = ColumnInfo {
            name: col,
            column_type: ty,
            comment,
            is_primary_key: key == "PRI",
        };
        if let Some(last) = tables.last_mut().filter(|t| t.name == tbl) {
            last.columns.push(info);
        } else {
            tables.push(ErTableInfo {
                name: tbl,
                columns: vec![info],
            });
        }
    }
    let foreign_keys = load_table_foreign_keys(conn, schema, None)?;
    Ok(SchemaErData {
        schema: schema.to_owned(),
        tables,
        foreign_keys,
    })
}

fn load_schema_snapshot(
    conn: &mut Conn,
    schema: &str,
) -> Result<crate::schema_diff::SchemaSnapshot, Failure> {
    let table_names: Vec<String> = conn.exec(
        "SELECT TABLE_NAME FROM INFORMATION_SCHEMA.TABLES \
         WHERE TABLE_SCHEMA = ? AND TABLE_TYPE = 'BASE TABLE' ORDER BY TABLE_NAME",
        (schema,),
    )?;
    let all_fks = load_table_foreign_keys(conn, schema, None).unwrap_or_default();
    let mut tables = Vec::with_capacity(table_names.len());
    let schema_id = identifier(schema);
    for tname in table_names {
        let structure = load_table_structure(conn, schema, &tname)?;
        let fks: Vec<TableForeignKeyDef> = all_fks
            .iter()
            .filter(|f| f.table.eq_ignore_ascii_case(&tname))
            .cloned()
            .collect();
        let create_sql: String = conn
            .query_first::<(String, String), _>(format!(
                "SHOW CREATE TABLE {schema_id}.{}",
                identifier(&tname)
            ))
            .ok()
            .flatten()
            .map(|(_, ddl)| ddl)
            .unwrap_or_default();
        tables.push(crate::schema_diff::TableSnapshot {
            structure,
            foreign_keys: fks,
            create_sql,
        });
    }

    let mut objects = Vec::new();
    let views: Vec<String> = conn
        .exec(
            "SELECT TABLE_NAME FROM INFORMATION_SCHEMA.VIEWS WHERE TABLE_SCHEMA = ? ORDER BY TABLE_NAME",
            (schema,),
        )
        .unwrap_or_default();
    for v in views {
        if let Ok(Some(row)) = conn.query_first::<mysql::Row, _>(format!(
            "SHOW CREATE VIEW {schema_id}.{}",
            identifier(&v)
        )) && let Some(ddl) = row.get::<String, _>(1)
        {
            objects.push(crate::schema_diff::ObjectDdl {
                kind: ObjectKind::View,
                name: v,
                create_sql: ddl,
            });
        }
    }
    let routines: Vec<(String, String)> = conn
        .exec(
            "SELECT ROUTINE_TYPE, ROUTINE_NAME FROM INFORMATION_SCHEMA.ROUTINES WHERE ROUTINE_SCHEMA = ? ORDER BY ROUTINE_TYPE, ROUTINE_NAME",
            (schema,),
        )
        .unwrap_or_default();
    for (rtype, rname) in routines {
        let kind = if rtype.eq_ignore_ascii_case("FUNCTION") {
            ObjectKind::Function
        } else {
            ObjectKind::Procedure
        };
        if let Ok(Some(row)) = conn.query_first::<mysql::Row, _>(format!(
            "SHOW CREATE {} {schema_id}.{}",
            kind.keyword(),
            identifier(&rname)
        )) && let Some(ddl) = row.get::<String, _>(2)
        {
            objects.push(crate::schema_diff::ObjectDdl {
                kind,
                name: rname,
                create_sql: ddl,
            });
        }
    }
    let triggers: Vec<String> = conn
        .exec(
            "SELECT TRIGGER_NAME FROM INFORMATION_SCHEMA.TRIGGERS WHERE TRIGGER_SCHEMA = ? ORDER BY TRIGGER_NAME",
            (schema,),
        )
        .unwrap_or_default();
    for tr in triggers {
        if let Ok(Some(row)) = conn.query_first::<mysql::Row, _>(format!(
            "SHOW CREATE TRIGGER {schema_id}.{}",
            identifier(&tr)
        )) && let Some(ddl) = row.get::<String, _>(2)
        {
            objects.push(crate::schema_diff::ObjectDdl {
                kind: ObjectKind::Trigger,
                name: tr,
                create_sql: ddl,
            });
        }
    }
    let events: Vec<String> = conn
        .exec(
            "SELECT EVENT_NAME FROM INFORMATION_SCHEMA.EVENTS WHERE EVENT_SCHEMA = ? ORDER BY EVENT_NAME",
            (schema,),
        )
        .unwrap_or_default();
    for ev in events {
        if let Ok(Some(row)) = conn.query_first::<mysql::Row, _>(format!(
            "SHOW CREATE EVENT {schema_id}.{}",
            identifier(&ev)
        )) && let Some(ddl) = row.get::<String, _>(3)
        {
            objects.push(crate::schema_diff::ObjectDdl {
                kind: ObjectKind::Event,
                name: ev,
                create_sql: ddl,
            });
        }
    }

    Ok(crate::schema_diff::SchemaSnapshot {
        schema: schema.to_owned(),
        tables,
        objects,
    })
}

#[cfg(test)]
pub fn test_connection(profile: &Profile, password: String) -> Result<SessionInfo, Failure> {
    test_connection_with_ssh_secret(profile, password, None)
}

pub fn test_connection_with_ssh_secret(
    profile: &Profile,
    password: String,
    ssh_secret: Option<String>,
) -> Result<SessionInfo, Failure> {
    let tunnel = match profile.ssh.as_ref().filter(|s| s.enabled) {
        Some(cfg) => {
            let open_res = match ssh_secret.as_deref().filter(|s| !s.is_empty()) {
                Some(sec) => {
                    ssh::Tunnel::open_with_secret(cfg, &profile.host, profile.port, Some(sec))
                }
                None => ssh::Tunnel::open(cfg, &profile.host, profile.port),
            };
            Some(open_res.map_err(|message| Failure::local(message, true))?)
        }
        None => None,
    };
    let local_port = tunnel.as_ref().map(|t| t.local_port);
    let tls_tunnel_downgraded =
        local_port.is_some() && profile.tls_mode() == TlsMode::VerifyIdentity;
    connect(
        options(
            profile,
            password,
            true,
            Some(Duration::from_secs(10)),
            local_port,
        ),
        profile.read_only,
        tls_tunnel_downgraded,
    )
    .map(|(_, info)| info)
}

fn options(
    profile: &Profile,
    password: String,
    default_db: bool,
    timeout: Option<Duration>,
    tunnel_port: Option<u16>,
) -> Opts {
    let database = (default_db && !profile.database.is_empty()).then(|| profile.database.clone());
    // Over an SSH tunnel the TCP peer is 127.0.0.1, which will not match the remote server's SAN.
    // Downgrade VerifyIdentity to CA-chain validation so tunnels remain encrypted and CA-verified.
    let effective_tls = if tunnel_port.is_some() && profile.tls_mode() == TlsMode::VerifyIdentity {
        TlsMode::VerifyCa
    } else {
        profile.tls_mode()
    };
    let tls = match effective_tls {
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
    let (host, port) = match tunnel_port {
        Some(local_port) => ("127.0.0.1".to_owned(), local_port),
        None => (profile.host.clone(), profile.port),
    };
    OptsBuilder::default()
        .ip_or_hostname(Some(host))
        .tcp_port(port)
        .user(Some(profile.user.clone()))
        .pass(Some(password))
        .db_name(database)
        .ssl_opts(tls)
        .prefer_socket(false)
        .tcp_connect_timeout(Some(Duration::from_secs(6)))
        .read_timeout(timeout)
        .write_timeout(Some(Duration::from_secs(15)))
        .connect_attrs(Some(attrs))
        .local_infile_handler(Some(LocalInfileHandler::new(|_, _| {
            Err(io::Error::other("LOAD DATA LOCAL INFILE is disabled"))
        })))
        .into()
}

fn connect(
    opts: Opts,
    read_only: bool,
    tls_tunnel_downgraded: bool,
) -> Result<(Conn, SessionInfo), Failure> {
    let token = opts
        .get_connect_attrs()
        .and_then(|attrs| attrs.get(SESSION_ATTRIBUTE))
        .cloned();
    let mut conn = Conn::new(opts)?;
    if read_only {
        enforce_read_only(&mut conn)?;
    }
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
        tls_tunnel_downgraded,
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

fn open_catalog_conn(opts: &Opts, read_only: bool) -> Result<Conn, Failure> {
    let mut conn = Conn::new(opts.clone())?;
    if read_only {
        enforce_read_only(&mut conn)?;
    }
    Ok(conn)
}

fn with_catalog<T>(
    catalog: &mut Option<Conn>,
    opts: &Opts,
    read_only: bool,
    job: impl Fn(&mut Conn) -> Result<T, Failure>,
) -> Result<T, Failure> {
    if let Some(conn) = catalog {
        let result = job(conn);
        if !result.as_ref().is_err_and(|error| error.disconnected) {
            return result;
        }
        *catalog = None;
    }
    let mut conn = open_catalog_conn(opts, read_only)?;
    let result = job(&mut conn);
    if !result.as_ref().is_err_and(|error| error.disconnected) {
        *catalog = Some(conn);
    }
    result
}

/// Executes a write/DCL job on the catalog connection without blindly replaying it
/// if the server disconnects mid-flight after potentially committing the statement.
fn with_catalog_no_retry<T>(
    catalog: &mut Option<Conn>,
    opts: &Opts,
    read_only: bool,
    job: impl FnOnce(&mut Conn) -> Result<T, Failure>,
) -> Result<T, Failure> {
    let conn = if let Some(existing) = catalog.as_mut() {
        if existing.ping().is_err() {
            *catalog = Some(open_catalog_conn(opts, read_only)?);
            catalog.as_mut().unwrap()
        } else {
            existing
        }
    } else {
        *catalog = Some(open_catalog_conn(opts, read_only)?);
        catalog.as_mut().unwrap()
    };
    let result = job(conn);
    if result.as_ref().is_err_and(|error| error.disconnected) {
        *catalog = None;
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
    if result.is_empty() && lookup.schema.is_some() && lookup.fallback_all_schemas {
        for &kind in kinds {
            result.extend(catalog_objects(conn, None, Some(&lookup.name), kind)?);
        }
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

fn escape_like_bang(needle: &str) -> String {
    let mut out = String::with_capacity(needle.len() + 4);
    for ch in needle.chars() {
        if matches!(ch, '!' | '%' | '_') {
            out.push('!');
        }
        out.push(ch);
    }
    out
}

fn search_catalog_objects(
    conn: &mut Conn,
    query: &str,
    include_system: bool,
) -> Result<Vec<SchemaObject>, Failure> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let pattern = format!("%{}%", escape_like_bang(&trimmed.to_lowercase()));
    let sys_clause = |col: &str| -> String {
        if include_system {
            String::new()
        } else {
            format!(
                " AND {col} NOT IN ('information_schema', 'mysql', 'performance_schema', 'sys')"
            )
        }
    };

    let mut found = Vec::new();
    let mut any_ok = false;
    let mut first_err: Option<Failure> = None;

    let tables_sql = format!(
        "SELECT TABLE_SCHEMA, TABLE_NAME, TABLE_TYPE \
         FROM INFORMATION_SCHEMA.TABLES \
         WHERE LOWER(TABLE_NAME) LIKE ? ESCAPE '!'{sys} \
         ORDER BY TABLE_SCHEMA, TABLE_NAME LIMIT 500",
        sys = sys_clause("TABLE_SCHEMA")
    );
    match conn.exec_map(
        tables_sql,
        (&pattern,),
        |(schema, name, table_type): (String, String, String)| {
            let kind = if table_type.eq_ignore_ascii_case("VIEW")
                || table_type.eq_ignore_ascii_case("SYSTEM VIEW")
            {
                ObjectKind::View
            } else {
                ObjectKind::Table
            };
            SchemaObject { schema, name, kind }
        },
    ) {
        Ok(rows) => {
            any_ok = true;
            found.extend(rows);
        }
        Err(err) => first_err = Some(Failure::from(err)),
    }

    let routines_sql = format!(
        "SELECT ROUTINE_SCHEMA, ROUTINE_NAME, ROUTINE_TYPE \
         FROM INFORMATION_SCHEMA.ROUTINES \
         WHERE LOWER(ROUTINE_NAME) LIKE ? ESCAPE '!'{sys} \
         ORDER BY ROUTINE_SCHEMA, ROUTINE_NAME LIMIT 500",
        sys = sys_clause("ROUTINE_SCHEMA")
    );
    match conn.exec_map(
        routines_sql,
        (&pattern,),
        |(schema, name, routine_type): (String, String, String)| {
            let kind = if routine_type.eq_ignore_ascii_case("FUNCTION") {
                ObjectKind::Function
            } else {
                ObjectKind::Procedure
            };
            SchemaObject { schema, name, kind }
        },
    ) {
        Ok(rows) => {
            any_ok = true;
            found.extend(rows);
        }
        Err(err) => {
            if first_err.is_none() {
                first_err = Some(Failure::from(err));
            }
        }
    }

    let triggers_sql = format!(
        "SELECT TRIGGER_SCHEMA, TRIGGER_NAME \
         FROM INFORMATION_SCHEMA.TRIGGERS \
         WHERE LOWER(TRIGGER_NAME) LIKE ? ESCAPE '!'{sys} \
         ORDER BY TRIGGER_SCHEMA, TRIGGER_NAME LIMIT 300",
        sys = sys_clause("TRIGGER_SCHEMA")
    );
    match conn.exec_map(
        triggers_sql,
        (&pattern,),
        |(schema, name): (String, String)| SchemaObject {
            schema,
            name,
            kind: ObjectKind::Trigger,
        },
    ) {
        Ok(rows) => {
            any_ok = true;
            found.extend(rows);
        }
        Err(err) => {
            if first_err.is_none() {
                first_err = Some(Failure::from(err));
            }
        }
    }

    let events_sql = format!(
        "SELECT EVENT_SCHEMA, EVENT_NAME \
         FROM INFORMATION_SCHEMA.EVENTS \
         WHERE LOWER(EVENT_NAME) LIKE ? ESCAPE '!'{sys} \
         ORDER BY EVENT_SCHEMA, EVENT_NAME LIMIT 300",
        sys = sys_clause("EVENT_SCHEMA")
    );
    match conn.exec_map(
        events_sql,
        (&pattern,),
        |(schema, name): (String, String)| SchemaObject {
            schema,
            name,
            kind: ObjectKind::Event,
        },
    ) {
        Ok(rows) => {
            any_ok = true;
            found.extend(rows);
        }
        Err(err) => {
            if first_err.is_none() {
                first_err = Some(Failure::from(err));
            }
        }
    }

    if !any_ok && let Some(err) = first_err {
        return Err(err);
    }
    Ok(found)
}

fn sql_quote(value: &str) -> String {
    format!("'{}'", value.replace('\\', "\\\\").replace('\'', "''"))
}

fn load_schema_meta(conn: &mut Conn, schema: &str) -> Result<SchemaMeta, Failure> {
    let row: Option<(String, String)> = conn.exec_first(
        "SELECT COALESCE(DEFAULT_CHARACTER_SET_NAME, 'utf8mb4'), COALESCE(DEFAULT_COLLATION_NAME, 'utf8mb4_general_ci') \
         FROM INFORMATION_SCHEMA.SCHEMATA WHERE SCHEMA_NAME = ?",
        (schema,),
    )?;
    let (charset, collation) =
        row.unwrap_or_else(|| ("utf8mb4".into(), "utf8mb4_general_ci".into()));
    Ok(SchemaMeta {
        name: schema.to_owned(),
        charset,
        collation,
    })
}

fn load_table_structure(
    conn: &mut Conn,
    schema: &str,
    table: &str,
) -> Result<TableStructure, Failure> {
    let meta: Option<(String, String, String)> = conn.exec_first(
        "SELECT COALESCE(ENGINE, 'InnoDB'), COALESCE(TABLE_COLLATION, ''), COALESCE(TABLE_COMMENT, '') \
         FROM INFORMATION_SCHEMA.TABLES WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ?",
        (schema, table),
    )?;
    let (engine, collation, comment) =
        meta.unwrap_or_else(|| ("InnoDB".into(), String::new(), String::new()));

    let columns: Vec<TableColumnDef> = match conn.exec_map(
        "SELECT COLUMN_NAME, COALESCE(COLUMN_TYPE, ''), IS_NULLABLE, COLUMN_DEFAULT, \
         COALESCE(EXTRA, ''), COALESCE(COLUMN_COMMENT, ''), \
         COALESCE(CHARACTER_SET_NAME, ''), COALESCE(COLLATION_NAME, ''), \
         COALESCE(GENERATION_EXPRESSION, '') \
         FROM INFORMATION_SCHEMA.COLUMNS \
         WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? \
         ORDER BY ORDINAL_POSITION",
        (schema, table),
        |(
            name,
            column_type,
            is_nullable,
            default_value,
            extra,
            comment,
            charset,
            collation,
            generation_expression,
        ): (
            String,
            String,
            String,
            Option<String>,
            String,
            String,
            String,
            String,
            String,
        )| {
            TableColumnDef {
                name,
                column_type,
                nullable: is_nullable.eq_ignore_ascii_case("YES"),
                default_value,
                extra,
                comment,
                charset,
                collation,
                generation_expression,
            }
        },
    ) {
        Ok(cols) => cols,
        // Fallback for older MySQL 5.6 servers without GENERATION_EXPRESSION.
        Err(_) => conn.exec_map(
            "SELECT COLUMN_NAME, COALESCE(COLUMN_TYPE, ''), IS_NULLABLE, COLUMN_DEFAULT, \
             COALESCE(EXTRA, ''), COALESCE(COLUMN_COMMENT, ''), \
             COALESCE(CHARACTER_SET_NAME, ''), COALESCE(COLLATION_NAME, '') \
             FROM INFORMATION_SCHEMA.COLUMNS \
             WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? \
             ORDER BY ORDINAL_POSITION",
            (schema, table),
            |(
                name,
                column_type,
                is_nullable,
                default_value,
                extra,
                comment,
                charset,
                collation,
            ): (
                String,
                String,
                String,
                Option<String>,
                String,
                String,
                String,
                String,
            )| {
                TableColumnDef {
                    name,
                    column_type,
                    nullable: is_nullable.eq_ignore_ascii_case("YES"),
                    default_value,
                    extra,
                    comment,
                    charset,
                    collation,
                    generation_expression: String::new(),
                }
            },
        )?,
    };

    type RawIndexRow = (String, i64, Option<String>, Option<u32>, String);
    let raw_indexes: Vec<RawIndexRow> = conn.exec(
        "SELECT INDEX_NAME, NON_UNIQUE, COLUMN_NAME, SUB_PART, COALESCE(INDEX_TYPE, '') \
         FROM INFORMATION_SCHEMA.STATISTICS \
         WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? \
         ORDER BY INDEX_NAME, SEQ_IN_INDEX",
        (schema, table),
    )?;
    let mut indexes: Vec<TableIndexDef> = Vec::new();
    for (idx_name, non_unique, col_name, sub_part, index_type) in raw_indexes {
        let is_expr = col_name.is_none();
        let display_col = col_name.unwrap_or_else(|| "<expression>".into());
        if let Some(last) = indexes.last_mut().filter(|i| i.name == idx_name) {
            last.columns.push(display_col);
            last.sub_parts.push(sub_part);
            last.has_expression |= is_expr;
        } else {
            indexes.push(TableIndexDef {
                name: idx_name,
                unique: non_unique == 0,
                columns: vec![display_col],
                sub_parts: vec![sub_part],
                index_type,
                has_expression: is_expr,
            });
        }
    }

    Ok(TableStructure {
        schema: schema.to_owned(),
        name: table.to_owned(),
        engine,
        collation,
        comment,
        columns,
        indexes,
    })
}

fn inspect(
    conn: &mut Conn,
    object: &SchemaObject,
    kind: Inspection,
    data: &DataQuery,
) -> Result<Grid, Failure> {
    let name = object.qualified();
    let schema_q = sql_quote(&object.schema);
    let table_q = sql_quote(&object.name);
    let preview_limit = data.limit.max(1);
    let sql = match kind {
        Inspection::Columns => format!("SHOW FULL COLUMNS FROM {name}"),
        Inspection::Indexes => format!("SHOW INDEX FROM {name}"),
        Inspection::ForeignKeys => format!(
            "SELECT CONSTRAINT_NAME, COLUMN_NAME, REFERENCED_TABLE_SCHEMA, REFERENCED_TABLE_NAME, REFERENCED_COLUMN_NAME \
             FROM INFORMATION_SCHEMA.KEY_COLUMN_USAGE \
             WHERE TABLE_SCHEMA = {schema_q} AND TABLE_NAME = {table_q} AND REFERENCED_TABLE_NAME IS NOT NULL \
             ORDER BY CONSTRAINT_NAME, ORDINAL_POSITION"
        ),
        Inspection::Triggers => format!(
            "SELECT TRIGGER_NAME, ACTION_TIMING, EVENT_MANIPULATION, ACTION_STATEMENT, CREATED \
             FROM INFORMATION_SCHEMA.TRIGGERS \
             WHERE EVENT_OBJECT_SCHEMA = {schema_q} AND EVENT_OBJECT_TABLE = {table_q} \
             ORDER BY TRIGGER_NAME"
        ),
        Inspection::Stats => format!(
            "SELECT ENGINE, TABLE_ROWS, AVG_ROW_LENGTH, DATA_LENGTH, INDEX_LENGTH, AUTO_INCREMENT, \
             CREATE_TIME, UPDATE_TIME, TABLE_COLLATION, TABLE_COMMENT \
             FROM INFORMATION_SCHEMA.TABLES \
             WHERE TABLE_SCHEMA = {schema_q} AND TABLE_NAME = {table_q}"
        ),
        Inspection::Data => {
            let mut s = format!("SELECT * FROM {name}");
            let filter = data.filter.trim();
            if !filter.is_empty() {
                crate::sql::validate_clause_fragment(filter)
                    .map_err(|msg| Failure::local(msg, false))?;
                s.push_str(" WHERE ");
                s.push_str(filter);
            }
            let order = data.order_by.trim();
            if !order.is_empty() {
                crate::sql::validate_clause_fragment(order)
                    .map_err(|msg| Failure::local(msg, false))?;
                s.push_str(" ORDER BY ");
                s.push_str(order);
            }
            s.push_str(&format!(" LIMIT {preview_limit}"));
            if data.offset > 0 {
                s.push_str(&format!(" OFFSET {}", data.offset));
            }
            s
        }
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
        false,
        None,
    );
    if let Some(error) = report.failure {
        return Err(error);
    }
    match report.outputs.into_iter().next() {
        Some(Output::Grid(grid)) => Ok(grid),
        _ => Err(Failure::local(
            "The server returned no object information.",
            false,
        )),
    }
}

fn run_grid_query(conn: &mut Conn, sql: &str, limit: usize) -> Result<Grid, Failure> {
    let report = execute(conn, sql, limit, false, None);
    if let Some(error) = report.failure {
        return Err(error);
    }
    match report.outputs.into_iter().next() {
        Some(Output::Grid(grid)) => Ok(grid),
        _ => Err(Failure::local(
            "The server returned no diagnostic data.",
            false,
        )),
    }
}

pub fn extract_latest_deadlock(innodb_status: &str) -> Option<String> {
    let marker = "LATEST DETECTED DEADLOCK";
    let start = innodb_status.find(marker)?;
    let tail = &innodb_status[start..];
    let mut lines = tail.lines();
    let mut out = Vec::new();
    let mut dash_count = 0usize;
    while let Some(line) = lines.next() {
        let trimmed_line = line.trim();
        let is_dash_rule = trimmed_line.len() >= 8 && trimmed_line.bytes().all(|b| b == b'-');
        if is_dash_rule {
            dash_count += 1;
            if dash_count >= 2 {
                if let Some(next_line) = lines.next() {
                    let trimmed = next_line.trim();
                    let is_section = !trimmed.is_empty()
                        && trimmed.chars().all(|c| {
                            c.is_ascii_uppercase() || c.is_ascii_whitespace() || "/-".contains(c)
                        });
                    if is_section {
                        break;
                    }
                    out.push(line);
                    out.push(next_line);
                    continue;
                } else {
                    break;
                }
            }
        }
        out.push(line);
    }
    let text = out.join("\n").trim().to_owned();
    (!text.is_empty()).then_some(text)
}

pub type StatIndexEntry = (String, String, String, bool, Vec<String>);

/// Detects redundant left-prefix indexes from `(schema, table, index_name, non_unique, columns)` rows.
pub fn detect_redundant_indexes_from_stats(indexes: &[StatIndexEntry]) -> Grid {
    let mut by_table: std::collections::BTreeMap<(&str, &str), Vec<&StatIndexEntry>> =
        std::collections::BTreeMap::new();
    for item in indexes {
        by_table
            .entry((item.0.as_str(), item.1.as_str()))
            .or_default()
            .push(item);
    }
    let mut rows: Vec<Vec<Cell>> = Vec::new();
    for ((schema, table), list) in by_table {
        for (i, a) in list.iter().enumerate() {
            if a.2.eq_ignore_ascii_case("PRIMARY") || a.4.is_empty() {
                continue;
            }
            for (j, b) in list.iter().enumerate() {
                if i == j || b.4.len() < a.4.len() {
                    continue;
                }
                if !a.3 && b.3 {
                    continue;
                }
                if a.4.len() == b.4.len() && a.3 == b.3 && a.2 > b.2 {
                    continue;
                }
                if b.4[..a.4.len()] == a.4[..] {
                    let drop_sql = format!(
                        "ALTER TABLE {}.{} DROP INDEX {};",
                        identifier(schema),
                        identifier(table),
                        identifier(&a.2)
                    );
                    rows.push(vec![
                        Cell::Text(schema.to_owned()),
                        Cell::Text(table.to_owned()),
                        Cell::Text(a.2.clone()),
                        Cell::Text(a.4.join(", ")),
                        Cell::Text(b.2.clone()),
                        Cell::Text(b.4.join(", ")),
                        Cell::Text(drop_sql),
                    ]);
                    break;
                }
            }
        }
    }
    let total_rows = rows.len();
    Grid {
        columns: vec![
            "table_schema".into(),
            "table_name".into(),
            "redundant_index_name".into(),
            "redundant_index_columns".into(),
            "dominant_index_name".into(),
            "dominant_index_columns".into(),
            "sql_drop_index".into(),
        ],
        column_meta: Vec::new(),
        rows,
        total_rows,
        truncated_cells: false,
        more_rows: false,
    }
}

fn load_monitor(
    conn: &mut Conn,
    kind: MonitorKind,
    global: bool,
) -> Result<MonitorPayload, Failure> {
    match kind {
        MonitorKind::Processes => Ok(MonitorPayload::simple(run_grid_query(
            conn,
            "SHOW FULL PROCESSLIST",
            50_000,
        )?)),
        MonitorKind::Variables => Ok(MonitorPayload::simple(run_grid_query(
            conn,
            if global {
                "SHOW GLOBAL VARIABLES"
            } else {
                "SHOW SESSION VARIABLES"
            },
            50_000,
        )?)),
        MonitorKind::Status => Ok(MonitorPayload::simple(run_grid_query(
            conn,
            if global {
                "SHOW GLOBAL STATUS"
            } else {
                "SHOW SESSION STATUS"
            },
            50_000,
        )?)),
        MonitorKind::Locks => load_monitor_locks(conn),
        MonitorKind::SlowSql => load_monitor_slow_sql(conn),
        MonitorKind::TableHealth => load_monitor_table_health(conn),
        MonitorKind::Replication => load_monitor_replication(conn),
    }
}

fn load_monitor_locks(conn: &mut Conn) -> Result<MonitorPayload, Failure> {
    let mut notes = Vec::new();
    let sql_v8 = "SELECT \
            w.REQUESTING_ENGINE_TRANSACTION_ID AS waiting_trx_id, \
            r.trx_mysql_thread_id AS waiting_pid, \
            r.trx_state AS waiting_state, \
            TIMESTAMPDIFF(SECOND, r.trx_wait_started, NOW()) AS wait_secs, \
            LEFT(COALESCE(r.trx_query, ''), 400) AS waiting_query, \
            w.BLOCKING_ENGINE_TRANSACTION_ID AS blocking_trx_id, \
            b.trx_mysql_thread_id AS blocking_pid, \
            b.trx_state AS blocking_state, \
            LEFT(COALESCE(b.trx_query, ''), 400) AS blocking_query, \
            CONCAT(COALESCE(dl.OBJECT_SCHEMA, ''), '.', COALESCE(dl.OBJECT_NAME, '')) AS lock_table, \
            COALESCE(dl.INDEX_NAME, '') AS lock_index, \
            COALESCE(dl.LOCK_TYPE, '') AS lock_type, \
            COALESCE(dl.LOCK_MODE, '') AS lock_mode \
        FROM performance_schema.data_lock_waits w \
        LEFT JOIN information_schema.INNODB_TRX r ON r.trx_id = w.REQUESTING_ENGINE_TRANSACTION_ID \
        LEFT JOIN information_schema.INNODB_TRX b ON b.trx_id = w.BLOCKING_ENGINE_TRANSACTION_ID \
        LEFT JOIN performance_schema.data_locks dl ON dl.ENGINE_LOCK_ID = w.REQUESTING_ENGINE_LOCK_ID \
        ORDER BY wait_secs DESC LIMIT 500";

    let sql_v57 = "SELECT \
            w.requesting_trx_id AS waiting_trx_id, \
            r.trx_mysql_thread_id AS waiting_pid, \
            r.trx_state AS waiting_state, \
            TIMESTAMPDIFF(SECOND, r.trx_wait_started, NOW()) AS wait_secs, \
            LEFT(COALESCE(r.trx_query, ''), 400) AS waiting_query, \
            w.blocking_trx_id AS blocking_trx_id, \
            b.trx_mysql_thread_id AS blocking_pid, \
            b.trx_state AS blocking_state, \
            LEFT(COALESCE(b.trx_query, ''), 400) AS blocking_query, \
            COALESCE(l.lock_table, '') AS lock_table, \
            COALESCE(l.lock_index, '') AS lock_index, \
            COALESCE(l.lock_type, '') AS lock_type, \
            COALESCE(l.lock_mode, '') AS lock_mode \
        FROM information_schema.INNODB_LOCK_WAITS w \
        LEFT JOIN information_schema.INNODB_TRX r ON r.trx_id = w.requesting_trx_id \
        LEFT JOIN information_schema.INNODB_TRX b ON b.trx_id = w.blocking_trx_id \
        LEFT JOIN information_schema.INNODB_LOCKS l ON l.lock_id = w.requested_lock_id \
        ORDER BY wait_secs DESC LIMIT 500";

    let grid = match run_grid_query(conn, sql_v8, 1_000) {
        Ok(g) => g,
        Err(err8) => match run_grid_query(conn, sql_v57, 1_000) {
            Ok(g) => {
                notes.push(
                    "Using MySQL 5.7 information_schema.INNODB_LOCK_WAITS compatibility view."
                        .into(),
                );
                g
            }
            Err(_) => {
                notes.push(format!(
                    "Lock wait table unavailable (requires performance_schema / PROCESS privilege): {}",
                    err8.message
                ));
                Grid {
                    columns: vec![
                        "waiting_pid".into(),
                        "blocking_pid".into(),
                        "wait_secs".into(),
                        "lock_table".into(),
                        "lock_mode".into(),
                        "waiting_query".into(),
                        "blocking_query".into(),
                    ],
                    column_meta: Vec::new(),
                    rows: Vec::new(),
                    total_rows: 0,
                    truncated_cells: false,
                    more_rows: false,
                }
            }
        },
    };

    let mut secondary = Vec::new();
    let active_locks_sql = "SELECT \
            dl.ENGINE_TRANSACTION_ID AS trx_id, \
            t.trx_mysql_thread_id AS pid, \
            dl.OBJECT_SCHEMA AS schema_name, \
            dl.OBJECT_NAME AS table_name, \
            COALESCE(dl.INDEX_NAME, '') AS index_name, \
            dl.LOCK_TYPE AS lock_type, \
            dl.LOCK_MODE AS lock_mode, \
            dl.LOCK_STATUS AS lock_status, \
            COALESCE(dl.LOCK_DATA, '') AS lock_data \
        FROM performance_schema.data_locks dl \
        LEFT JOIN information_schema.INNODB_TRX t ON t.trx_id = dl.ENGINE_TRANSACTION_ID \
        LIMIT 500";
    if let Ok(locks_grid) = run_grid_query(conn, active_locks_sql, 500) {
        secondary.push(("Active data locks".into(), locks_grid));
    }

    let mut detail_text = None;
    match conn.query_first::<(String, String, String), _>("SHOW ENGINE INNODB STATUS") {
        Ok(Some((_, _, status))) => {
            detail_text = extract_latest_deadlock(&status);
            if detail_text.is_none() {
                notes.push("No deadlock recorded in SHOW ENGINE INNODB STATUS.".into());
            }
        }
        Ok(None) => {}
        Err(err) => {
            notes.push(format!("SHOW ENGINE INNODB STATUS unavailable: {err}"));
        }
    }

    Ok(MonitorPayload {
        grid,
        secondary,
        detail_text,
        notes,
    })
}

fn load_monitor_slow_sql(conn: &mut Conn) -> Result<MonitorPayload, Failure> {
    let mut notes = Vec::new();
    if let Ok(Some((slow_on, long_time, log_output))) = conn.query_first::<(String, String, String), _>(
        "SELECT CAST(@@slow_query_log AS CHAR), CAST(@@long_query_time AS CHAR), CAST(@@log_output AS CHAR)",
    ) {
        notes.push(format!(
            "slow_query_log={slow_on} · long_query_time={long_time}s · log_output={log_output}"
        ));
    }

    let digest_sql = "SELECT \
            COALESCE(SCHEMA_NAME, '') AS schema_name, \
            COUNT_STAR AS exec_count, \
            ROUND(SUM_TIMER_WAIT / 1000000000, 2) AS total_ms, \
            ROUND(AVG_TIMER_WAIT / 1000000000, 2) AS avg_ms, \
            ROUND(MAX_TIMER_WAIT / 1000000000, 2) AS max_ms, \
            SUM_ROWS_EXAMINED AS rows_examined, \
            SUM_ROWS_SENT AS rows_sent, \
            SUM_CREATED_TMP_DISK_TABLES AS tmp_disk, \
            (SUM_NO_INDEX_USED + SUM_NO_GOOD_INDEX_USED) AS full_scans, \
            DIGEST_TEXT AS digest_sql, \
            CAST(LAST_SEEN AS CHAR) AS last_seen \
        FROM performance_schema.events_statements_summary_by_digest \
        WHERE DIGEST_TEXT IS NOT NULL \
        ORDER BY SUM_TIMER_WAIT DESC \
        LIMIT 250";

    let grid = match run_grid_query(conn, digest_sql, 500) {
        Ok(g) => g,
        Err(err) => {
            let fallback_sql = "SELECT \
                    COALESCE(db, '') AS schema_name, \
                    1 AS exec_count, \
                    ROUND(TIME_TO_SEC(query_time) * 1000, 2) AS total_ms, \
                    ROUND(TIME_TO_SEC(query_time) * 1000, 2) AS avg_ms, \
                    ROUND(TIME_TO_SEC(query_time) * 1000, 2) AS max_ms, \
                    rows_examined, \
                    rows_sent, \
                    0 AS tmp_disk, \
                    0 AS full_scans, \
                    CONVERT(sql_text USING utf8mb4) AS digest_sql, \
                    CAST(start_time AS CHAR) AS last_seen \
                FROM mysql.slow_log \
                ORDER BY start_time DESC LIMIT 200";
            match run_grid_query(conn, fallback_sql, 500) {
                Ok(g) => {
                    notes.push("Loaded from mysql.slow_log (performance_schema digest summary unavailable).".into());
                    g
                }
                Err(_) => return Err(err),
            }
        }
    };

    Ok(MonitorPayload {
        grid,
        secondary: Vec::new(),
        detail_text: None,
        notes,
    })
}

fn load_monitor_table_health(conn: &mut Conn) -> Result<MonitorPayload, Failure> {
    let mut notes = Vec::new();
    let tables_sql = "SELECT \
            TABLE_SCHEMA AS table_schema, \
            TABLE_NAME AS table_name, \
            COALESCE(ENGINE, '') AS engine, \
            COALESCE(TABLE_ROWS, 0) AS est_rows, \
            ROUND(COALESCE(DATA_LENGTH, 0) / 1048576, 2) AS data_mb, \
            ROUND(COALESCE(INDEX_LENGTH, 0) / 1048576, 2) AS index_mb, \
            ROUND((COALESCE(DATA_LENGTH, 0) + COALESCE(INDEX_LENGTH, 0)) / 1048576, 2) AS total_mb, \
            ROUND(COALESCE(DATA_FREE, 0) / 1048576, 2) AS free_mb, \
            ROUND(CASE WHEN (COALESCE(DATA_LENGTH, 0) + COALESCE(INDEX_LENGTH, 0) + COALESCE(DATA_FREE, 0)) > 0 \
                THEN COALESCE(DATA_FREE, 0) * 100.0 / (COALESCE(DATA_LENGTH, 0) + COALESCE(INDEX_LENGTH, 0) + COALESCE(DATA_FREE, 0)) \
                ELSE 0 END, 1) AS frag_pct, \
            COALESCE(AUTO_INCREMENT, 0) AS auto_inc, \
            COALESCE(TABLE_COLLATION, '') AS collation \
        FROM information_schema.TABLES \
        WHERE TABLE_TYPE = 'BASE TABLE' \
          AND TABLE_SCHEMA NOT IN ('information_schema', 'mysql', 'performance_schema', 'sys') \
        ORDER BY (COALESCE(DATA_LENGTH, 0) + COALESCE(INDEX_LENGTH, 0)) DESC \
        LIMIT 2000";

    let grid = run_grid_query(conn, tables_sql, 2_500)?;
    let mut secondary = Vec::new();

    let unused_sql = "SELECT \
            object_schema AS table_schema, \
            object_name AS table_name, \
            index_name, \
            CONCAT('ALTER TABLE `', object_schema, '`.`', object_name, '` DROP INDEX `', index_name, '`;') AS sql_drop_index \
        FROM sys.schema_unused_indexes \
        WHERE object_schema NOT IN ('information_schema', 'mysql', 'performance_schema', 'sys') \
        ORDER BY object_schema, object_name, index_name LIMIT 500";
    match run_grid_query(conn, unused_sql, 500) {
        Ok(g) => secondary.push(("Unused indexes".into(), g)),
        Err(_) => {
            notes.push("sys.schema_unused_indexes unavailable (requires SELECT on sys schema & performance_schema).".into());
        }
    }

    let redundant_sql = "SELECT \
            table_schema, \
            table_name, \
            redundant_index_name, \
            redundant_index_columns, \
            dominant_index_name, \
            dominant_index_columns, \
            sql_drop_index \
        FROM sys.schema_redundant_indexes \
        WHERE table_schema NOT IN ('information_schema', 'mysql', 'performance_schema', 'sys') \
        ORDER BY table_schema, table_name LIMIT 500";
    match run_grid_query(conn, redundant_sql, 500) {
        Ok(g) => secondary.push(("Redundant indexes".into(), g)),
        Err(_) => {
            if let Ok(raw_stats) = conn.query::<(String, String, String, u8, String), _>(
                "SELECT TABLE_SCHEMA, TABLE_NAME, INDEX_NAME, NON_UNIQUE, COLUMN_NAME \
                 FROM information_schema.STATISTICS \
                 WHERE TABLE_SCHEMA NOT IN ('information_schema', 'mysql', 'performance_schema', 'sys') \
                 ORDER BY TABLE_SCHEMA, TABLE_NAME, INDEX_NAME, SEQ_IN_INDEX",
            ) {
                let mut grouped: Vec<(String, String, String, bool, Vec<String>)> = Vec::new();
                for (sc, tb, idx, non_uniq, col) in raw_stats {
                    if let Some(last) = grouped.last_mut()
                        && last.0 == sc
                        && last.1 == tb
                        && last.2 == idx
                    {
                        last.4.push(col);
                    } else {
                        grouped.push((sc, tb, idx, non_uniq != 0, vec![col]));
                    }
                }
                let red_grid = detect_redundant_indexes_from_stats(&grouped);
                secondary.push(("Redundant indexes".into(), red_grid));
                notes.push("Redundant indexes detected statically from information_schema.STATISTICS (sys schema unavailable).".into());
            }
        }
    }

    Ok(MonitorPayload {
        grid,
        secondary,
        detail_text: None,
        notes,
    })
}

fn load_monitor_replication(conn: &mut Conn) -> Result<MonitorPayload, Failure> {
    let mut notes = Vec::new();
    if let Ok(Some((srv_id, log_bin, fmt, gtid, ro))) = conn
        .query_first::<(String, String, String, String, String), _>(
            "SELECT CAST(@@server_id AS CHAR), CAST(@@log_bin AS CHAR), CAST(@@binlog_format AS CHAR), \
             CAST(@@gtid_mode AS CHAR), CAST(@@read_only AS CHAR)",
        )
    {
        notes.push(format!(
            "server_id={srv_id} · log_bin={log_bin} · binlog_format={fmt} · gtid_mode={gtid} · read_only={ro}"
        ));
    } else if let Ok(Some((srv_id, log_bin, fmt, ro))) = conn
        .query_first::<(String, String, String, String), _>(
            "SELECT CAST(@@server_id AS CHAR), CAST(@@log_bin AS CHAR), CAST(@@binlog_format AS CHAR), CAST(@@read_only AS CHAR)",
        )
    {
        notes.push(format!(
            "server_id={srv_id} · log_bin={log_bin} · binlog_format={fmt} · read_only={ro}"
        ));
    }

    let replica_grid = run_grid_query(conn, "SHOW REPLICA STATUS", 64)
        .or_else(|_| run_grid_query(conn, "SHOW SLAVE STATUS", 64));

    let grid = match replica_grid {
        Ok(g) if !g.rows.is_empty() => g,
        Ok(empty_g) => {
            notes.push("This server is not currently configured as a replica (SHOW REPLICA/SLAVE STATUS returned 0 rows).".into());
            empty_g
        }
        Err(err) => {
            notes.push(format!(
                "SHOW REPLICA/SLAVE STATUS unavailable (requires REPLICATION CLIENT / REPLICATION_SLAVE_ADMIN): {}",
                err.message
            ));
            Grid {
                columns: vec!["Property".into(), "Value".into()],
                column_meta: Vec::new(),
                rows: Vec::new(),
                total_rows: 0,
                truncated_cells: false,
                more_rows: false,
            }
        }
    };

    let mut secondary = Vec::new();
    if let Ok(master_g) = run_grid_query(conn, "SHOW BINARY LOG STATUS", 64)
        .or_else(|_| run_grid_query(conn, "SHOW MASTER STATUS", 64))
        && !master_g.rows.is_empty()
    {
        secondary.push(("Primary binlog status".into(), master_g));
    }

    match run_grid_query(conn, "SHOW BINARY LOGS", 2_000) {
        Ok(logs_g) => secondary.push(("Binary logs".into(), logs_g)),
        Err(err) => {
            notes.push(format!("SHOW BINARY LOGS unavailable: {}", err.message));
        }
    }

    Ok(MonitorPayload {
        grid,
        secondary,
        detail_text: None,
        notes,
    })
}

fn load_users_snapshot(conn: &mut Conn) -> Result<UsersSnapshot, Failure> {
    let raw_rows: Vec<(String, String, String, String, String, String)> = match conn.query(
        "SELECT User, Host, COALESCE(plugin, ''), COALESCE(account_locked, 'N'), \
         COALESCE(password_expired, 'N'), COALESCE(authentication_string, '') \
         FROM mysql.user ORDER BY User, Host",
    ) {
        Ok(rows) => rows,
        Err(mysql::Error::MySqlError(err)) if err.code == 1054 => {
            // Fallback for older MySQL/MariaDB variants lacking account_locked/authentication_string.
            let basic: Vec<(String, String)> =
                conn.query("SELECT User, Host FROM mysql.user ORDER BY User, Host")?;
            basic
                .into_iter()
                .map(|(u, h)| (u, h, String::new(), "N".into(), "N".into(), String::new()))
                .collect()
        }
        Err(err) => return Err(err.into()),
    };

    let (supports_roles, role_edges) = match conn
        .query::<(String, String, String, String, String), _>(
            "SELECT FROM_USER, FROM_HOST, TO_USER, TO_HOST, WITH_ADMIN_OPTION \
         FROM mysql.role_edges ORDER BY FROM_USER, FROM_HOST, TO_USER, TO_HOST",
        ) {
        Ok(rows) => (
            true,
            rows.into_iter()
                .map(|(fu, fh, tu, th, adm)| RoleEdge {
                    from_user: fu,
                    from_host: fh,
                    to_user: tu,
                    to_host: th,
                    with_admin: adm.eq_ignore_ascii_case("Y"),
                })
                .collect(),
        ),
        Err(_) => (false, Vec::new()),
    };

    let role_keys: std::collections::HashSet<(&str, &str)> = role_edges
        .iter()
        .map(|e| (e.from_user.as_str(), e.from_host.as_str()))
        .collect();

    let accounts = raw_rows
        .into_iter()
        .map(
            |(user, host, plugin, locked_flag, expired_flag, auth_str)| {
                let locked = locked_flag.eq_ignore_ascii_case("Y");
                let password_expired = expired_flag.eq_ignore_ascii_case("Y");
                let builtin_system = user.starts_with("mysql.") || user == "mariadb.sys";
                let is_role = role_keys.contains(&(user.as_str(), host.as_str()))
                    || (supports_roles && locked && auth_str.is_empty() && !builtin_system);
                AccountEntry {
                    user,
                    host,
                    plugin,
                    locked,
                    password_expired,
                    is_role,
                }
            },
        )
        .collect();

    Ok(UsersSnapshot {
        accounts,
        role_edges,
        supports_roles,
    })
}

fn load_account_grants(conn: &mut Conn, user: &str, host: &str) -> Result<Vec<String>, Failure> {
    let sql = format!("SHOW GRANTS FOR {}", format_account_ref(user, host));
    let rows: Vec<String> = conn.query(sql)?;
    Ok(rows)
}

fn column_type_info(ty: mysql::consts::ColumnType, binary: bool) -> (&'static str, bool, bool) {
    use mysql::consts::ColumnType::*;
    match ty {
        MYSQL_TYPE_TINY => ("TINYINT", true, false),
        MYSQL_TYPE_SHORT => ("SMALLINT", true, false),
        MYSQL_TYPE_INT24 => ("MEDIUMINT", true, false),
        MYSQL_TYPE_LONG => ("INT", true, false),
        MYSQL_TYPE_LONGLONG => ("BIGINT", true, false),
        MYSQL_TYPE_FLOAT => ("FLOAT", true, false),
        MYSQL_TYPE_DOUBLE => ("DOUBLE", true, false),
        MYSQL_TYPE_DECIMAL | MYSQL_TYPE_NEWDECIMAL => ("DECIMAL", true, false),
        MYSQL_TYPE_BIT => ("BIT", false, false),
        MYSQL_TYPE_DATE | MYSQL_TYPE_NEWDATE => ("DATE", false, false),
        MYSQL_TYPE_TIME | MYSQL_TYPE_TIME2 => ("TIME", false, false),
        MYSQL_TYPE_DATETIME | MYSQL_TYPE_DATETIME2 => ("DATETIME", false, false),
        MYSQL_TYPE_TIMESTAMP | MYSQL_TYPE_TIMESTAMP2 => ("TIMESTAMP", false, false),
        MYSQL_TYPE_YEAR => ("YEAR", true, false),
        MYSQL_TYPE_JSON => ("JSON", false, true),
        MYSQL_TYPE_ENUM => ("ENUM", false, false),
        MYSQL_TYPE_SET => ("SET", false, false),
        MYSQL_TYPE_GEOMETRY => ("GEOMETRY", false, false),
        MYSQL_TYPE_TINY_BLOB => (if binary { "TINYBLOB" } else { "TINYTEXT" }, false, false),
        MYSQL_TYPE_MEDIUM_BLOB => (
            if binary { "MEDIUMBLOB" } else { "MEDIUMTEXT" },
            false,
            false,
        ),
        MYSQL_TYPE_LONG_BLOB => (if binary { "LONGBLOB" } else { "LONGTEXT" }, false, false),
        MYSQL_TYPE_BLOB => (if binary { "BLOB" } else { "TEXT" }, false, false),
        MYSQL_TYPE_STRING => (if binary { "BINARY" } else { "CHAR" }, false, false),
        MYSQL_TYPE_VAR_STRING | MYSQL_TYPE_VARCHAR => {
            (if binary { "VARBINARY" } else { "VARCHAR" }, false, false)
        }
        MYSQL_TYPE_NULL => ("NULL", false, false),
        _ => ("VALUE", false, false),
    }
}

fn execute(
    conn: &mut Conn,
    sql: &str,
    row_limit: usize,
    auto_limit: bool,
    server_page: Option<(usize, usize)>,
) -> RunReport {
    let started = Instant::now();
    let mut report = RunReport {
        outputs: Vec::new(),
        failure: None,
        elapsed: Duration::ZERO,
        omitted_sets: 0,
        server_page: None,
        in_transaction: None,
        no_backslash_escapes: conn.no_backslash_escape(),
    };

    if let Some(statements) = crate::sql::split_delimiter_script(sql) {
        for stmt in statements {
            match conn.query_iter(&stmt) {
                Ok(mut results) => collect_results(&mut results, row_limit, false, &mut report),
                Err(error) => {
                    report.failure = Some(error.into());
                    break;
                }
            }
            if report.failure.is_some() {
                break;
            }
        }
        report.elapsed = started.elapsed();
        return report;
    }

    if let Some((page, page_size)) = server_page
        && page_size > 0
        && let Some(paged_sql) = crate::sql::paginated_select(
            sql,
            page_size.saturating_add(1),
            page.saturating_mul(page_size),
        )
    {
        report.server_page = Some((page, page_size));
        match conn.query_iter(&paged_sql) {
            Ok(mut results) => collect_results(&mut results, page_size, true, &mut report),
            Err(error) => report.failure = Some(error.into()),
        }
        report.elapsed = started.elapsed();
        return report;
    }

    let server_limit = auto_limit
        && row_limit > 0
        && crate::sql::is_pure_select_script(sql)
        && conn
            .query_drop(format!(
                "SET SESSION sql_select_limit = {}",
                row_limit.saturating_add(1)
            ))
            .is_ok();
    match conn.query_iter(sql) {
        Ok(mut results) => collect_results(&mut results, row_limit, server_limit, &mut report),
        Err(error) => report.failure = Some(error.into()),
    }
    if server_limit && !report.failure.as_ref().is_some_and(|e| e.disconnected) {
        let _ = conn.query_drop("SET SESSION sql_select_limit = DEFAULT");
    }
    report.elapsed = started.elapsed();
    report
}

fn collect_results(
    results: &mut mysql::QueryResult<'_, '_, '_, mysql::Text>,
    row_limit: usize,
    server_limit: bool,
    report: &mut RunReport,
) {
    let mut budget = RESULT_BUDGET;
    while let Some(mut set) = results.iter() {
        let keep = report.outputs.len() < SET_LIMIT;
        let columns = set.columns();
        let columns = columns.as_ref();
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
        let mut grid = (!columns.is_empty() && keep).then(|| {
            let column_meta = columns
                .iter()
                .zip(&binary)
                .map(|(column, &is_binary)| {
                    let (type_name, is_numeric, is_json) =
                        column_type_info(column.column_type(), is_binary);
                    ColumnMeta {
                        name: column.name_str().into_owned(),
                        type_name: type_name.into(),
                        comment: String::new(),
                        is_numeric,
                        is_json,
                        is_binary,
                        is_primary_key: column
                            .flags()
                            .contains(mysql::consts::ColumnFlags::PRI_KEY_FLAG),
                        schema: column.schema_str().into_owned(),
                        table: column.table_str().into_owned(),
                        org_table: column.org_table_str().into_owned(),
                        org_name: column.org_name_str().into_owned(),
                    }
                })
                .collect();
            Grid {
                columns: columns
                    .iter()
                    .map(|column| column.name_str().into_owned())
                    .collect(),
                column_meta,
                rows: Vec::new(),
                total_rows: 0,
                truncated_cells: false,
                more_rows: false,
            }
        });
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
                            grid.more_rows = true;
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
                            grid.more_rows = true;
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
        if let Some(mut grid) = grid {
            if server_limit && grid.total_rows > row_limit {
                grid.more_rows = true;
            }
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

/// Returns true if `s` is a valid JSON / SQL finite decimal number literal
/// (rejecting `inf`, `NaN`, leading zeros like `00123`, or trailing junk).
pub fn is_sql_decimal_literal(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.is_empty() {
        return false;
    }
    let mut i = usize::from(matches!(bytes[0], b'-' | b'+'));
    if i >= bytes.len() {
        return false;
    }
    let int_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    let int_len = i - int_start;
    if int_len == 0 {
        return false;
    }
    // Reject leading-zero strings like "00123" unless the integer part is just "0".
    if int_len > 1 && bytes[int_start] == b'0' {
        return false;
    }
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        let frac_start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == frac_start {
            return false;
        }
    }
    if i < bytes.len() && matches!(bytes[i], b'e' | b'E') {
        i += 1;
        if i < bytes.len() && matches!(bytes[i], b'+' | b'-') {
            i += 1;
        }
        let exp_start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == exp_start || !s.parse::<f64>().is_ok_and(f64::is_finite) {
            return false;
        }
    }
    i == bytes.len()
}

/// Converts a raw MySQL `Value` for streaming export without the 64 KiB display truncation.
fn full_export_cell(value: Value, binary: bool) -> Cell {
    match value {
        Value::NULL => Cell::Null,
        Value::Bytes(bytes) if binary => {
            let mut text = String::with_capacity(2 + bytes.len() * 2);
            text.push_str("0x");
            for byte in &bytes {
                let _ = write!(text, "{byte:02X}");
            }
            Cell::Text(text)
        }
        Value::Bytes(bytes) => Cell::Text(String::from_utf8_lossy(&bytes).into_owned()),
        Value::Int(value) => Cell::Text(value.to_string()),
        Value::UInt(value) => Cell::Text(value.to_string()),
        Value::Float(value) => Cell::Text(value.to_string()),
        Value::Double(value) => Cell::Text(value.to_string()),
        value => Cell::Text(value.as_sql(true)),
    }
}

pub fn format_sql_string(value: &str, no_backslash_escapes: bool) -> String {
    if no_backslash_escapes {
        format!("'{}'", value.replace('\'', "''"))
    } else {
        format!("'{}'", value.replace('\\', "\\\\").replace('\'', "''"))
    }
}

pub fn format_binary_hex_literal(text: &str) -> Option<String> {
    let hex = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))?;
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) || hex.len() % 2 != 0 {
        return None;
    }
    Some(format!("X'{hex}'"))
}

fn export_sql_literal(
    cell: &Cell,
    is_numeric: bool,
    is_binary: bool,
    no_backslash_escapes: bool,
) -> String {
    match cell {
        Cell::Null => "NULL".into(),
        Cell::Text(t) | Cell::Truncated(t) => {
            if is_binary && let Some(hex_lit) = format_binary_hex_literal(t) {
                return hex_lit;
            }
            if is_numeric && is_sql_decimal_literal(t) {
                t.clone()
            } else {
                format_sql_string(t, no_backslash_escapes)
            }
        }
    }
}

/// Writes a single cell value as exact JSON, preserving arbitrary precision for DECIMAL
/// and large BIGINT UNSIGNED values instead of rounding through `f64`.
fn write_json_cell<W: io::Write>(
    out: &mut W,
    cell: &Cell,
    meta: Option<&ColumnMeta>,
) -> io::Result<()> {
    match cell {
        Cell::Null => out.write_all(b"null"),
        Cell::Text(t) | Cell::Truncated(t) => {
            if meta.is_some_and(|m| m.is_numeric) && is_sql_decimal_literal(t) {
                // JSON RFC 8259 forbids a leading '+' sign on numbers.
                let normalized = t.strip_prefix('+').unwrap_or(t);
                return out.write_all(normalized.as_bytes());
            }
            if meta.is_some_and(|m| m.is_json)
                && let Ok(v) = serde_json::from_str::<serde_json::Value>(t)
            {
                return serde_json::to_writer(out, &v).map_err(|e| io::Error::other(e.to_string()));
            }
            serde_json::to_writer(out, t).map_err(|e| io::Error::other(e.to_string()))
        }
    }
}

fn temp_export_path(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_else(|| std::ffi::OsString::from("export"));
    name.push(format!(".{}.part", std::process::id()));
    path.with_file_name(name)
}

fn finalize_export_file(part: &Path, dest: &Path) -> Result<(), String> {
    #[cfg(windows)]
    if dest.exists() {
        let _ = fs::remove_file(dest);
    }
    fs::rename(part, dest).map_err(|e| {
        let _ = fs::remove_file(part);
        format!("Could not finalize exported file: {e}")
    })
}

pub fn export_grid(grid: &Grid, path: &Path, cfg: &ExportOptions) -> Result<usize, String> {
    let table_sql = cfg
        .table_name
        .as_deref()
        .map(str::to_owned)
        .or_else(|| {
            grid.column_meta
                .first()
                .filter(|m| !m.org_table.is_empty())
                .map(|m| {
                    if m.schema.is_empty() {
                        identifier(&m.org_table)
                    } else {
                        format!("{}.{}", identifier(&m.schema), identifier(&m.org_table))
                    }
                })
        })
        .unwrap_or_else(|| "`exported_rows`".into());

    let part = temp_export_path(path);
    let result = (|| -> Result<usize, String> {
        match cfg.format {
            ExportFormat::Csv => {
                let mut file = fs::File::create(&part).map_err(|e| e.to_string())?;
                if cfg.csv_bom {
                    file.write_all(b"\xEF\xBB\xBF").map_err(|e| e.to_string())?;
                }
                let mut writer = csv::Writer::from_writer(file);
                writer
                    .write_record(&grid.columns)
                    .map_err(|e| e.to_string())?;
                for row in &grid.rows {
                    writer
                        .write_record(row.iter().map(|c| {
                            if matches!(c, Cell::Null) && !cfg.csv_null_literal {
                                ""
                            } else {
                                c.text()
                            }
                        }))
                        .map_err(|e| e.to_string())?;
                }
                writer.flush().map_err(|e| e.to_string())?;
                Ok(grid.rows.len())
            }
            ExportFormat::Xlsx => {
                let mut writer = crate::excel::XlsxWriter::create(
                    &part,
                    &grid.columns,
                    &grid.column_meta,
                    cfg.csv_null_literal,
                )?;
                for row in &grid.rows {
                    writer.write_row(row)?;
                }
                writer.finish()?;
                Ok(grid.rows.len())
            }
            ExportFormat::Xls => {
                let mut writer = crate::excel::XlsWriter::create(
                    &part,
                    &grid.columns,
                    &grid.column_meta,
                    cfg.csv_null_literal,
                )?;
                for row in &grid.rows {
                    writer.write_row(row)?;
                }
                writer.finish()?;
                Ok(grid.rows.len())
            }
            ExportFormat::Json => {
                let mut out = BufWriter::new(fs::File::create(&part).map_err(|e| e.to_string())?);
                out.write_all(b"[\n").map_err(|e| e.to_string())?;
                for (idx, row) in grid.rows.iter().enumerate() {
                    if idx > 0 {
                        out.write_all(b",\n").map_err(|e| e.to_string())?;
                    }
                    out.write_all(b"  {").map_err(|e| e.to_string())?;
                    for (col, c) in row.iter().enumerate() {
                        if let Some(name) = grid.columns.get(col) {
                            if col > 0 {
                                out.write_all(b", ").map_err(|e| e.to_string())?;
                            }
                            serde_json::to_writer(&mut out, name).map_err(|e| e.to_string())?;
                            out.write_all(b": ").map_err(|e| e.to_string())?;
                            write_json_cell(&mut out, c, grid.column_meta.get(col))
                                .map_err(|e| e.to_string())?;
                        }
                    }
                    out.write_all(b"}").map_err(|e| e.to_string())?;
                }
                out.write_all(b"\n]\n").map_err(|e| e.to_string())?;
                out.flush().map_err(|e| e.to_string())?;
                Ok(grid.rows.len())
            }
            ExportFormat::SqlInsert => {
                let mut out = BufWriter::new(fs::File::create(&part).map_err(|e| e.to_string())?);
                let cols: Vec<String> = grid.columns.iter().map(|c| identifier(c)).collect();
                let col_clause = cols.join(", ");
                for row in &grid.rows {
                    let vals: Vec<String> = row
                        .iter()
                        .enumerate()
                        .map(|(col, c)| {
                            let meta = grid.column_meta.get(col);
                            let num = meta.is_some_and(|m| m.is_numeric);
                            let bin = meta.is_some_and(|m| m.is_binary);
                            export_sql_literal(c, num, bin, false)
                        })
                        .collect();
                    writeln!(
                        out,
                        "INSERT INTO {table_sql} ({col_clause}) VALUES ({});",
                        vals.join(", ")
                    )
                    .map_err(|e| e.to_string())?;
                }
                out.flush().map_err(|e| e.to_string())?;
                Ok(grid.rows.len())
            }
            ExportFormat::Markdown => {
                let mut out = BufWriter::new(fs::File::create(&part).map_err(|e| e.to_string())?);
                let esc = |s: &str| s.replace('|', "\\|").replace(['\r', '\n'], " ");
                write!(out, "|").map_err(|e| e.to_string())?;
                for c in &grid.columns {
                    write!(out, " {} |", esc(c)).map_err(|e| e.to_string())?;
                }
                writeln!(out).map_err(|e| e.to_string())?;
                write!(out, "|").map_err(|e| e.to_string())?;
                for _ in &grid.columns {
                    write!(out, " --- |").map_err(|e| e.to_string())?;
                }
                writeln!(out).map_err(|e| e.to_string())?;
                for row in &grid.rows {
                    write!(out, "|").map_err(|e| e.to_string())?;
                    for c in row {
                        write!(out, " {} |", esc(c.text())).map_err(|e| e.to_string())?;
                    }
                    writeln!(out).map_err(|e| e.to_string())?;
                }
                out.flush().map_err(|e| e.to_string())?;
                Ok(grid.rows.len())
            }
        }
    })();
    match result {
        Ok(rows) => {
            finalize_export_file(&part, path)?;
            Ok(rows)
        }
        Err(err) => {
            let _ = fs::remove_file(&part);
            Err(err)
        }
    }
}

fn run_stream_export(
    opts: Opts,
    read_only: bool,
    default_schema: Option<&str>,
    sql: &str,
    path: &Path,
    cfg: &ExportOptions,
) -> Result<usize, String> {
    let mut conn = Conn::new(opts).map_err(|e| e.to_string())?;
    if read_only {
        enforce_read_only(&mut conn).map_err(|e| e.display_text())?;
    }
    let no_bs = conn.no_backslash_escape();
    if let Some(schema) = default_schema
        && !schema.is_empty()
    {
        conn.query_drop(format!("USE {}", identifier(schema)))
            .map_err(|e| e.to_string())?;
    }
    let mut results = conn.query_iter(sql).map_err(|e| e.to_string())?;
    while let Some(mut set) = results.iter() {
        let cols_ref = set.columns();
        let cols_slice = cols_ref.as_ref();
        if cols_slice.is_empty() {
            for r in &mut set {
                r.map_err(|e| e.to_string())?;
            }
            continue;
        }
        let binary: Vec<bool> = cols_slice
            .iter()
            .map(|c| {
                c.character_set() == 63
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
                            | mysql::consts::ColumnType::MYSQL_TYPE_VECTOR
                    )
            })
            .collect();
        let columns: Vec<String> = cols_slice
            .iter()
            .map(|c| c.name_str().into_owned())
            .collect();
        let meta: Vec<ColumnMeta> = cols_slice
            .iter()
            .zip(&binary)
            .map(|(c, &is_bin)| {
                let (type_name, is_numeric, is_json) = column_type_info(c.column_type(), is_bin);
                ColumnMeta {
                    name: c.name_str().into_owned(),
                    type_name: type_name.into(),
                    comment: String::new(),
                    is_numeric,
                    is_json,
                    is_binary: is_bin,
                    is_primary_key: c.flags().contains(mysql::consts::ColumnFlags::PRI_KEY_FLAG),
                    schema: c.schema_str().into_owned(),
                    table: c.table_str().into_owned(),
                    org_table: c.org_table_str().into_owned(),
                    org_name: c.org_name_str().into_owned(),
                }
            })
            .collect();
        let table_sql = cfg
            .table_name
            .as_deref()
            .map(str::to_owned)
            .or_else(|| {
                meta.first().filter(|m| !m.org_table.is_empty()).map(|m| {
                    if m.schema.is_empty() {
                        identifier(&m.org_table)
                    } else {
                        format!("{}.{}", identifier(&m.schema), identifier(&m.org_table))
                    }
                })
            })
            .unwrap_or_else(|| "`exported_rows`".into());

        let part = temp_export_path(path);
        let mut count = 0usize;
        let write_result: Result<(), String> = (|| {
            match cfg.format {
                ExportFormat::Csv => {
                    let mut file = fs::File::create(&part).map_err(|e| e.to_string())?;
                    if cfg.csv_bom {
                        file.write_all(b"\xEF\xBB\xBF").map_err(|e| e.to_string())?;
                    }
                    let mut writer = csv::Writer::from_writer(file);
                    writer.write_record(&columns).map_err(|e| e.to_string())?;
                    for row in &mut set {
                        let row = row.map_err(|e| e.to_string())?;
                        let cells: Vec<Cell> = row
                            .unwrap()
                            .into_iter()
                            .zip(&binary)
                            .map(|(v, &b)| full_export_cell(v, b))
                            .collect();
                        writer
                            .write_record(cells.iter().map(|c| {
                                if matches!(c, Cell::Null) && !cfg.csv_null_literal {
                                    ""
                                } else {
                                    c.text()
                                }
                            }))
                            .map_err(|e| e.to_string())?;
                        count += 1;
                    }
                    writer.flush().map_err(|e| e.to_string())?;
                }
                ExportFormat::Xlsx => {
                    let mut writer = crate::excel::XlsxWriter::create(
                        &part,
                        &columns,
                        &meta,
                        cfg.csv_null_literal,
                    )?;
                    for row in &mut set {
                        let row = row.map_err(|e| e.to_string())?;
                        let cells: Vec<Cell> = row
                            .unwrap()
                            .into_iter()
                            .zip(&binary)
                            .map(|(v, &b)| full_export_cell(v, b))
                            .collect();
                        writer.write_row(&cells)?;
                        count += 1;
                    }
                    writer.finish()?;
                }
                ExportFormat::Xls => {
                    let mut writer = crate::excel::XlsWriter::create(
                        &part,
                        &columns,
                        &meta,
                        cfg.csv_null_literal,
                    )?;
                    for row in &mut set {
                        let row = row.map_err(|e| e.to_string())?;
                        let cells: Vec<Cell> = row
                            .unwrap()
                            .into_iter()
                            .zip(&binary)
                            .map(|(v, &b)| full_export_cell(v, b))
                            .collect();
                        writer.write_row(&cells)?;
                        count += 1;
                    }
                    writer.finish()?;
                }
                ExportFormat::Json => {
                    let mut out =
                        BufWriter::new(fs::File::create(&part).map_err(|e| e.to_string())?);
                    out.write_all(b"[\n").map_err(|e| e.to_string())?;
                    for row in &mut set {
                        let row = row.map_err(|e| e.to_string())?;
                        if count > 0 {
                            out.write_all(b",\n").map_err(|e| e.to_string())?;
                        }
                        out.write_all(b"{").map_err(|e| e.to_string())?;
                        for (idx, (v, &b)) in row.unwrap().into_iter().zip(&binary).enumerate() {
                            let c = full_export_cell(v, b);
                            if let Some(name) = columns.get(idx) {
                                if idx > 0 {
                                    out.write_all(b",").map_err(|e| e.to_string())?;
                                }
                                serde_json::to_writer(&mut out, name).map_err(|e| e.to_string())?;
                                out.write_all(b":").map_err(|e| e.to_string())?;
                                write_json_cell(&mut out, &c, meta.get(idx))
                                    .map_err(|e| e.to_string())?;
                            }
                        }
                        out.write_all(b"}").map_err(|e| e.to_string())?;
                        count += 1;
                    }
                    out.write_all(b"\n]\n").map_err(|e| e.to_string())?;
                    out.flush().map_err(|e| e.to_string())?;
                }
                ExportFormat::SqlInsert => {
                    let mut out =
                        BufWriter::new(fs::File::create(&part).map_err(|e| e.to_string())?);
                    let col_clause = columns
                        .iter()
                        .map(|c| identifier(c))
                        .collect::<Vec<_>>()
                        .join(", ");
                    for row in &mut set {
                        let row = row.map_err(|e| e.to_string())?;
                        let vals: Vec<String> = row
                            .unwrap()
                            .into_iter()
                            .zip(&binary)
                            .enumerate()
                            .map(|(idx, (v, &b))| {
                                let c = full_export_cell(v, b);
                                let num = meta.get(idx).is_some_and(|m| m.is_numeric);
                                export_sql_literal(&c, num, b, no_bs)
                            })
                            .collect();
                        writeln!(
                            out,
                            "INSERT INTO {table_sql} ({col_clause}) VALUES ({});",
                            vals.join(", ")
                        )
                        .map_err(|e| e.to_string())?;
                        count += 1;
                    }
                    out.flush().map_err(|e| e.to_string())?;
                }
                ExportFormat::Markdown => {
                    let mut out =
                        BufWriter::new(fs::File::create(&part).map_err(|e| e.to_string())?);
                    let esc = |s: &str| s.replace('|', "\\|").replace(['\r', '\n'], " ");
                    write!(out, "|").map_err(|e| e.to_string())?;
                    for c in &columns {
                        write!(out, " {} |", esc(c)).map_err(|e| e.to_string())?;
                    }
                    writeln!(out).map_err(|e| e.to_string())?;
                    write!(out, "|").map_err(|e| e.to_string())?;
                    for _ in &columns {
                        write!(out, " --- |").map_err(|e| e.to_string())?;
                    }
                    writeln!(out).map_err(|e| e.to_string())?;
                    for row in &mut set {
                        let row = row.map_err(|e| e.to_string())?;
                        write!(out, "|").map_err(|e| e.to_string())?;
                        for (v, &b) in row.unwrap().into_iter().zip(&binary) {
                            let c = full_export_cell(v, b);
                            write!(out, " {} |", esc(c.text())).map_err(|e| e.to_string())?;
                        }
                        writeln!(out).map_err(|e| e.to_string())?;
                        count += 1;
                    }
                    out.flush().map_err(|e| e.to_string())?;
                }
            }
            Ok(())
        })();
        match write_result {
            Ok(()) => {
                finalize_export_file(&part, path)?;
                return Ok(count);
            }
            Err(err) => {
                let _ = fs::remove_file(&part);
                return Err(err);
            }
        }
    }
    Err("The query returned no result set to export.".into())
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
            let workers = Workers::new(
                &profile,
                password.into(),
                Duration::from_secs(300),
                eframe::egui::Context::default(),
            );
            let event = || {
                workers
                    .events
                    .recv_timeout(Duration::from_secs(10))
                    .unwrap()
            };
            assert!(matches!(event(), Event::Connected(Ok(_))));
            workers
                .query
                .send(QueryJob::Execute(Run {
                    tab: 1,
                    schema: None,
                    row_limit: ROW_LIMIT,
                    auto_limit: true,
                    server_page: None,
                    max_execution_time_ms: None,
                    sql:
                        "SHOW SESSION STATUS LIKE 'Ssl_version'; SELECT @@character_set_connection"
                            .into(),
                }))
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
        let workers = Workers::new(&profile, String::new(), Duration::from_secs(300), ctx);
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
                        fallback_all_schemas: false,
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
                        data: DataQuery {
                            limit: 1,
                            ..Default::default()
                        },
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
                .send(QueryJob::Execute(Run {
                    tab: 1,
                    schema: None,
                    row_limit,
                    auto_limit: true,
                    server_page: None,
                    max_execution_time_ms: None,
                    sql: sql.to_owned(),
                }))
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
        let (mut monitor, _) = connect(
            options(
                &profile,
                String::new(),
                true,
                Some(Duration::from_secs(5)),
                None,
            ),
            false,
            false,
        )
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

    #[test]
    fn exports_grid_to_csv_json_sql_and_markdown() {
        let grid = Grid {
            columns: vec!["id".into(), "name".into()],
            column_meta: vec![
                ColumnMeta {
                    name: "id".into(),
                    is_numeric: true,
                    org_table: "users".into(),
                    ..Default::default()
                },
                ColumnMeta {
                    name: "name".into(),
                    org_table: "users".into(),
                    ..Default::default()
                },
            ],
            rows: vec![
                vec![Cell::Text("1".into()), Cell::Text("Alice".into())],
                vec![Cell::Text("2".into()), Cell::Null],
            ],
            total_rows: 2,
            truncated_cells: false,
            more_rows: false,
        };
        let dir = std::env::temp_dir().join(format!("dockline-export-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        for (format, needle) in [
            (ExportFormat::Csv, "id,name\n1,Alice\n2,\n"),
            (ExportFormat::Json, "\"name\": \"Alice\""),
            (
                ExportFormat::SqlInsert,
                "INSERT INTO `users` (`id`, `name`) VALUES (2, NULL);",
            ),
            (ExportFormat::Markdown, "| 1 | Alice |"),
        ] {
            let file = dir.join(format!("out.{}", format.extension()));
            let count = export_grid(
                &grid,
                &file,
                &ExportOptions {
                    format,
                    csv_bom: false,
                    csv_null_literal: false,
                    table_name: None,
                },
            )
            .unwrap();
            assert_eq!(count, 2);
            let content = fs::read_to_string(&file).unwrap();
            assert!(content.contains(needle), "{format:?}: {content}");
            let _ = fs::remove_file(&file);
        }
        for (format, magic) in [
            (ExportFormat::Xlsx, b"PK\x03\x04".as_slice()),
            (
                ExportFormat::Xls,
                b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1".as_slice(),
            ),
        ] {
            let file = dir.join(format!("out.{}", format.extension()));
            let count = export_grid(
                &grid,
                &file,
                &ExportOptions {
                    format,
                    csv_bom: false,
                    csv_null_literal: false,
                    table_name: None,
                },
            )
            .unwrap();
            assert_eq!(count, 2);
            let bytes = fs::read(&file).unwrap();
            assert!(bytes.starts_with(magic), "{format:?} header mismatch");
            let _ = fs::remove_file(&file);
        }
        let _ = fs::remove_dir(&dir);
    }

    #[test]
    fn formats_and_diagnoses_mysql_server_errors_cleanly() {
        let server_err = mysql::MySqlError {
            state: "HY000".into(),
            message: "No tables used".into(),
            code: 1096,
        };
        let failure = Failure::from(mysql::Error::MySqlError(server_err));
        assert_eq!(failure.code, Some(1096));
        assert_eq!(failure.sql_state.as_deref(), Some("HY000"));
        assert_eq!(failure.message, "No tables used");
        assert_eq!(failure.display_text(), "ERROR 1096 (HY000): No tables used");
        assert!(!failure.display_text().contains("MySqlError"));
        let (title, hint) = failure.diagnosis().expect("1096 should have diagnosis");
        assert_eq!(title, "No tables used");
        assert!(hint.contains("FROM"));
    }

    #[test]
    fn validates_sql_decimal_literals_and_exports_binary_and_exact_json_numbers() {
        assert!(is_sql_decimal_literal("0"));
        assert!(is_sql_decimal_literal("-42.50"));
        assert!(is_sql_decimal_literal("12345678901234567890.123456"));
        assert!(!is_sql_decimal_literal("inf"));
        assert!(!is_sql_decimal_literal("NaN"));
        assert!(!is_sql_decimal_literal("1e309"));
        assert!(!is_sql_decimal_literal(""));

        let grid = Grid {
            columns: vec!["big_dec".into(), "raw_bin".into()],
            column_meta: vec![
                ColumnMeta {
                    name: "big_dec".into(),
                    is_numeric: true,
                    org_table: "ledger".into(),
                    ..Default::default()
                },
                ColumnMeta {
                    name: "raw_bin".into(),
                    is_binary: true,
                    org_table: "ledger".into(),
                    ..Default::default()
                },
            ],
            rows: vec![vec![
                Cell::Text("12345678901234567890.987654321".into()),
                Cell::Text("0xDEADBEEF".into()),
            ]],
            total_rows: 1,
            truncated_cells: false,
            more_rows: false,
        };
        let dir = std::env::temp_dir().join(format!("dockline-prec-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let json_path = dir.join("out.json");
        export_grid(
            &grid,
            &json_path,
            &ExportOptions {
                format: ExportFormat::Json,
                csv_bom: false,
                csv_null_literal: false,
                table_name: None,
            },
        )
        .unwrap();
        let json = fs::read_to_string(&json_path).unwrap();
        assert!(
            json.contains("\"big_dec\": 12345678901234567890.987654321"),
            "exact DECIMAL digits must survive JSON export: {json}"
        );

        let sql_path = dir.join("out.sql");
        export_grid(
            &grid,
            &sql_path,
            &ExportOptions {
                format: ExportFormat::SqlInsert,
                csv_bom: false,
                csv_null_literal: false,
                table_name: None,
            },
        )
        .unwrap();
        let sql = fs::read_to_string(&sql_path).unwrap();
        assert!(
            sql.contains("VALUES (12345678901234567890.987654321, X'DEADBEEF');"),
            "binary cells must export as X'...' hex literals: {sql}"
        );
        let _ = fs::remove_file(&json_path);
        let _ = fs::remove_file(&sql_path);
        let _ = fs::remove_dir(&dir);
    }

    #[test]
    fn extracts_deadlock_detects_redundant_indexes_and_builds_maintenance_sql() {
        let innodb = "\
=====================================
2026-12-04 10:00:00 INNODB MONITOR OUTPUT
=====================================
------------------------
LATEST DETECTED DEADLOCK
------------------------
2026-12-04 09:58:12 0x7f1234
*** (1) TRANSACTION:
UPDATE orders SET status = 1 WHERE id = 10
*** WE ROLL BACK TRANSACTION (1)
------------
TRANSACTIONS
------------
Trx id counter 12345
";
        let dl = extract_latest_deadlock(innodb).unwrap();
        assert!(dl.contains("LATEST DETECTED DEADLOCK"));
        assert!(dl.contains("WE ROLL BACK TRANSACTION (1)"));
        assert!(!dl.contains("Trx id counter"));

        let indexes = vec![
            (
                "app".into(),
                "orders".into(),
                "PRIMARY".into(),
                false,
                vec!["id".into()],
            ),
            (
                "app".into(),
                "orders".into(),
                "idx_user".into(),
                true,
                vec!["user_id".into()],
            ),
            (
                "app".into(),
                "orders".into(),
                "idx_user_created".into(),
                true,
                vec!["user_id".into(), "created_at".into()],
            ),
        ];
        let red = detect_redundant_indexes_from_stats(&indexes);
        assert_eq!(red.rows.len(), 1);
        assert_eq!(red.rows[0][2].text(), "idx_user");
        assert_eq!(red.rows[0][4].text(), "idx_user_created");
        assert!(red.rows[0][6].text().contains("DROP INDEX `idx_user`"));

        assert_eq!(
            TableMaintenanceOp::Optimize.build_sql("app", "orders"),
            "OPTIMIZE TABLE `app`.`orders`;"
        );
        assert_eq!(
            TableMaintenanceOp::Analyze.build_sql("app", "orders"),
            "ANALYZE TABLE `app`.`orders`;"
        );
        assert_eq!(
            escape_like_bang("sync_geo%100!test"),
            "sync!_geo!%100!!test"
        );
    }
}
