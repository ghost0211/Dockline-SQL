use locale::{msg, tr};
#[cfg(windows)]
mod chrome;
mod dialog;
mod editor;
mod grid;
mod locale;
mod menu;
mod sidebar;
mod style;
mod suggestions;
mod workspace;

use crate::{
    db,
    preferences::{Language, Preferences, Theme as ThemeSetting},
    profiles::{self, Profile},
};
use eframe::egui::*;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs,
    io::Write,
    path::PathBuf,
};

const SQL_FILE_LIMIT: u64 = 4 * 1024 * 1024;

enum Load<T> {
    Loading,
    Ready(T),
    Error(String),
}

impl<T> From<Result<T, db::Failure>> for Load<T> {
    fn from(value: Result<T, db::Failure>) -> Self {
        match value {
            Ok(value) => Self::Ready(value),
            Err(error) => Self::Error(error.message),
        }
    }
}

struct Session {
    default_schema: Option<String>,
    columns: HashMap<(String, String), Load<Vec<String>>>,
    workers: db::Workers,
    info: Option<db::SessionInfo>,
    running: Option<u64>,
    cancelling: bool,
    schemas: Load<Vec<String>>,
    expanded: HashSet<String>,
    groups: HashMap<String, HashMap<db::ObjectKind, ObjectGroup>>,
}

#[derive(Default)]
struct ObjectGroup {
    expanded: bool,
    objects: Option<Load<Vec<db::SchemaObject>>>,
}

struct Query {
    selections: HashMap<usize, grid::Selection>,
    assist: Box<editor::Assist>,
    sql: String,
    path: Option<PathBuf>,
    dirty: bool,
    report: Option<db::RunReport>,
    selected_output: usize,
    history: bool,
    result_fraction: Option<f32>,
}

struct Inspector {
    selections: HashMap<db::Inspection, grid::Selection>,
    object: db::SchemaObject,
    kind: db::Inspection,
    results: HashMap<db::Inspection, Load<db::Grid>>,
}

enum Content {
    Query(Query),
    Object(Inspector),
}

struct Tab {
    id: u64,
    name: String,
    profile: Option<String>,
    content: Content,
}

struct History {
    profile_id: String,
    connection: String,
    sql: String,
    elapsed: std::time::Duration,
    error: bool,
    reopen: bool,
}

enum Dialog {
    Connection(Box<dialog::Connection>),
    Remove(String),
    Close(u64),
    Exit,
    Settings {
        draft: Preferences,
        error: Option<String>,
        page: dialog::SettingsPage,
    },
    Find {
        term: String,
        match_case: bool,
        missed: bool,
        focus: bool,
    },
    Shortcuts,
    Cell {
        label: String,
        value: String,
    },
    ChooseObject {
        profile: String,
        name: String,
        objects: Vec<db::SchemaObject>,
    },
}

enum Action {
    ConnectionForm,
    Edit(String),
    Connect(String),
    Disconnect(String),
    Remove(String),
    Refresh(String),
    Schema(String, String),
    ToggleCategory(String, String, db::ObjectKind),
    RefreshCategory(String, String, db::ObjectKind),
    Metadata(String, suggestions::Need),
    OpenObject(String, db::SchemaObject),
    OpenDefinition(String, db::SchemaObject),
    LookupDefinition(u64, db::ObjectLookup),
    Inspect(db::Inspection, bool),
    NewQuery,
    EditSql(editor::Command),
    View(menu::View),
    Settings,
    Language(Language),
    Theme(ThemeSetting),
    Find,
    Shortcuts,
    Exit,
    QueryWith(String, String),
    OpenFile,
    SaveFile(bool),
    Activate(u64),
    Close(u64),
    Bind(String),
    Run,
    Cancel(String),
    Export,
    Cell(String, String),
}

pub struct App {
    settings: Preferences,
    profiles: Vec<Profile>,
    profile_read_failed: bool,
    sessions: HashMap<String, Session>,
    tabs: Vec<Tab>,
    active: u64,
    next: u64,
    preferred: Option<String>,
    filter: String,
    notice: Option<(String, bool)>,
    history: VecDeque<History>,
    last_sql: HashMap<String, String>,
    dialog: Option<Dialog>,
    allow_exit: bool,
    focus_editor: Option<u64>,
    last_find: String,
    find_match_case: bool,
    next_lookup: u64,
    lookup: Option<PendingLookup>,
}

struct PendingLookup {
    request: u64,
    tab: u64,
    profile: String,
    name: String,
}

impl App {
    pub fn new(ctx: &Context) -> Self {
        style::setup(ctx);
        ctx.options_mut(|options| options.zoom_with_keyboard = false);
        let settings_result = Preferences::load();
        let settings = settings_result.as_ref().cloned().unwrap_or_default();
        locale::set(settings.language);
        style::apply(ctx, settings.theme, settings.accent);
        let (profiles, mut notice) = match profiles::load() {
            Ok(profiles) => (profiles, None),
            Err(error) => (
                Vec::new(),
                Some((
                    msg!(
                        "Could not read saved connections: {error}",
                        "无法读取已保存的连接：{error}"
                    ),
                    true,
                )),
            ),
        };
        let profile_read_failed = notice.is_some();
        if let Err(error) = settings_result {
            notice.get_or_insert((
                msg!("Could not read settings: {error}", "无法读取设置：{error}"),
                true,
            ));
        }
        ctx.set_zoom_factor(f32::from(settings.zoom) / 100.0);
        let mut app = Self {
            settings,
            preferred: profiles.first().map(|p| p.id.clone()),
            profile_read_failed,
            profiles,
            notice,
            sessions: HashMap::new(),
            tabs: Vec::new(),
            active: 0,
            next: 1,
            filter: String::new(),
            history: VecDeque::new(),
            last_sql: HashMap::new(),
            dialog: None,
            allow_exit: false,
            focus_editor: None,
            last_find: String::new(),
            find_match_case: false,
            next_lookup: 0,
            lookup: None,
        };
        app.new_query(
            "SELECT VERSION() AS mysql_version;\n".into(),
            app.preferred.clone(),
            None,
        );
        app.focus_editor = None;
        app
    }

    fn new_query(&mut self, sql: String, profile: Option<String>, path: Option<PathBuf>) {
        let id = self.next;
        self.next += 1;
        let name = path.as_ref().and_then(|path| path.file_name()).map_or_else(
            || msg!("Query {id}", "查询 {id}"),
            |name| name.to_string_lossy().into_owned(),
        );
        self.tabs.push(Tab {
            id,
            name,
            profile,
            content: Content::Query(Query {
                selections: HashMap::new(),
                assist: Box::default(),
                sql,
                path,
                dirty: false,
                report: None,
                selected_output: 0,
                history: false,
                result_fraction: None,
            }),
        });
        self.active = id;
        self.focus_editor = Some(id);
    }

    fn active_tab(&self) -> Option<&Tab> {
        self.tabs.iter().find(|tab| tab.id == self.active)
    }

    fn active_query(&mut self) -> Option<&mut Query> {
        self.tabs
            .iter_mut()
            .find(|tab| tab.id == self.active)
            .and_then(|tab| {
                if let Content::Query(query) = &mut tab.content {
                    Some(query)
                } else {
                    None
                }
            })
    }

    fn notice(&mut self, message: impl Into<String>, error: bool) {
        self.notice = Some((message.into(), error));
    }

    fn save_settings(&mut self, ctx: &Context, mut settings: Preferences) -> Result<(), String> {
        settings.normalize();
        settings.save()?;
        ctx.set_zoom_factor(f32::from(settings.zoom) / 100.0);
        self.history.truncate(settings.history_limit);
        if settings.language != self.settings.language {
            locale::set(settings.language);
            self.notice = None;
            for tab in &mut self.tabs {
                if matches!(&tab.content, Content::Query(query) if query.path.is_none()) {
                    let id = tab.id;
                    tab.name = msg!("Query {id}", "查询 {id}");
                }
            }
        }
        if settings.theme != self.settings.theme || settings.accent != self.settings.accent {
            style::apply(ctx, settings.theme, settings.accent);
        }
        self.settings = settings;
        ctx.request_repaint();
        Ok(())
    }

    fn change_view(&mut self, ctx: &Context, change: menu::View) {
        let mut draft = self.settings.clone();
        match change {
            menu::View::Sidebar => draft.sidebar = !draft.sidebar,
            menu::View::Wrap => draft.editor.wrap = !draft.editor.wrap,
            menu::View::LineNumbers => draft.editor.line_numbers = !draft.editor.line_numbers,
            menu::View::Zoom(delta) => draft.zoom = draft.zoom.saturating_add_signed(delta),
            menu::View::ResetZoom => draft.zoom = 100,
            menu::View::Fullscreen => {
                let full = ctx.input(|input| input.viewport().fullscreen.unwrap_or(false));
                ctx.send_viewport_cmd(ViewportCommand::Fullscreen(!full));
                return;
            }
        }
        if let Err(error) = self.save_settings(ctx, draft) {
            self.notice(
                msg!("Could not save settings: {error}", "无法保存设置：{error}"),
                true,
            );
        }
    }

    fn get_profile(&self, id: &str) -> Option<&Profile> {
        self.profiles.iter().find(|profile| profile.id == id)
    }

    fn connect(&mut self, ctx: &Context, profile: Profile, password: String) {
        let id = profile.id.clone();
        if self.sessions.contains_key(&id) {
            return;
        }
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == self.active)
            && matches!(tab.content, Content::Query(_))
            && !tab
                .profile
                .as_ref()
                .is_some_and(|id| self.sessions.contains_key(id))
        {
            tab.profile = Some(id.clone());
        }
        self.preferred = Some(id.clone());
        self.sessions.insert(
            id,
            Session {
                default_schema: (!profile.database.is_empty()).then(|| profile.database.clone()),
                columns: HashMap::new(),
                workers: db::Workers::new(&profile, password, ctx.clone()),
                info: None,
                running: None,
                cancelling: false,
                schemas: Load::Loading,
                expanded: HashSet::new(),
                groups: HashMap::new(),
            },
        );
        self.notice(
            msg!("Connecting to {}…", "正在连接 {}…", profile.name),
            false,
        );
    }

    fn persist(&mut self, profiles: Vec<Profile>) -> Result<(), String> {
        if self.profile_read_failed {
            return Err(msg!(
                "Fix the saved connections file and restart Dockline SQL. {}",
                "请修复连接配置文件后重新启动 Dockline SQL。{}",
                profiles::path().display()
            ));
        }
        profiles::save(&profiles)?;
        self.profiles = profiles;
        Ok(())
    }

    fn save_profile(
        &mut self,
        mut profile: Profile,
        password: Option<&str>,
        remember: bool,
    ) -> Result<Profile, String> {
        let previous = profile.credential_id.take();
        profile.credential_id = if !remember {
            None
        } else if let Some(password) = password {
            let credential = format!("{}-{}", std::process::id(), profiles::new_id());
            Some(profiles::store_password(&credential, password)?)
        } else {
            previous.clone()
        };
        let changed = profile.credential_id != previous;
        let mut list = self.profiles.clone();
        if let Some(existing) = list.iter_mut().find(|item| item.id == profile.id) {
            *existing = profile.clone();
        } else {
            list.push(profile.clone());
        }
        if let Err(error) = self.persist(list) {
            if changed
                && let Some(credential) = &profile.credential_id
                && let Err(cleanup) = profiles::forget_password(credential)
            {
                return Err(msg!(
                    "{error}. Could not remove the new Windows credential: {cleanup}",
                    "{error}。无法删除新建的 Windows 凭据：{cleanup}"
                ));
            }
            return Err(error);
        }
        if changed
            && let Some(previous) = previous
            && let Err(error) = profiles::forget_password(&previous)
        {
            self.notice(
                msg!(
                    "Could not remove the old Windows credential: {error}",
                    "无法删除旧的 Windows 凭据：{error}"
                ),
                true,
            );
        }
        Ok(profile)
    }

    fn remove_profile(&mut self, id: &str) {
        let credential = self
            .get_profile(id)
            .and_then(|profile| profile.credential_id.clone());
        let mut list = self.profiles.clone();
        list.retain(|p| p.id != id);
        match self.persist(list) {
            Ok(()) => {
                for tab in &mut self.tabs {
                    if tab.profile.as_deref() == Some(id) {
                        tab.profile = None;
                    }
                }
                self.tabs.retain(|tab| {
                    !matches!(tab.content, Content::Object(_)) || tab.profile.is_some()
                });
                if self.active_tab().is_none() {
                    self.active = self.tabs.last().map_or(0, |tab| tab.id);
                }
                if self.preferred.as_deref() == Some(id) {
                    self.preferred = self.profiles.first().map(|p| p.id.clone());
                }
                match credential
                    .as_deref()
                    .map_or(Ok(()), profiles::forget_password)
                {
                    Ok(()) => self.notice(tr("Connection removed"), false),
                    Err(error) => self.notice(
                        msg!(
                            "Could not remove the Windows credential: {error}",
                            "无法删除 Windows 凭据：{error}"
                        ),
                        true,
                    ),
                }
            }
            Err(error) => self.notice(
                msg!(
                    "Could not save connections: {error}",
                    "无法保存连接：{error}"
                ),
                true,
            ),
        }
    }

    fn process_events(&mut self) {
        let events: Vec<_> = self
            .sessions
            .iter()
            .flat_map(|(id, session)| {
                session
                    .workers
                    .events
                    .try_iter()
                    .map(|event| (id.clone(), event))
                    .collect::<Vec<_>>()
            })
            .collect();
        for (id, event) in events {
            let name = self
                .get_profile(&id)
                .map_or_else(|| id.clone(), |p| p.name.clone());
            let Some(session) = self.sessions.get_mut(&id) else {
                continue;
            };
            match event {
                db::Event::Lookup { request, result } => self.lookup_finished(id, request, result),
                db::Event::ColumnNames {
                    schema,
                    table,
                    result,
                } => {
                    if let Some(slot) = session.columns.get_mut(&(schema, table)) {
                        *slot = result.into();
                    }
                }
                db::Event::Connected(Ok(info)) => {
                    let _ = session.workers.browse.send(db::Browse::Schemas);
                    let version = &info.version;
                    self.notice = Some((
                        msg!(
                            "Connected to {name} · MySQL {version}",
                            "已连接 {name} · MySQL {version}"
                        ),
                        false,
                    ));
                    session.info = Some(info);
                    if let Some(tab) = self.tabs.iter_mut().find(|t| {
                        t.id == self.active
                            && t.profile.is_none()
                            && matches!(t.content, Content::Query(_))
                    }) {
                        tab.profile = Some(id.clone());
                    }
                }
                db::Event::Connected(Err(error)) => {
                    self.sessions.remove(&id);
                    self.notice(
                        msg!(
                            "Connection failed · {name}: {}",
                            "连接失败 · {name}：{}",
                            error.message
                        ),
                        true,
                    );
                }
                db::Event::Schemas(result) => {
                    session.schemas = result.into();
                    if let Load::Ready(schemas) = &session.schemas {
                        session.expanded.retain(|schema| schemas.contains(schema));
                        session.groups.retain(|schema, _| schemas.contains(schema));
                        for (schema, groups) in &mut session.groups {
                            for (&kind, group) in groups {
                                request_objects(&session.workers, schema, kind, group);
                            }
                        }
                    }
                }
                db::Event::Objects {
                    schema,
                    kind,
                    result,
                } => {
                    if let Some(group) = session
                        .groups
                        .get_mut(&schema)
                        .and_then(|groups| groups.get_mut(&kind))
                    {
                        group.objects = Some(result.into());
                    }
                }
                db::Event::Inspected { tab, kind, result } => {
                    if let Some(Tab {
                        content: Content::Object(inspector),
                        ..
                    }) = self.tabs.iter_mut().find(|entry| entry.id == tab)
                    {
                        inspector.results.insert(kind, result.into());
                        inspector.selections.remove(&kind);
                    }
                }
                db::Event::Cancelled(result) => {
                    session.cancelling = false;
                    if let Err(error) = result {
                        self.notice(
                            msg!("Could not cancel query: {error}", "无法取消查询：{error}"),
                            true,
                        );
                    }
                }
                db::Event::Executed { tab, report } => {
                    session.running = None;
                    let error = report.failure.is_some();
                    let disconnect = report
                        .failure
                        .as_ref()
                        .is_some_and(|error| error.disconnected);
                    if let Some(sql) = self.last_sql.remove(&id) {
                        if !error && let Some(schema) = crate::sql::completion::last_use(&sql) {
                            session.default_schema = Some(schema);
                        }
                        let reopen = sql.len() <= 128 * 1024;
                        let sql = if reopen {
                            sql
                        } else {
                            format!("{}…", sql.chars().take(400).collect::<String>())
                        };
                        self.history.push_front(History {
                            profile_id: id.clone(),
                            connection: name.clone(),
                            sql,
                            elapsed: report.elapsed,
                            error,
                            reopen,
                        });
                        self.history.truncate(self.settings.history_limit);
                    }
                    self.notice = Some((
                        if disconnect {
                            msg!(
                                "Disconnected from {name} · Reconnect to start a new session",
                                "已断开与 {name} 的连接 · 重新连接以开启新会话"
                            )
                        } else if error {
                            msg!("Query returned an error · {name}", "查询失败 · {name}")
                        } else {
                            msg!(
                                "Query completed · {} · {name}",
                                "查询完成 · {} · {name}",
                                workspace::elapsed(report.elapsed)
                            )
                        },
                        error,
                    ));
                    if let Some(Tab {
                        content: Content::Query(query),
                        ..
                    }) = self.tabs.iter_mut().find(|entry| entry.id == tab)
                    {
                        query.selected_output = report
                            .outputs
                            .iter()
                            .position(|out| matches!(out, db::Output::Grid(_)))
                            .unwrap_or_default();
                        query.report = Some(report);
                        query.selections.clear();
                        query.history = false;
                    }
                    if disconnect {
                        self.disconnect(&id);
                    }
                }
            }
        }
    }

    fn disconnect(&mut self, id: &str) {
        self.sessions.remove(id);
        if self.lookup.as_ref().is_some_and(|job| job.profile == id) {
            self.lookup = None;
        }
        for tab in &mut self.tabs {
            if tab.profile.as_deref() == Some(id)
                && let Content::Object(inspector) = &mut tab.content
            {
                inspector
                    .results
                    .retain(|_, value| !matches!(value, Load::Loading));
            }
        }
    }

    fn run(&mut self, ctx: &Context) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let Content::Query(query) = &tab.content else {
            return;
        };
        let Some(id) = tab.profile.clone() else {
            return;
        };
        let tab_id = tab.id;
        let Some(session) = self
            .sessions
            .get(&id)
            .filter(|s| s.info.is_some() && s.running.is_none() && !s.cancelling)
        else {
            return;
        };
        let sql = editor::selection(ctx, tab_id, &query.sql);
        if sql.trim().is_empty() {
            return;
        }
        if session
            .workers
            .query
            .send(db::Run {
                tab: tab_id,
                sql: sql.clone(),
                row_limit: self.settings.results.query_rows,
            })
            .is_err()
        {
            self.disconnect(&id);
            self.notice(tr("The query session ended. Reconnect to run SQL."), true);
            return;
        }
        if let Some(session) = self.sessions.get_mut(&id) {
            session.running = Some(tab_id);
        }
        self.last_sql.insert(id, sql);
        if let Some(query) = self.active_query() {
            query.history = false;
        }
        self.notice(tr("Running query…"), false);
    }

    fn open_file(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter(tr("SQL files"), &["sql"])
            .pick_file()
        else {
            return;
        };
        let result = fs::metadata(&path).and_then(|meta| {
            if meta.len() > SQL_FILE_LIMIT {
                return Err(std::io::Error::other(tr("SQL files are limited to 4 MiB.")));
            }
            fs::read(&path)
        });
        match result {
            Ok(bytes) => {
                match std::str::from_utf8(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes)) {
                    Ok(sql) => self.new_query(
                        sql.replace("\r\n", "\n"),
                        self.preferred.clone(),
                        Some(path),
                    ),
                    Err(_) => {
                        self.notice(tr("Could not open SQL file. Save it in UTF-8 first."), true)
                    }
                }
            }
            Err(error) => self.notice(
                msg!(
                    "Could not open SQL file: {error}",
                    "无法打开 SQL 文件：{error}"
                ),
                true,
            ),
        }
    }

    fn save_file(&mut self, as_new: bool) {
        let name = self
            .active_tab()
            .map(|t| t.name.clone())
            .unwrap_or_default();
        let Some(query) = self.active_query() else {
            return;
        };
        let path = if as_new { None } else { query.path.clone() }.or_else(|| {
            let filename = if name.ends_with(".sql") {
                name
            } else {
                format!("{name}.sql")
            };
            rfd::FileDialog::new()
                .add_filter(tr("SQL files"), &["sql"])
                .set_file_name(filename)
                .save_file()
        });
        let Some(path) = path else {
            return;
        };
        match fs::write(&path, &query.sql) {
            Ok(()) => {
                query.path = Some(path.clone());
                query.dirty = false;
                if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == self.active) {
                    tab.name = path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                }
                self.notice(msg!("Saved {}", "已保存 {}", path.display()), false);
            }
            Err(error) => self.notice(
                msg!(
                    "Could not save SQL file: {error}",
                    "无法保存 SQL 文件：{error}"
                ),
                true,
            ),
        }
    }

    fn export(&mut self) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let grid = match &tab.content {
            Content::Query(query) => match query
                .report
                .as_ref()
                .and_then(|report| report.outputs.get(query.selected_output))
            {
                Some(db::Output::Grid(grid)) => grid,
                _ => return,
            },
            Content::Object(inspector) => match inspector.results.get(&inspector.kind) {
                Some(Load::Ready(grid)) => grid,
                _ => return,
            },
        };
        let Some(path) = rfd::FileDialog::new()
            .add_filter(tr("Comma-separated values"), &["csv"])
            .set_file_name("results.csv")
            .save_file()
        else {
            return;
        };
        let result = (|| -> Result<(), csv::Error> {
            let mut file = fs::File::create(&path)?;
            if self.settings.results.csv_bom {
                file.write_all(b"\xEF\xBB\xBF")?;
            }
            let mut writer = csv::Writer::from_writer(file);
            writer.write_record(&grid.columns)?;
            for row in &grid.rows {
                writer.write_record(row.iter().map(|cell| {
                    if matches!(cell, db::Cell::Null) && !self.settings.results.csv_null_literal {
                        ""
                    } else {
                        cell.text()
                    }
                }))?;
            }
            writer.flush()?;
            Ok(())
        })();
        match result {
            Ok(()) => self.notice(
                msg!(
                    "Exported {} rows to {}",
                    "已导出 {} 行到 {}",
                    grid.rows.len(),
                    path.display()
                ),
                false,
            ),
            Err(error) => self.notice(
                msg!("Could not export results: {error}", "无法导出结果：{error}"),
                true,
            ),
        }
    }

    fn open_object(&mut self, profile: String, object: db::SchemaObject, definition: bool) {
        self.lookup = None;
        if let Some((tab, kind)) = self.tabs.iter().find_map(|tab| match &tab.content {
            Content::Object(inspector)
                if tab.profile.as_deref() == Some(&profile) && inspector.object == object =>
            {
                Some((tab.id, inspector.kind))
            }
            _ => None,
        }) {
            self.active = tab;
            self.inspect(
                if definition {
                    db::Inspection::Definition
                } else {
                    kind
                },
                false,
            );
            return;
        }
        let id = self.next;
        self.next += 1;
        let kind = if definition || !object.kind.has_rows() {
            db::Inspection::Definition
        } else {
            db::Inspection::Columns
        };
        self.tabs.push(Tab {
            id,
            name: object.name.clone(),
            profile: Some(profile),
            content: Content::Object(Inspector {
                object,
                kind,
                results: HashMap::new(),
                selections: HashMap::new(),
            }),
        });
        self.active = id;
        self.inspect(kind, false);
    }

    fn lookup_definition(&mut self, tab: u64, mut object: db::ObjectLookup) {
        if self.active != tab || self.dialog.is_some() {
            return;
        }
        let Some(profile) = self.active_tab().and_then(|t| t.profile.clone()) else {
            self.notice(
                tr("Select a MySQL connection to view this definition."),
                true,
            );
            return;
        };
        let Some(session) = self.sessions.get(&profile).filter(|s| s.info.is_some()) else {
            self.notice(tr("Connect to MySQL to view this definition."), true);
            return;
        };
        if object.schema.is_none() {
            object.schema = session.default_schema.clone();
        }
        self.next_lookup += 1;
        let request = self.next_lookup;
        let name = object.schema.as_ref().map_or_else(
            || object.name.clone(),
            |schema| format!("{schema}.{}", object.name),
        );
        if session
            .workers
            .browse
            .send(db::Browse::Lookup { request, object })
            .is_err()
        {
            self.notice(tr("The metadata connection ended."), true);
            return;
        }
        self.lookup = Some(PendingLookup {
            request,
            tab,
            profile,
            name,
        });
    }

    fn lookup_finished(
        &mut self,
        profile: String,
        request: u64,
        result: Result<Vec<db::SchemaObject>, db::Failure>,
    ) {
        if !self
            .lookup
            .as_ref()
            .is_some_and(|job| job.request == request && job.profile == profile)
        {
            return;
        }
        let job = self.lookup.take().unwrap();
        if self.active != job.tab
            || self.dialog.is_some()
            || self.active_tab().and_then(|t| t.profile.as_deref()) != Some(profile.as_str())
        {
            return;
        }
        let mut objects = match result {
            Ok(objects) => objects,
            Err(error) => {
                self.notice(error.message, true);
                return;
            }
        };
        match objects.len() {
            0 => self.notice(
                msg!(
                    "No visible database object named {}",
                    "找不到可见的数据库对象 {}",
                    job.name
                ),
                true,
            ),
            1 => {
                self.open_object(profile, objects.pop().unwrap(), true);
            }
            _ => {
                self.dialog = Some(Dialog::ChooseObject {
                    profile,
                    name: job.name,
                    objects,
                });
            }
        }
    }

    fn inspect(&mut self, kind: db::Inspection, refresh: bool) {
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == self.active) else {
            return;
        };
        let Content::Object(inspector) = &mut tab.content else {
            return;
        };
        if !kind.supported_by(inspector.object.kind) {
            return;
        }
        inspector.kind = kind;
        if matches!(inspector.results.get(&kind), Some(Load::Loading))
            || (inspector.results.contains_key(&kind) && !refresh)
        {
            return;
        }
        let Some(session) = tab
            .profile
            .as_ref()
            .and_then(|id| self.sessions.get(id))
            .filter(|s| s.info.is_some())
        else {
            return;
        };
        if session
            .workers
            .browse
            .send(db::Browse::Inspect {
                tab: tab.id,
                object: inspector.object.clone(),
                kind,
                preview_limit: self.settings.results.preview_rows,
            })
            .is_ok()
        {
            inspector.results.insert(kind, Load::Loading);
        }
    }

    fn close_tab(&mut self, id: u64) {
        if let Some(index) = self.tabs.iter().position(|tab| tab.id == id) {
            self.tabs.remove(index);
            if self.active == id {
                self.active = self
                    .tabs
                    .get(index.min(self.tabs.len().saturating_sub(1)))
                    .map_or(0, |t| t.id);
            }
        }
    }

    fn action(&mut self, ctx: &Context, action: Action) {
        match action {
            Action::ConnectionForm => {
                let mut profile = Profile::default();
                profile.set_tls_mode(self.settings.default_tls);
                self.dialog = Some(Dialog::Connection(Box::new(dialog::Connection::new(
                    profile,
                    false,
                    self.settings.remember_password,
                ))))
            }
            Action::Edit(id) => {
                if let Some(profile) = self.get_profile(&id) {
                    self.dialog = Some(Dialog::Connection(Box::new(dialog::Connection::new(
                        profile.clone(),
                        false,
                        false,
                    ))));
                }
            }
            Action::Connect(id) => {
                if self.sessions.contains_key(&id) {
                    return;
                }
                if let Some(profile) = self.get_profile(&id).cloned() {
                    if let Some(credential) = &profile.credential_id
                        && let Ok(password) = profiles::password(credential)
                    {
                        self.connect(ctx, profile, password);
                    } else {
                        self.dialog = Some(Dialog::Connection(Box::new(dialog::Connection::new(
                            profile,
                            true,
                            self.settings.remember_password,
                        ))));
                    }
                }
            }
            Action::Disconnect(id) => {
                if self
                    .sessions
                    .get(&id)
                    .is_some_and(|s| s.running.is_none() && !s.cancelling)
                {
                    self.disconnect(&id);
                    self.notice(tr("Disconnected"), false);
                }
            }
            Action::Remove(id) => self.dialog = Some(Dialog::Remove(id)),
            Action::Refresh(id) => {
                if let Some(session) = self.sessions.get_mut(&id)
                    && session.info.is_some()
                    && !matches!(session.schemas, Load::Loading)
                {
                    session.columns.clear();
                    session.schemas = if session.workers.browse.send(db::Browse::Schemas).is_ok() {
                        Load::Loading
                    } else {
                        Load::Error(tr("The catalog session is unavailable.").into())
                    };
                }
            }
            Action::Schema(id, schema) => {
                if let Some(session) = self.sessions.get_mut(&id)
                    && !session.expanded.remove(&schema)
                {
                    session.expanded.insert(schema);
                }
            }
            Action::ToggleCategory(id, schema, kind) => {
                if let Some(session) = self.sessions.get_mut(&id) {
                    let group = session
                        .groups
                        .entry(schema.clone())
                        .or_default()
                        .entry(kind)
                        .or_default();
                    group.expanded = !group.expanded;
                    if group.expanded && !matches!(group.objects, Some(Load::Ready(_))) {
                        request_objects(&session.workers, &schema, kind, group);
                    }
                }
            }
            Action::RefreshCategory(id, schema, kind) => {
                if let Some(session) = self.sessions.get_mut(&id) {
                    if kind.has_rows() {
                        session.columns.retain(|(db, _), _| db != &schema);
                    }
                    let group = session
                        .groups
                        .entry(schema.clone())
                        .or_default()
                        .entry(kind)
                        .or_default();
                    group.expanded = true;
                    request_objects(&session.workers, &schema, kind, group);
                }
            }
            Action::Metadata(id, need) => {
                if let Some(session) = self.sessions.get_mut(&id) {
                    suggestions::load(session, need);
                }
            }
            Action::OpenObject(profile, object) => self.open_object(profile, object, false),
            Action::OpenDefinition(profile, object) => self.open_object(profile, object, true),
            Action::LookupDefinition(tab, object) => self.lookup_definition(tab, object),
            Action::Inspect(kind, refresh) => self.inspect(kind, refresh),
            Action::NewQuery => self.new_query(String::new(), self.preferred.clone(), None),
            Action::EditSql(command) => {
                let tab = self.active;
                if let Some(query) = self.active_query() {
                    editor::command(ctx, tab, query, command);
                }
            }
            Action::View(change) => self.change_view(ctx, change),
            Action::Settings => {
                self.dialog = Some(Dialog::Settings {
                    draft: self.settings.clone(),
                    error: None,
                    page: dialog::SettingsPage::Appearance,
                })
            }
            Action::Language(language) => {
                let mut settings = self.settings.clone();
                settings.language = language;
                if let Err(error) = self.save_settings(ctx, settings) {
                    self.notice(
                        msg!("Could not save settings: {error}", "无法保存设置：{error}"),
                        true,
                    );
                }
            }
            Action::Theme(theme) => {
                let mut settings = self.settings.clone();
                settings.theme = theme;
                if let Err(error) = self.save_settings(ctx, settings) {
                    self.notice(
                        msg!("Could not save settings: {error}", "无法保存设置：{error}"),
                        true,
                    );
                }
            }
            Action::Find => {
                if self.active_query().is_some() {
                    self.dialog = Some(Dialog::Find {
                        term: self.last_find.clone(),
                        match_case: self.find_match_case,
                        missed: false,
                        focus: true,
                    });
                }
            }
            Action::Shortcuts => self.dialog = Some(Dialog::Shortcuts),
            Action::Exit => ctx.send_viewport_cmd(ViewportCommand::Close),
            Action::QueryWith(profile, sql) => self.new_query(sql, Some(profile), None),
            Action::OpenFile => self.open_file(),
            Action::SaveFile(as_new) => self.save_file(as_new),
            Action::Activate(id) => {
                self.active = id;
                if let Some(profile) = self.active_tab().and_then(|tab| tab.profile.clone()) {
                    self.preferred = Some(profile);
                }
            }
            Action::Close(id) => {
                if self.tabs.iter().any(|tab| {
                    tab.id == id && matches!(&tab.content, Content::Query(query) if query.dirty)
                }) {
                    self.dialog = Some(Dialog::Close(id));
                } else {
                    self.close_tab(id);
                }
            }
            Action::Bind(profile) => {
                let Some(tab) = self
                    .tabs
                    .iter_mut()
                    .find(|tab| tab.id == self.active && matches!(tab.content, Content::Query(_)))
                else {
                    return;
                };
                if tab
                    .profile
                    .as_ref()
                    .and_then(|id| self.sessions.get(id))
                    .is_some_and(|session| session.running == Some(tab.id))
                {
                    return;
                }
                tab.profile = Some(profile.clone());
                self.preferred = Some(profile);
            }
            Action::Run => self.run(ctx),
            Action::Cancel(id) => {
                if let Some(session) = self.sessions.get_mut(&id)
                    && let Some(info) = &session.info
                    && info.can_cancel()
                    && session.running.is_some()
                    && !session.cancelling
                {
                    session.cancelling = true;
                    session.workers.cancel(info.clone());
                }
            }
            Action::Export => self.export(),
            Action::Cell(label, value) => self.dialog = Some(Dialog::Cell { label, value }),
        }
    }
}

fn request_objects(
    workers: &db::Workers,
    schema: &str,
    kind: db::ObjectKind,
    group: &mut ObjectGroup,
) {
    if !matches!(group.objects, Some(Load::Loading)) {
        group.objects = Some(
            if workers
                .browse
                .send(db::Browse::Objects {
                    schema: schema.into(),
                    kind,
                })
                .is_ok()
            {
                Load::Loading
            } else {
                Load::Error(tr("The catalog session is unavailable.").into())
            },
        );
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        locale::set(self.settings.language);
        style::sync(ctx, self.settings.accent);
        self.process_events();
        if ctx.input(|input| input.viewport().close_requested())
            && !self.allow_exit
            && (self
                .tabs
                .iter()
                .any(|tab| matches!(&tab.content, Content::Query(query) if query.dirty))
                || self
                    .sessions
                    .values()
                    .any(|s| s.running.is_some() || s.cancelling))
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.dialog = Some(Dialog::Exit);
        }

        if self.dialog.is_none() {
            for (mods, key, action) in [
                (Modifiers::CTRL, Key::Enter, Action::Run),
                (Modifiers::CTRL, Key::T, Action::NewQuery),
                (Modifiers::CTRL, Key::W, Action::Close(self.active)),
                (Modifiers::CTRL, Key::O, Action::OpenFile),
                (Modifiers::CTRL, Key::Comma, Action::Settings),
                (Modifiers::CTRL, Key::F, Action::Find),
                (Modifiers::CTRL, Key::B, Action::View(menu::View::Sidebar)),
                (Modifiers::ALT, Key::Z, Action::View(menu::View::Wrap)),
                (
                    Modifiers::CTRL,
                    Key::Plus,
                    Action::View(menu::View::Zoom(10)),
                ),
                (
                    Modifiers::CTRL,
                    Key::Equals,
                    Action::View(menu::View::Zoom(10)),
                ),
                (
                    Modifiers::CTRL,
                    Key::Minus,
                    Action::View(menu::View::Zoom(-10)),
                ),
                (
                    Modifiers::CTRL,
                    Key::Num0,
                    Action::View(menu::View::ResetZoom),
                ),
                (
                    Modifiers::NONE,
                    Key::F11,
                    Action::View(menu::View::Fullscreen),
                ),
                (
                    Modifiers::CTRL | Modifiers::SHIFT,
                    Key::S,
                    Action::SaveFile(true),
                ),
                (Modifiers::CTRL, Key::S, Action::SaveFile(false)),
            ] {
                if ctx.input_mut(|input| input.consume_key(mods, key)) {
                    self.action(ctx, action);
                }
            }
        }

        let mut actions = Vec::new();
        menu::show(ctx, self, &mut actions);
        if self.settings.status_bar {
            workspace::footer(ctx, self);
        }
        if self.settings.sidebar {
            sidebar::show(ctx, self, &mut actions);
        }
        workspace::show(ctx, self, &mut actions);
        for action in actions {
            self.action(ctx, action);
        }
        dialog::show(ctx, self);
    }
}

#[cfg(all(test, windows))]
#[test]
#[ignore = "requires Windows credential access and an empty DOCKLINE_CONFIG_DIR"]
fn saved_connection_and_preferences_survive_reopening() {
    assert!(std::env::var_os("DOCKLINE_CONFIG_DIR").is_some());
    assert!(!profiles::path().exists());
    assert!(!profiles::path().with_file_name("settings.json").exists());
    let ctx = Context::default();
    let mut app = App::new(&ctx);
    let fake = "fixture-口令-2026";
    let profile = Profile::default();
    let saved = app.save_profile(profile, Some(fake), true).unwrap();
    let credential = saved.credential_id.clone().unwrap();
    let mut settings = app.settings.clone();
    settings.zoom = 125;
    settings.editor.wrap = true;
    settings.results.query_rows = 64;
    settings.language = Language::SimplifiedChinese;
    settings.theme = ThemeSetting::Dark;
    settings.accent = crate::preferences::Accent::Purple;
    settings.results.row_height = 36;
    settings.history_limit = 120;
    settings.system_schemas = false;
    settings.results.csv_bom = true;
    app.save_settings(&ctx, settings.clone()).unwrap();
    settings.results.copy_headers = true;
    app.save_settings(&ctx, settings.clone()).unwrap();
    drop(app);

    let ctx = Context::default();
    let mut app = App::new(&ctx);
    let profile = app.get_profile(&saved.id).unwrap().clone();
    let stored = profiles::password(profile.credential_id.as_deref().unwrap());
    let serialized = std::fs::read_to_string(profiles::path()).unwrap();
    let retained = app.save_profile(profile, None, true).unwrap();
    app.save_profile(retained.clone(), None, false).unwrap();
    assert_eq!(retained.credential_id.as_deref(), Some(credential.as_str()));
    assert_eq!(stored.unwrap(), fake);
    assert!(!serialized.contains(fake));
    assert!(profiles::password(&credential).is_err());
    assert!(profiles::load().unwrap()[0].credential_id.is_none());
    assert_eq!(app.settings, settings);
    assert_eq!(tr("Settings"), "设置");
    assert_eq!(app.tabs[0].name, "查询 1");
    assert_eq!(ctx.theme(), Theme::Dark);
    assert_eq!(style::palette().accent, style::rgb(0xDBC5FF));

    app.action(&ctx, Action::Edit(saved.id));
    assert!(matches!(app.dialog, Some(Dialog::Connection(_))));
    app.action(&ctx, Action::Settings);
    fn contains_text(shape: &Shape, label: &str) -> bool {
        match shape {
            Shape::Text(text) => text.galley.text() == label,
            Shape::Vec(shapes) => shapes.iter().any(|shape| contains_text(shape, label)),
            _ => false,
        }
    }
    let render = |app: &mut App| {
        ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1024.0, 768.0))),
                ..Default::default()
            },
            |ctx| {
                assert!(
                    ctx.fonts_mut(|f| f.has_glyphs(&FontId::proportional(14.0), "文件设置外观"))
                );
                let mut actions = Vec::new();
                menu::show(ctx, app, &mut actions);
                workspace::show(ctx, app, &mut actions);
                dialog::show(ctx, app);
            },
        )
    };
    render(&mut app);
    let output = render(&mut app);
    for label in ["文件", "设置", "外观", "主题色", "查询 1", "结果"] {
        assert!(
            output.shapes.iter().any(|s| contains_text(&s.shape, label)),
            "{label}"
        );
    }
}
