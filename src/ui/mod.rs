use locale::{msg, tr};
mod ai_panel;
#[cfg(windows)]
mod chrome;
mod console;
mod dialog;
mod editor;
mod edits;
mod grid;
mod import_dialog;
mod locale;
mod menu;
mod monitor;
mod sidebar;
mod style;
mod suggestions;
mod table_editor;
mod users;
mod workspace;

use crate::{
    ai, db,
    preferences::{
        AiEngine, Language, LocalAgentKind, Preferences, Theme as ThemeSetting, ThinkingEffort,
    },
    profiles::{self, Profile},
    session_store, updater,
};
use eframe::egui::*;
use std::{
    collections::{HashMap, HashSet, VecDeque, hash_map::DefaultHasher},
    fs,
    hash::{Hash, Hasher},
    path::PathBuf,
    sync::{atomic::Ordering, mpsc},
    time::Duration,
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
            Err(error) => Self::Error(error.display_text()),
        }
    }
}

struct Session {
    default_schema: Option<String>,
    columns: HashMap<(String, String), Load<Vec<db::ColumnInfo>>>,
    expanded_tables: HashSet<(String, String)>,
    workers: db::Workers,
    info: Option<db::SessionInfo>,
    running: Option<u64>,
    cancelling: bool,
    in_transaction: bool,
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
    last_executed_sql: Option<String>,
    path: Option<PathBuf>,
    dirty: bool,
    report: Option<db::RunReport>,
    selected_output: usize,
    history: bool,
    result_fraction: Option<f32>,
    server_page: usize,
    server_page_size: Option<usize>,
    total_row_count: Option<u64>,
    counting_rows: bool,
    page_jump: String,
}

struct Inspector {
    selections: HashMap<db::Inspection, grid::Selection>,
    object: db::SchemaObject,
    kind: db::Inspection,
    results: HashMap<db::Inspection, Load<db::Grid>>,
    data_filter: String,
    data_order: String,
    data_page: usize,
    data_page_size: Option<usize>,
    edits: edits::TableEdits,
}

enum Content {
    Query(Query),
    Object(Inspector),
    Console(console::Console),
    Monitor(monitor::Monitor),
    Users(users::UsersView),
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
    timestamp: u64,
}

enum Dialog {
    Connection(Box<dialog::Connection>),
    Remove(String),
    Close(u64),
    Exit,
    Settings {
        draft: Box<Preferences>,
        error: Option<String>,
        page: dialog::SettingsPage,
        ai: Box<dialog::AiSettingsDraft>,
    },
    Shortcuts,
    About,
    Update(Box<dialog::UpdateDialog>),
    EditSchema {
        state: table_editor::SchemaEditState,
        error: Option<String>,
    },
    EditTable {
        state: Box<table_editor::TableEditState>,
        error: Option<String>,
    },
    Cell {
        label: String,
        value: String,
        pretty: bool,
    },
    EditCell {
        tab: u64,
        row: usize,
        col: usize,
        column_name: String,
        value: String,
        is_null: bool,
    },
    InsertRow {
        tab: u64,
        columns: Vec<String>,
        values: Vec<(bool, String)>,
    },
    ReviewEdits {
        tab: u64,
        profile: String,
        sql: String,
    },
    ConfirmSql {
        tab: u64,
        profile_id: String,
        connection_name: String,
        reason: &'static str,
        sql: String,
    },
    Export {
        format: db::ExportFormat,
        full_query: bool,
        can_stream: bool,
    },
    Import(Box<import_dialog::ImportDialog>),
    ChooseObject {
        profile: String,
        name: String,
        objects: Vec<db::SchemaObject>,
    },
}

enum Action {
    ConnectionForm,
    Edit(String),
    DuplicateConnection(String),
    OpenMonitor(String, db::MonitorKind),
    RefreshMonitor(u64),
    KillProcess {
        tab: u64,
        process_id: u64,
        query_only: bool,
    },
    SetServerVariable {
        tab: u64,
        name: String,
        value: String,
        global: bool,
    },
    OpenUsers(String),
    RefreshUsers(u64),
    LoadAccountGrants {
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
    Connect(String),
    Disconnect(String),
    Remove(String),
    Refresh(String),
    ToggleConnectionFold(String),
    ToggleConnectionGroup(String),
    TogglePinConnection(String),
    CollapseAll(Option<String>),
    ToggleTableExpand(String, String, String),
    UseSchema(String, String),
    Schema(String, String),
    ToggleCategory(String, String, db::ObjectKind),
    RefreshCategory(String, String, db::ObjectKind),
    Metadata(String, suggestions::Need),
    OpenObject(String, db::SchemaObject),
    OpenDataPreview(String, db::SchemaObject),
    OpenDefinition(String, db::SchemaObject),
    EditSchema(String, String),
    EditObject(String, db::SchemaObject),
    CreateObjectTemplate(String, String, db::ObjectKind),
    LookupDefinition(u64, db::ObjectLookup),
    Inspect(db::Inspection, bool),
    NewQuery,
    DuplicateTab(u64),
    CloseOtherTabs(u64),
    CloseTabsRight(u64),
    CloseAllTabs,
    SwitchTab(isize),
    ToggleAutoLimit,
    QueryPage {
        tab: u64,
        page: usize,
        page_size: usize,
    },
    CountQueryRows(u64),
    EditSql(editor::Command),
    View(menu::View),
    Settings,
    OpenAiSettings,
    AiOpenInline,
    AiSendChat {
        tab: Option<u64>,
        prompt: String,
    },
    AiInlineGenerate {
        tab: u64,
        prompt: String,
    },
    AiCancel,
    AiApplySql {
        tab: u64,
        sql: String,
        mode: editor::AiApplyMode,
        close_inline: bool,
    },
    AiRunSql {
        tab: u64,
        sql: String,
    },
    AiSelectBackend {
        engine: AiEngine,
        agent: Option<LocalAgentKind>,
    },
    AiSelectModel(String),
    AiSelectThinking(ThinkingEffort),
    AiRefreshModels,
    Language(Language),
    Theme(ThemeSetting),
    Find,
    Replace,
    Shortcuts,
    CheckUpdates,
    About,
    Exit,
    QueryWith(String, String),
    OpenConsole(String, Option<String>),
    ConsoleSubmit(u64),
    InsertSql(String),
    OpenFile,
    SaveFile(bool),
    Activate(u64),
    Close(u64),
    Bind(String),
    Run,
    RunAll,
    Explain,
    Commit(String),
    Rollback(String),
    Cancel(String),
    Export,
    OpenImport {
        profile: String,
        schema: String,
        table: Option<String>,
    },
    Cell(String, String),
    EditCell(usize, usize),
    ToggleDeleteRow(usize),
    AddTableRow,
    ReviewTableEdits,
}

pub struct App {
    settings: Preferences,
    profiles: Vec<Profile>,
    profile_read_failed: bool,
    sessions: HashMap<String, Session>,
    collapsed_connections: HashSet<String>,
    collapsed_groups: HashSet<String>,
    tabs: Vec<Tab>,
    active: u64,
    next: u64,
    preferred: Option<String>,
    filter: String,
    history_filter: String,
    notice: Option<(String, bool)>,
    history: VecDeque<History>,
    last_sql: HashMap<String, String>,
    last_window_size: Option<(f32, f32)>,
    dialog: Option<Dialog>,
    allow_exit: bool,
    focus_editor: Option<u64>,
    next_lookup: u64,
    lookup: Option<PendingLookup>,
    about_icon: Option<TextureHandle>,
    startup_update_rx: Option<mpsc::Receiver<Result<updater::CheckStatus, String>>>,
    available_update: Option<updater::ReleaseInfo>,
    pending_table_refresh: Option<(String, String, String)>,
    ai_panel: ai_panel::AiPanelState,
}

struct PendingLookup {
    request: u64,
    tab: u64,
    profile: String,
    name: String,
}

impl App {
    pub fn new_with_files(ctx: &Context, files: Vec<PathBuf>) -> Self {
        let mut app = Self::new(ctx);
        for path in files {
            if path.is_file() {
                app.open_sql_path(path);
            }
        }
        app
    }

    pub fn new(ctx: &Context) -> Self {
        ctx.options_mut(|options| options.zoom_with_keyboard = false);
        let settings_result = Preferences::load();
        let settings = settings_result.as_ref().cloned().unwrap_or_default();
        style::apply_fonts(ctx, &settings.fonts);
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
            collapsed_connections: HashSet::new(),
            collapsed_groups: HashSet::new(),
            tabs: Vec::new(),
            active: 0,
            next: 1,
            filter: String::new(),
            history_filter: String::new(),
            history: VecDeque::new(),
            last_sql: HashMap::new(),
            last_window_size: None,
            dialog: None,
            allow_exit: false,
            focus_editor: None,
            next_lookup: 0,
            lookup: None,
            about_icon: None,
            startup_update_rx: None,
            available_update: None,
            pending_table_refresh: None,
            ai_panel: ai_panel::AiPanelState::default(),
        };
        if cfg!(not(test)) && app.settings.check_updates_on_startup {
            app.startup_update_rx = Some(updater::check_latest_async(ctx.clone()));
        }
        let saved = session_store::load();
        for item in saved.history.into_iter().take(app.settings.history_limit) {
            app.history.push_back(History {
                profile_id: item.profile_id,
                connection: item.connection,
                sql: item.sql,
                elapsed: std::time::Duration::from_millis(item.elapsed_ms),
                error: item.error,
                reopen: item.reopen,
                timestamp: item.timestamp,
            });
        }
        if app.settings.restore_workspace && !saved.tabs.is_empty() {
            let valid_profiles: HashSet<&str> =
                app.profiles.iter().map(|p| p.id.as_str()).collect();
            for tab in saved.tabs {
                let id = app.next;
                app.next += 1;
                let profile = tab
                    .profile
                    .filter(|p| valid_profiles.contains(p.as_str()))
                    .or_else(|| app.preferred.clone());
                let name = if tab.name.is_empty() {
                    msg!("Query {id}", "查询 {id}")
                } else {
                    tab.name
                };
                app.tabs.push(Tab {
                    id,
                    name,
                    profile,
                    content: Content::Query(Query {
                        selections: HashMap::new(),
                        assist: Box::default(),
                        sql: tab.sql,
                        last_executed_sql: None,
                        path: tab.path,
                        dirty: tab.dirty,
                        report: None,
                        selected_output: 0,
                        history: false,
                        result_fraction: tab.result_fraction,
                        server_page: 0,
                        server_page_size: None,
                        total_row_count: None,
                        counting_rows: false,
                        page_jump: String::new(),
                    }),
                });
            }
            app.active = app
                .tabs
                .get(saved.active_index.min(app.tabs.len().saturating_sub(1)))
                .map_or(0, |t| t.id);
        } else {
            app.new_query(
                "SELECT VERSION() AS mysql_version;\n".into(),
                app.preferred.clone(),
                None,
            );
        }
        app.focus_editor = None;
        app
    }

    fn about_icon_texture(&mut self, ctx: &Context) -> TextureHandle {
        self.about_icon
            .get_or_insert_with(|| {
                let image = ColorImage::from_rgba_unmultiplied([64, 64], crate::APP_ICON_RGBA);
                ctx.load_texture("dockline-about-icon", image, TextureOptions::LINEAR)
            })
            .clone()
    }

    fn start_update_check(&mut self, ctx: &Context, interactive: bool) {
        if interactive {
            if let Some(release) = self.available_update.clone() {
                self.dialog = Some(Dialog::Update(Box::new(dialog::UpdateDialog::Available(
                    release,
                ))));
            } else {
                self.dialog = Some(Dialog::Update(Box::new(dialog::UpdateDialog::Checking(
                    updater::check_latest_async(ctx.clone()),
                ))));
            }
        } else {
            self.startup_update_rx = Some(updater::check_latest_async(ctx.clone()));
        }
    }

    fn save_workspace(&self) {
        let mut saved_tabs = Vec::new();
        let mut active_index = 0usize;
        for tab in &self.tabs {
            if let Content::Query(q) = &tab.content {
                if tab.id == self.active {
                    active_index = saved_tabs.len();
                }
                saved_tabs.push(session_store::SavedTab {
                    name: tab.name.clone(),
                    profile: tab.profile.clone(),
                    sql: q.sql.clone(),
                    path: q.path.clone(),
                    dirty: q.dirty,
                    result_fraction: q.result_fraction,
                });
            }
        }
        let history = self
            .history
            .iter()
            .map(|h| session_store::SavedHistory {
                profile_id: h.profile_id.clone(),
                connection: h.connection.clone(),
                sql: h.sql.clone(),
                elapsed_ms: h.elapsed.as_millis() as u64,
                error: h.error,
                reopen: h.reopen,
                timestamp: h.timestamp,
            })
            .collect();
        let (window_width, window_height) = self
            .last_window_size
            .map_or((None, None), |(w, h)| (Some(w), Some(h)));
        let _ = session_store::save(session_store::WorkspaceState {
            tabs: saved_tabs,
            active_index,
            history,
            window_width,
            window_height,
        });
    }

    fn new_query_titled(
        &mut self,
        title: Option<String>,
        sql: String,
        profile: Option<String>,
        path: Option<PathBuf>,
    ) {
        let id = self.next;
        self.next += 1;
        let name = title.unwrap_or_else(|| {
            path.as_ref().and_then(|path| path.file_name()).map_or_else(
                || msg!("Query {id}", "查询 {id}"),
                |name| name.to_string_lossy().into_owned(),
            )
        });
        self.tabs.push(Tab {
            id,
            name,
            profile,
            content: Content::Query(Query {
                selections: HashMap::new(),
                assist: Box::default(),
                sql,
                last_executed_sql: None,
                path,
                dirty: false,
                report: None,
                selected_output: 0,
                history: false,
                result_fraction: None,
                server_page: 0,
                server_page_size: None,
                total_row_count: None,
                counting_rows: false,
                page_jump: String::new(),
            }),
        });
        self.active = id;
        self.focus_editor = Some(id);
    }

    fn new_query(&mut self, sql: String, profile: Option<String>, path: Option<PathBuf>) {
        self.new_query_titled(None, sql, profile, path);
    }

    fn open_console(&mut self, profile_id: String, schema: Option<String>) {
        let Some(profile) = self.get_profile(&profile_id).cloned() else {
            return;
        };
        let session = self.sessions.get(&profile_id);
        let effective_schema = schema
            .clone()
            .or_else(|| session.and_then(|s| s.default_schema.clone()))
            .or_else(|| (!profile.database.is_empty()).then(|| profile.database.clone()));
        let info = session.and_then(|s| s.info.as_ref());
        let id = self.next;
        self.next += 1;
        let console = console::Console::new(&profile, info, effective_schema.clone());
        self.tabs.push(Tab {
            id,
            name: msg!("CLI · {}", "命令行 · {}", profile.name),
            profile: Some(profile_id.clone()),
            content: Content::Console(console),
        });
        self.active = id;
        self.preferred = Some(profile_id.clone());
        if let Some(target_schema) = schema
            && self
                .sessions
                .get(&profile_id)
                .is_some_and(|s| s.default_schema.as_deref() != Some(target_schema.as_str()))
        {
            self.run_sql_unchecked_opts(
                format!("USE {};", db::identifier(&target_schema)),
                profile_id,
                id,
                None,
                false,
            );
        }
    }

    fn open_monitor(&mut self, profile_id: String, kind: db::MonitorKind) {
        let Some(profile) = self.get_profile(&profile_id).cloned() else {
            return;
        };
        if let Some(existing_id) = self.tabs.iter().find_map(|tab| match &tab.content {
            Content::Monitor(m)
                if tab.profile.as_deref() == Some(profile_id.as_str()) && m.kind == kind =>
            {
                Some(tab.id)
            }
            _ => None,
        }) {
            self.active = existing_id;
            self.refresh_monitor(existing_id);
            return;
        }
        let id = self.next;
        self.next += 1;
        let title = msg!("{} · {}", "{} · {}", tr(kind.label()), profile.name);
        self.tabs.push(Tab {
            id,
            name: title,
            profile: Some(profile_id.clone()),
            content: Content::Monitor(monitor::Monitor::new(kind)),
        });
        self.active = id;
        self.preferred = Some(profile_id);
        self.refresh_monitor(id);
    }

    fn refresh_monitor(&mut self, tab_id: u64) {
        let Some((profile_id, kind, global)) =
            self.tabs.iter_mut().find_map(|tab| match &mut tab.content {
                Content::Monitor(m) if tab.id == tab_id => {
                    m.loading = true;
                    Some((tab.profile.clone()?, m.kind, m.global))
                }
                _ => None,
            })
        else {
            return;
        };
        let Some(session) = self.sessions.get(&profile_id).filter(|s| s.info.is_some()) else {
            if let Some(Tab {
                content: Content::Monitor(m),
                ..
            }) = self.tabs.iter_mut().find(|t| t.id == tab_id)
            {
                m.loading = false;
            }
            return;
        };
        if session
            .workers
            .browse
            .send(db::Browse::Monitor {
                tab: tab_id,
                kind,
                global,
            })
            .is_err()
        {
            self.notice(tr("The catalog session is unavailable."), true);
        }
    }

    fn kill_process(&mut self, tab_id: u64, process_id: u64, query_only: bool) {
        let Some(profile_id) = self
            .tabs
            .iter()
            .find(|t| t.id == tab_id)
            .and_then(|t| t.profile.clone())
        else {
            return;
        };
        if self.get_profile(&profile_id).is_some_and(|p| p.read_only) {
            self.notice(tr("Read-only connection: write statement blocked."), true);
            return;
        }
        let Some(session) = self.sessions.get(&profile_id).filter(|s| s.info.is_some()) else {
            return;
        };
        if session
            .workers
            .browse
            .send(db::Browse::KillProcess {
                tab: tab_id,
                process_id,
                query_only,
            })
            .is_err()
        {
            self.notice(tr("The catalog session is unavailable."), true);
        }
    }

    fn set_server_variable(&mut self, tab_id: u64, name: String, value: String, global: bool) {
        let Some(profile_id) = self
            .tabs
            .iter()
            .find(|t| t.id == tab_id)
            .and_then(|t| t.profile.clone())
        else {
            return;
        };
        if self.get_profile(&profile_id).is_some_and(|p| p.read_only) {
            self.notice(tr("Read-only connection: write statement blocked."), true);
            return;
        }
        let Some(session) = self.sessions.get(&profile_id).filter(|s| s.info.is_some()) else {
            return;
        };
        if session
            .workers
            .browse
            .send(db::Browse::SetVariable {
                tab: tab_id,
                name,
                value,
                global,
            })
            .is_err()
        {
            self.notice(tr("The catalog session is unavailable."), true);
        }
    }

    fn open_users(&mut self, profile_id: String) {
        let Some(profile) = self.get_profile(&profile_id).cloned() else {
            return;
        };
        if let Some(existing_id) = self.tabs.iter().find_map(|tab| match &tab.content {
            Content::Users(_) if tab.profile.as_deref() == Some(profile_id.as_str()) => {
                Some(tab.id)
            }
            _ => None,
        }) {
            self.active = existing_id;
            self.refresh_users(existing_id);
            return;
        }
        let id = self.next;
        self.next += 1;
        self.tabs.push(Tab {
            id,
            name: msg!("Users & roles · {}", "用户与角色 · {}", profile.name),
            profile: Some(profile_id.clone()),
            content: Content::Users(users::UsersView::new()),
        });
        self.active = id;
        self.preferred = Some(profile_id);
        self.refresh_users(id);
    }

    fn refresh_users(&mut self, tab_id: u64) {
        let Some(profile_id) = self.tabs.iter_mut().find_map(|tab| match &mut tab.content {
            Content::Users(u) if tab.id == tab_id => {
                u.loading = true;
                tab.profile.clone()
            }
            _ => None,
        }) else {
            return;
        };
        let Some(session) = self.sessions.get(&profile_id).filter(|s| s.info.is_some()) else {
            if let Some(Tab {
                content: Content::Users(u),
                ..
            }) = self.tabs.iter_mut().find(|t| t.id == tab_id)
            {
                u.loading = false;
            }
            return;
        };
        if session
            .workers
            .browse
            .send(db::Browse::LoadUsers { tab: tab_id })
            .is_err()
        {
            self.notice(tr("The catalog session is unavailable."), true);
        }
    }

    fn load_account_grants(&mut self, tab_id: u64, user: String, host: String) {
        let Some(profile_id) = self
            .tabs
            .iter()
            .find(|t| t.id == tab_id)
            .and_then(|t| t.profile.clone())
        else {
            return;
        };
        let Some(session) = self.sessions.get(&profile_id).filter(|s| s.info.is_some()) else {
            return;
        };
        if session
            .workers
            .browse
            .send(db::Browse::LoadGrants {
                tab: tab_id,
                user,
                host,
            })
            .is_err()
        {
            self.notice(tr("The catalog session is unavailable."), true);
        }
    }

    fn run_account_sql(
        &mut self,
        tab_id: u64,
        sql: String,
        summary: String,
        reload_users: bool,
        reload_grants_for: Option<(String, String)>,
    ) {
        let Some(profile_id) = self
            .tabs
            .iter()
            .find(|t| t.id == tab_id)
            .and_then(|t| t.profile.clone())
        else {
            return;
        };
        if self.get_profile(&profile_id).is_some_and(|p| p.read_only) {
            self.notice(tr("Read-only connection: write statement blocked."), true);
            return;
        }
        let Some(session) = self.sessions.get(&profile_id).filter(|s| s.info.is_some()) else {
            return;
        };
        if session
            .workers
            .browse
            .send(db::Browse::RunAccountSql {
                tab: tab_id,
                sql,
                summary,
                reload_users,
                reload_grants_for,
            })
            .is_err()
        {
            self.notice(tr("The catalog session is unavailable."), true);
        }
    }

    fn console_submit(&mut self, tab_id: u64) {
        let Some((profile_id, prompt, raw, current_schema)) =
            self.tabs.iter_mut().find_map(|tab| match &mut tab.content {
                Content::Console(c) if tab.id == tab_id => {
                    let raw = std::mem::take(&mut c.input);
                    let prompt = c.prompt();
                    let schema = c.schema.clone();
                    c.record_history(&raw);
                    c.focus_input = true;
                    Some((tab.profile.clone(), prompt, raw, schema))
                }
                _ => None,
            })
        else {
            return;
        };
        let parsed = console::parse_command(&raw);
        let trimmed = raw.trim();
        match parsed {
            console::ParsedCommand::Empty => {
                if let Some(Tab {
                    content: Content::Console(c),
                    ..
                }) = self.tabs.iter_mut().find(|t| t.id == tab_id)
                {
                    c.append(&format!("{prompt}\n"));
                }
            }
            console::ParsedCommand::Clear => {
                if let Some(Tab {
                    content: Content::Console(c),
                    ..
                }) = self.tabs.iter_mut().find(|t| t.id == tab_id)
                {
                    c.transcript.clear();
                }
            }
            console::ParsedCommand::Exit => self.close_tab(tab_id),
            console::ParsedCommand::Help => {
                if let Some(Tab {
                    content: Content::Console(c),
                    ..
                }) = self.tabs.iter_mut().find(|t| t.id == tab_id)
                {
                    c.append(&format!("{prompt} {trimmed}\n"));
                    c.append(&console::help_text());
                }
            }
            console::ParsedCommand::Status => {
                let profile = profile_id
                    .as_deref()
                    .and_then(|id| self.get_profile(id))
                    .cloned();
                let status = console::status_text(
                    profile.as_ref(),
                    profile_id.as_deref().and_then(|id| self.sessions.get(id)),
                    current_schema.as_deref(),
                );
                if let Some(Tab {
                    content: Content::Console(c),
                    ..
                }) = self.tabs.iter_mut().find(|t| t.id == tab_id)
                {
                    c.append(&format!("{prompt} {trimmed}\n"));
                    c.append(&status);
                }
            }
            console::ParsedCommand::Use(db_name) => {
                let Some(pid) = profile_id else {
                    return;
                };
                if let Some(Tab {
                    content: Content::Console(c),
                    ..
                }) = self.tabs.iter_mut().find(|t| t.id == tab_id)
                {
                    c.append(&format!("{prompt} {trimmed}\n"));
                    if !self.sessions.get(&pid).is_some_and(|s| s.info.is_some()) {
                        c.append(&format!("ERROR: {}\n\n", tr("Connection is offline")));
                        return;
                    }
                    c.pending_vertical = false;
                    c.pending_schema = Some(db_name.clone());
                }
                self.run_sql_unchecked_opts(
                    format!("USE {};", db::identifier(&db_name)),
                    pid,
                    tab_id,
                    None,
                    false,
                );
            }
            console::ParsedCommand::Sql { sql, vertical } => {
                let Some(pid) = profile_id else {
                    return;
                };
                if let Some(Tab {
                    content: Content::Console(c),
                    ..
                }) = self.tabs.iter_mut().find(|t| t.id == tab_id)
                {
                    c.append(&format!("{prompt} {trimmed}\n"));
                    if !self.sessions.get(&pid).is_some_and(|s| s.info.is_some()) {
                        c.append(&format!("ERROR: {}\n\n", tr("Connection is offline")));
                        return;
                    }
                    c.pending_vertical = vertical;
                    c.pending_schema = None;
                }
                self.run_sql_opts(sql, pid, tab_id, None, false);
            }
        }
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
        if settings.fonts != self.settings.fonts {
            style::apply_fonts(ctx, &settings.fonts);
        }
        self.settings = settings;
        ctx.request_repaint();
        Ok(())
    }

    fn change_view(&mut self, ctx: &Context, change: menu::View) {
        let mut draft = self.settings.clone();
        match change {
            menu::View::Sidebar => draft.sidebar = !draft.sidebar,
            menu::View::AiPanel => {
                draft.ai_panel = !draft.ai_panel;
                if draft.ai_panel {
                    self.ai_panel.focus_input = true;
                }
            }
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
        self.collapsed_connections.remove(&id);
        let timeout = Duration::from_secs(u64::from(self.settings.query_timeout_secs));
        self.sessions.insert(
            id,
            Session {
                default_schema: (!profile.database.is_empty()).then(|| profile.database.clone()),
                columns: HashMap::new(),
                expanded_tables: HashSet::new(),
                workers: db::Workers::new(&profile, password, timeout, ctx.clone()),
                info: None,
                running: None,
                cancelling: false,
                in_transaction: false,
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
        profile.group = profile.group.trim().to_owned();
        profile.note = profile.note.trim().to_owned();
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
        if let Some(rx) = &self.startup_update_rx {
            match rx.try_recv() {
                Ok(Ok(updater::CheckStatus::Available(release))) => {
                    self.available_update = Some(release);
                    self.startup_update_rx = None;
                }
                Ok(_) | Err(mpsc::TryRecvError::Disconnected) => {
                    self.startup_update_rx = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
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
                    let loaded = match result {
                        Ok(cols) => {
                            let clone = cols.clone();
                            if let Some(slot) =
                                session.columns.get_mut(&(schema.clone(), table.clone()))
                            {
                                *slot = Load::Ready(cols);
                            } else {
                                session
                                    .columns
                                    .insert((schema.clone(), table.clone()), Load::Ready(cols));
                            }
                            Some(clone)
                        }
                        Err(err) => {
                            if let Some(slot) =
                                session.columns.get_mut(&(schema.clone(), table.clone()))
                            {
                                *slot = Load::Error(err.message);
                            }
                            None
                        }
                    };
                    if let Some(cols) = loaded {
                        self.patch_open_grids_with_columns(&id, &schema, &table, &cols);
                    }
                }
                db::Event::SchemaMetadata { schema, result } => match result {
                    Ok(meta) => {
                        self.dialog = Some(Dialog::EditSchema {
                            state: table_editor::SchemaEditState::from_meta(id.clone(), meta),
                            error: None,
                        });
                    }
                    Err(error) => {
                        self.notice(
                            msg!(
                                "Could not load database {schema}: {}",
                                "无法加载数据库 {schema} 信息：{}",
                                error.message
                            ),
                            true,
                        );
                    }
                },
                db::Event::TableStructure {
                    schema,
                    table,
                    result,
                } => match result {
                    Ok(structure) => {
                        self.dialog = Some(Dialog::EditTable {
                            state: Box::new(table_editor::TableEditState::from_structure(
                                id.clone(),
                                structure,
                            )),
                            error: None,
                        });
                    }
                    Err(error) => {
                        self.notice(
                            msg!(
                                "Could not load table {schema}.{table}: {}",
                                "无法加载表 {schema}.{table} 结构：{}",
                                error.message
                            ),
                            true,
                        );
                    }
                },
                db::Event::EditObjectDdl { object, result } => match result {
                    Ok(ddl) => {
                        let title = msg!(
                            "Edit {} · {}",
                            "编辑{} · {}",
                            tr(object.kind.keyword()),
                            object.name
                        );
                        self.new_query_titled(Some(title), ddl, Some(id.clone()), None);
                    }
                    Err(error) => {
                        self.notice(
                            msg!(
                                "Could not load definition for {}: {}",
                                "无法加载 {} 的定义：{}",
                                object.name,
                                error.message
                            ),
                            true,
                        );
                    }
                },
                db::Event::RowCounted { tab, result } => {
                    if let Some(Tab {
                        content: Content::Query(query),
                        ..
                    }) = self.tabs.iter_mut().find(|entry| entry.id == tab)
                    {
                        query.counting_rows = false;
                        match result {
                            Ok(total) => query.total_row_count = Some(total),
                            Err(error) => {
                                let disconnect = error.disconnected;
                                self.notice(
                                    msg!(
                                        "Could not count rows: {}",
                                        "统计总行数失败：{}",
                                        error.message
                                    ),
                                    true,
                                );
                                if disconnect {
                                    self.disconnect(&id);
                                }
                            }
                        }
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
                db::Event::Reconnected(info) => {
                    session.info = Some(info);
                    self.notice(msg!("Reconnected to {name}", "已自动重连 {name}"), false);
                }
                db::Event::Exported(Ok((rows, path))) => {
                    self.notice(
                        msg!(
                            "Exported {rows} rows to {}",
                            "已导出 {rows} 行到 {}",
                            path.display()
                        ),
                        false,
                    );
                }
                db::Event::Exported(Err(error)) => {
                    self.notice(
                        msg!("Could not export results: {error}", "无法导出结果：{error}"),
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
                    let mut load: Load<db::Grid> = result.into();
                    if kind == db::Inspection::Data
                        && let Load::Ready(grid) = &mut load
                    {
                        self.enrich_grid_and_fetch_missing(&id, grid);
                    }
                    if let Some(Tab {
                        content: Content::Object(inspector),
                        ..
                    }) = self.tabs.iter_mut().find(|entry| entry.id == tab)
                    {
                        inspector.results.insert(kind, load);
                        inspector.selections.remove(&kind);
                    }
                }
                db::Event::MonitorData {
                    tab,
                    kind,
                    global,
                    result,
                } => {
                    if let Some(Tab {
                        name: tab_name,
                        content: Content::Monitor(monitor),
                        ..
                    }) = self.tabs.iter_mut().find(|entry| entry.id == tab)
                    {
                        monitor.apply_data(kind, global, result);
                        *tab_name = msg!("{} · {}", "{} · {}", tr(monitor.kind.label()), name);
                    }
                }
                db::Event::MonitorAction { tab, result } => match result {
                    Ok(message) => {
                        self.notice(message, false);
                        self.refresh_monitor(tab);
                    }
                    Err(error) => {
                        self.notice(error.display_text(), true);
                    }
                },
                db::Event::UsersLoaded { tab, result } => {
                    if let Some(Tab {
                        content: Content::Users(view),
                        ..
                    }) = self.tabs.iter_mut().find(|entry| entry.id == tab)
                    {
                        view.apply_users(result);
                    }
                }
                db::Event::GrantsLoaded {
                    tab,
                    user,
                    host,
                    result,
                } => {
                    if let Some(Tab {
                        content: Content::Users(view),
                        ..
                    }) = self.tabs.iter_mut().find(|entry| entry.id == tab)
                    {
                        view.apply_grants(&user, &host, result);
                    }
                }
                db::Event::UsersAction {
                    tab,
                    reload_users,
                    reload_grants_for,
                    result,
                } => match result {
                    Ok(message) => {
                        self.notice(message, false);
                        if reload_users {
                            self.refresh_users(tab);
                        }
                        if let Some((u, h)) = reload_grants_for {
                            self.load_account_grants(tab, u, h);
                        }
                    }
                    Err(error) => {
                        self.notice(error.display_text(), true);
                    }
                },
                db::Event::Cancelled(result) => {
                    session.cancelling = false;
                    if let Err(error) = result {
                        self.notice(
                            msg!("Could not cancel query: {error}", "无法取消查询：{error}"),
                            true,
                        );
                    }
                }
                db::Event::SchemaChanged(Ok(schema)) => {
                    session.default_schema = Some(schema.clone());
                    self.notice(
                        msg!("Active schema · {schema}", "当前数据库 · {schema}"),
                        false,
                    );
                }
                db::Event::SchemaChanged(Err(error)) => {
                    let disconnect = error.disconnected;
                    self.notice(
                        msg!(
                            "Could not switch schema: {}",
                            "无法切换数据库：{}",
                            error.message
                        ),
                        true,
                    );
                    if disconnect {
                        self.disconnect(&id);
                    }
                }
                db::Event::Executed { tab, mut report } => {
                    session.running = None;
                    let error = report.failure.is_some();
                    let disconnect = report
                        .failure
                        .as_ref()
                        .is_some_and(|error| error.disconnected);
                    if let Some(sql) = self.last_sql.remove(&id) {
                        if !error {
                            if let Some(schema) = crate::sql::completion::last_use(&sql) {
                                session.default_schema = Some(schema);
                            }
                            if let Some(tx) = crate::sql::transaction_change(&sql) {
                                session.in_transaction = tx;
                            }
                        }
                        let reopen = sql.len() <= 128 * 1024;
                        let sql = if reopen {
                            sql
                        } else {
                            format!("{}…", sql.chars().take(400).collect::<String>())
                        };
                        let timestamp = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_secs();
                        self.history.push_front(History {
                            profile_id: id.clone(),
                            connection: name.clone(),
                            sql,
                            elapsed: report.elapsed,
                            error,
                            reopen,
                            timestamp,
                        });
                        self.history.truncate(self.settings.history_limit);
                        self.save_workspace();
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
                    for output in &mut report.outputs {
                        if let db::Output::Grid(grid) = output {
                            self.enrich_grid_and_fetch_missing(&id, grid);
                        }
                    }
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
                        if let Some((p, sz)) = report.server_page {
                            query.server_page = p;
                            query.server_page_size = Some(sz);
                        }
                        query.report = Some(report);
                        query.selections.clear();
                        query.history = false;
                    } else if let Some(Tab {
                        content: Content::Console(console),
                        ..
                    }) = self.tabs.iter_mut().find(|entry| entry.id == tab)
                    {
                        console.append_report(&report);
                    } else if let Some(Tab {
                        content: Content::Object(inspector),
                        ..
                    }) = self.tabs.iter_mut().find(|entry| entry.id == tab)
                    {
                        if let Some(failure) = &report.failure {
                            self.notice(
                                msg!(
                                    "Could not apply changes: {}",
                                    "无法提交修改：{}",
                                    failure.message
                                ),
                                true,
                            );
                        } else {
                            inspector.edits.clear();
                            self.notice(tr("Table changes applied"), false);
                            self.inspect(db::Inspection::Data, true);
                        }
                    }
                    if !error
                        && let Some((ref_profile, ref_schema, ref_table)) =
                            self.pending_table_refresh.take()
                        && ref_profile == id
                        && let Some(session) = self.sessions.get_mut(&id)
                    {
                        session.columns.remove(&(ref_schema.clone(), ref_table));
                        let group = session
                            .groups
                            .entry(ref_schema.clone())
                            .or_default()
                            .entry(db::ObjectKind::Table)
                            .or_default();
                        request_objects(
                            &session.workers,
                            &ref_schema,
                            db::ObjectKind::Table,
                            group,
                        );
                    } else if error {
                        self.pending_table_refresh = None;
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

    fn apply_column_info_to_grid(
        grid: &mut db::Grid,
        schema: &str,
        table: &str,
        cols: &[db::ColumnInfo],
    ) {
        for meta in &mut grid.column_meta {
            if meta.org_table.eq_ignore_ascii_case(table)
                && (meta.schema.is_empty() || meta.schema.eq_ignore_ascii_case(schema))
                && let Some(info) = cols.iter().find(|c| {
                    c.name.eq_ignore_ascii_case(if meta.org_name.is_empty() {
                        &meta.name
                    } else {
                        &meta.org_name
                    })
                })
            {
                if !info.column_type.is_empty() {
                    meta.type_name = info.column_type.clone();
                }
                if !info.comment.is_empty() {
                    meta.comment = info.comment.clone();
                }
                if info.is_primary_key {
                    meta.is_primary_key = true;
                }
            }
        }
    }

    fn patch_open_grids_with_columns(
        &mut self,
        profile_id: &str,
        schema: &str,
        table: &str,
        cols: &[db::ColumnInfo],
    ) {
        for tab in &mut self.tabs {
            if tab.profile.as_deref() != Some(profile_id) {
                continue;
            }
            match &mut tab.content {
                Content::Query(query) => {
                    if let Some(report) = &mut query.report {
                        for output in &mut report.outputs {
                            if let db::Output::Grid(grid) = output {
                                Self::apply_column_info_to_grid(grid, schema, table, cols);
                            }
                        }
                    }
                }
                Content::Object(inspector) => {
                    if let Some(Load::Ready(grid)) =
                        inspector.results.get_mut(&db::Inspection::Data)
                    {
                        Self::apply_column_info_to_grid(grid, schema, table, cols);
                    }
                }
                Content::Console(_) | Content::Monitor(_) | Content::Users(_) => {}
            }
        }
    }

    fn enrich_grid_and_fetch_missing(&mut self, profile_id: &str, grid: &mut db::Grid) {
        let Some(session) = self.sessions.get_mut(profile_id) else {
            return;
        };
        let fallback_schema = session.default_schema.clone().unwrap_or_default();
        let mut needed: Vec<(String, String)> = Vec::new();
        for meta in &grid.column_meta {
            if meta.org_table.is_empty() {
                continue;
            }
            let schema = if meta.schema.is_empty() {
                fallback_schema.clone()
            } else {
                meta.schema.clone()
            };
            if schema.is_empty() {
                continue;
            }
            let key = (schema, meta.org_table.clone());
            if !needed.contains(&key) {
                needed.push(key);
            }
        }
        let mut cached_pairs: Vec<(String, String, Vec<db::ColumnInfo>)> = Vec::new();
        for (schema, table) in needed {
            match session.columns.get(&(schema.clone(), table.clone())) {
                Some(Load::Ready(cols)) => cached_pairs.push((schema, table, cols.clone())),
                Some(Load::Loading) => {}
                _ => {
                    suggestions::load(session, suggestions::Need::Columns(schema, table));
                }
            }
        }
        for (schema, table, cols) in cached_pairs {
            Self::apply_column_info_to_grid(grid, &schema, &table, &cols);
        }
    }

    fn apply_table_ddl(&mut self, profile_id: String, schema: String, table: String, sql: String) {
        self.pending_table_refresh = Some((profile_id.clone(), schema, table));
        let tab_id = self.active;
        self.run_sql(sql, profile_id, tab_id);
    }

    fn run_sql(&mut self, sql: String, profile_id: String, tab_id: u64) {
        self.run_sql_opts(sql, profile_id, tab_id, None, true);
    }

    fn run_sql_opts(
        &mut self,
        sql: String,
        profile_id: String,
        tab_id: u64,
        server_page: Option<(usize, usize)>,
        reset_count: bool,
    ) {
        if sql.trim().is_empty() {
            return;
        }
        if let Some(profile) = self.get_profile(&profile_id) {
            let risk = crate::sql::write_statement_risk(&sql);
            if profile.read_only && risk != crate::sql::WriteRisk::ReadOnly {
                self.notice(tr("Read-only connection: write statement blocked."), true);
                return;
            }
            let reason = match risk {
                crate::sql::WriteRisk::Dangerous(msg) if self.settings.confirm_dangerous_sql => {
                    Some(msg)
                }
                crate::sql::WriteRisk::SafeWrite
                    if self.settings.confirm_production_writes
                        && profile.environment == profiles::Environment::Production =>
                {
                    Some("Write statement on Production connection")
                }
                _ => None,
            };
            if let Some(reason) = reason {
                self.dialog = Some(Dialog::ConfirmSql {
                    tab: tab_id,
                    profile_id,
                    connection_name: profile.name.clone(),
                    reason,
                    sql,
                });
                return;
            }
        }
        self.run_sql_unchecked_opts(sql, profile_id, tab_id, server_page, reset_count);
    }

    fn run_sql_unchecked(&mut self, sql: String, profile_id: String, tab_id: u64) {
        self.run_sql_unchecked_opts(sql, profile_id, tab_id, None, true);
    }

    fn run_sql_unchecked_opts(
        &mut self,
        sql: String,
        profile_id: String,
        tab_id: u64,
        server_page: Option<(usize, usize)>,
        reset_count: bool,
    ) {
        if sql.trim().is_empty() {
            return;
        }
        let Some(session) = self
            .sessions
            .get(&profile_id)
            .filter(|s| s.info.is_some() && s.running.is_none() && !s.cancelling)
        else {
            return;
        };
        if session
            .workers
            .query
            .send(db::QueryJob::Execute(db::Run {
                tab: tab_id,
                sql: sql.clone(),
                row_limit: self.settings.results.query_rows,
                auto_limit: self.settings.results.auto_limit,
                server_page,
            }))
            .is_err()
        {
            self.disconnect(&profile_id);
            self.notice(tr("The query session ended. Reconnect to run SQL."), true);
            return;
        }
        if let Some(session) = self.sessions.get_mut(&profile_id) {
            session.running = Some(tab_id);
        }
        if let Some(Tab {
            content: Content::Query(q),
            ..
        }) = self.tabs.iter_mut().find(|t| t.id == tab_id)
        {
            q.last_executed_sql = Some(sql.clone());
            q.history = false;
            if reset_count {
                q.total_row_count = None;
                q.counting_rows = false;
                q.page_jump.clear();
            }
        }
        self.last_sql.insert(profile_id, sql);
        self.notice(tr("Running query…"), false);
    }

    fn run(&mut self, ctx: &Context, run_all: bool, explain: bool) {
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
        let page_size = query
            .server_page_size
            .unwrap_or(self.settings.results.page_size);
        let mut sql = editor::active_sql(ctx, tab_id, &query.sql, run_all);
        if sql.trim().is_empty() {
            return;
        }
        if explain {
            sql = format!("EXPLAIN {sql}");
        }
        let server_page =
            (!run_all && !explain && self.settings.results.auto_limit).then_some((0, page_size));
        self.run_sql_opts(sql, id, tab_id, server_page, true);
    }

    fn open_file(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter(tr("SQL files"), &["sql"])
            .pick_file()
        else {
            return;
        };
        self.open_sql_path(path);
    }

    fn open_sql_path(&mut self, path: PathBuf) {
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
        let trim_trailing = self.settings.editor.trim_trailing_whitespace_on_save;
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
        if trim_trailing {
            let ended_newline = query.sql.ends_with('\n');
            let mut trimmed: String = query
                .sql
                .lines()
                .map(|line| line.trim_end_matches([' ', '\t']))
                .collect::<Vec<_>>()
                .join("\n");
            if ended_newline {
                trimmed.push('\n');
            }
            query.sql = trimmed;
        }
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

    fn open_export_dialog(&mut self) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let online = tab
            .profile
            .as_deref()
            .and_then(|id| self.sessions.get(id))
            .is_some_and(|s| s.info.is_some());
        let (has_grid, can_stream) = match &tab.content {
            Content::Query(q) => (
                q.report
                    .as_ref()
                    .and_then(|r| r.outputs.get(q.selected_output))
                    .is_some_and(|o| matches!(o, db::Output::Grid(_))),
                online && q.last_executed_sql.is_some(),
            ),
            Content::Object(i) => (
                i.kind != db::Inspection::Definition
                    && matches!(i.results.get(&i.kind), Some(Load::Ready(_))),
                online && i.kind == db::Inspection::Data,
            ),
            Content::Monitor(m) => (m.active_grid().is_some(), false),
            Content::Console(_) | Content::Users(_) => (false, false),
        };
        if !has_grid {
            return;
        }
        self.dialog = Some(Dialog::Export {
            format: self.settings.results.default_export,
            full_query: false,
            can_stream,
        });
    }

    fn perform_export(&mut self, format: db::ExportFormat, full_query: bool) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let ext = format.extension();
        let default_name = match &tab.content {
            Content::Object(i) => format!("{}.{ext}", i.object.name),
            Content::Monitor(m) => match m.kind {
                db::MonitorKind::Processes => format!("processlist.{ext}"),
                db::MonitorKind::Variables => format!("server_variables.{ext}"),
                db::MonitorKind::Status => format!("server_status.{ext}"),
            },
            Content::Query(_) | Content::Console(_) | Content::Users(_) => {
                format!("results.{ext}")
            }
        };
        let Some(path) = rfd::FileDialog::new()
            .add_filter(format.label(), &[ext])
            .set_file_name(default_name)
            .save_file()
        else {
            return;
        };
        let table_name = match &tab.content {
            Content::Object(i) => Some(i.object.qualified()),
            Content::Query(_) | Content::Console(_) | Content::Monitor(_) | Content::Users(_) => {
                None
            }
        };
        let cfg = db::ExportOptions {
            format,
            csv_bom: self.settings.results.csv_bom,
            csv_null_literal: self.settings.results.csv_null_literal,
            table_name,
        };
        if full_query
            && let Some(profile_id) = tab.profile.as_deref()
            && let Some(session) = self.sessions.get(profile_id).filter(|s| s.info.is_some())
        {
            let sql = match &tab.content {
                Content::Query(q) => q.last_executed_sql.clone(),
                Content::Object(i) if i.kind == db::Inspection::Data => {
                    let mut s = format!("SELECT * FROM {}", i.object.qualified());
                    if !i.data_filter.trim().is_empty() {
                        s.push_str(" WHERE ");
                        s.push_str(i.data_filter.trim());
                    }
                    if !i.data_order.trim().is_empty() {
                        s.push_str(" ORDER BY ");
                        s.push_str(i.data_order.trim());
                    }
                    Some(s)
                }
                _ => None,
            };
            if let Some(sql) = sql {
                session
                    .workers
                    .stream_export(sql, session.default_schema.clone(), path, cfg);
                self.notice(tr("Exporting full query in background…"), false);
                return;
            }
        }
        let reordered: Option<db::Grid>;
        let grid = match &tab.content {
            Content::Query(query) => match query
                .report
                .as_ref()
                .and_then(|report| report.outputs.get(query.selected_output))
            {
                Some(db::Output::Grid(grid)) => {
                    let order = query
                        .selections
                        .get(&query.selected_output)
                        .map(grid::Selection::column_order)
                        .unwrap_or(&[]);
                    if order.len() == grid.columns.len()
                        && order.iter().enumerate().any(|(i, &src)| i != src)
                    {
                        reordered = Some(grid.reordered(order));
                        reordered.as_ref().unwrap()
                    } else {
                        grid
                    }
                }
                _ => return,
            },
            Content::Object(inspector) => match inspector.results.get(&inspector.kind) {
                Some(Load::Ready(grid)) => {
                    let order = inspector
                        .selections
                        .get(&inspector.kind)
                        .map(grid::Selection::column_order)
                        .unwrap_or(&[]);
                    if order.len() == grid.columns.len()
                        && order.iter().enumerate().any(|(i, &src)| i != src)
                    {
                        reordered = Some(grid.reordered(order));
                        reordered.as_ref().unwrap()
                    } else {
                        grid
                    }
                }
                _ => return,
            },
            Content::Monitor(monitor) => match monitor.active_grid() {
                Some(grid) => grid,
                None => return,
            },
            Content::Console(_) | Content::Users(_) => return,
        };
        match db::export_grid(grid, &path, &cfg) {
            Ok(rows) => self.notice(
                msg!(
                    "Exported {rows} rows to {}",
                    "已导出 {rows} 行到 {}",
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

    fn open_object(
        &mut self,
        profile: String,
        object: db::SchemaObject,
        initial_kind: Option<db::Inspection>,
    ) {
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
            let target = initial_kind
                .filter(|k| k.supported_by(object.kind))
                .unwrap_or(kind);
            self.inspect(target, false);
            return;
        }
        let id = self.next;
        self.next += 1;
        let kind = initial_kind
            .filter(|k| k.supported_by(object.kind))
            .unwrap_or_else(|| {
                if object.kind.has_rows() {
                    db::Inspection::Columns
                } else {
                    db::Inspection::Definition
                }
            });
        self.tabs.push(Tab {
            id,
            name: object.name.clone(),
            profile: Some(profile),
            content: Content::Object(Inspector {
                object,
                kind,
                results: HashMap::new(),
                selections: HashMap::new(),
                data_filter: String::new(),
                data_order: String::new(),
                data_page: 0,
                data_page_size: None,
                edits: edits::TableEdits::default(),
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
        let object_schema = self.active_tab().and_then(|t| match &t.content {
            Content::Object(inspector) => Some(inspector.object.schema.clone()),
            _ => None,
        });
        if object.schema.is_none() {
            object.schema = object_schema.or_else(|| session.default_schema.clone());
            object.fallback_all_schemas = true;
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
                self.open_object(
                    profile,
                    objects.pop().unwrap(),
                    Some(db::Inspection::Definition),
                );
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
        let limit = inspector
            .data_page_size
            .unwrap_or(self.settings.results.preview_rows);
        let data = db::DataQuery {
            filter: inspector.data_filter.clone(),
            order_by: inspector.data_order.clone(),
            limit,
            offset: inspector.data_page.saturating_mul(limit),
        };
        if session
            .workers
            .browse
            .send(db::Browse::Inspect {
                tab: tab.id,
                object: inspector.object.clone(),
                kind,
                data,
            })
            .is_ok()
        {
            inspector.results.insert(kind, Load::Loading);
        }
    }

    fn stage_table_cell(&mut self, tab_id: u64, row: usize, col: usize, value: Option<String>) {
        if let Some(Tab {
            content: Content::Object(inspector),
            ..
        }) = self.tabs.iter_mut().find(|t| t.id == tab_id)
            && let Some(Load::Ready(grid)) = inspector.results.get(&db::Inspection::Data)
        {
            inspector.edits.stage_cell(row, col, value, grid);
        }
    }

    fn stage_insert_row(&mut self, tab_id: u64, row: Vec<Option<String>>) {
        if let Some(Tab {
            content: Content::Object(inspector),
            ..
        }) = self.tabs.iter_mut().find(|t| t.id == tab_id)
        {
            inspector.edits.inserted_rows.push(row);
        }
    }

    fn apply_table_edits(&mut self, tab_id: u64, profile_id: String, sql: String) {
        self.run_sql_unchecked(sql, profile_id, tab_id);
    }

    fn open_settings(&mut self, page: dialog::SettingsPage) {
        self.dialog = Some(Dialog::Settings {
            draft: Box::new(self.settings.clone()),
            error: None,
            page,
            ai: Box::new(dialog::AiSettingsDraft::from_settings(&self.settings.ai)),
        });
    }

    fn build_tab_snapshot(
        &self,
        ctx: &Context,
        tab_id: Option<u64>,
        user_prompt: &str,
    ) -> ai::TabContextSnapshot {
        let resolved_id = tab_id.or_else(|| self.ai_panel.target_tab_id(self));
        if let Some(id) = resolved_id
            && let Some(tab) = self.tabs.iter().find(|t| t.id == id)
            && let Content::Query(query) = &tab.content
        {
            let (backing_file, is_draft) = match &query.path {
                Some(p) => (p.clone(), false),
                None => (ai::draft_path(tab.id), true),
            };
            let connection_name = tab
                .profile
                .as_deref()
                .and_then(|pid| self.get_profile(pid))
                .map(|p| p.name.clone());
            let session = tab
                .profile
                .as_deref()
                .and_then(|pid| self.sessions.get(pid));
            let mysql_version = session
                .and_then(|s| s.info.as_ref())
                .map(|info| info.version.clone());
            let active_schema = session.and_then(|s| s.default_schema.clone());
            let (cursor_line, cursor_col) = editor::cursor(ctx, tab.id, &query.sql);
            let selection = editor::selected_text(ctx, tab.id, &query.sql);
            let last_error = query
                .report
                .as_ref()
                .and_then(|r| r.failure.as_ref())
                .map(db::Failure::display_text);

            let tables: Vec<String> = session
                .and_then(|s| {
                    let schema = active_schema.as_deref()?;
                    let group = s.groups.get(schema)?.get(&db::ObjectKind::Table)?;
                    match &group.objects {
                        Some(Load::Ready(list)) => {
                            Some(list.iter().map(|o| o.name.clone()).collect())
                        }
                        _ => None,
                    }
                })
                .unwrap_or_default();
            let columns_cache: HashMap<(String, String), Vec<db::ColumnInfo>> = session
                .map(|s| {
                    s.columns
                        .iter()
                        .filter_map(|(k, v)| match v {
                            Load::Ready(cols) => Some((k.clone(), cols.clone())),
                            _ => None,
                        })
                        .collect()
                })
                .unwrap_or_default();
            let schema_summary = ai::build_schema_summary(
                active_schema.as_deref(),
                &tables,
                &columns_cache,
                &self.ai_panel.pinned_tables,
                &query.sql,
                user_prompt,
                usize::from(self.settings.ai.max_schema_tables),
                self.settings.ai.include_column_comments,
            );

            return ai::TabContextSnapshot {
                tab_id: tab.id,
                tab_title: tab.name.clone(),
                backing_file,
                is_draft,
                connection_name,
                mysql_version,
                active_schema,
                cursor_line,
                cursor_col,
                full_sql: query.sql.clone(),
                selection,
                last_error,
                schema_summary,
            };
        }

        let preferred_profile = self
            .preferred
            .as_deref()
            .and_then(|id| self.get_profile(id));
        let preferred_session = self
            .preferred
            .as_deref()
            .and_then(|id| self.sessions.get(id));
        ai::TabContextSnapshot {
            tab_id: 0,
            tab_title: tr("No active query tab").to_owned(),
            backing_file: ai::draft_path(0),
            is_draft: true,
            connection_name: preferred_profile.map(|p| p.name.clone()),
            mysql_version: preferred_session
                .and_then(|s| s.info.as_ref())
                .map(|i| i.version.clone()),
            active_schema: preferred_session.and_then(|s| s.default_schema.clone()),
            cursor_line: 1,
            cursor_col: 1,
            full_sql: String::new(),
            selection: String::new(),
            last_error: None,
            schema_summary: String::new(),
        }
    }

    fn sync_active_tab_context(&mut self, ctx: &Context) {
        if cfg!(test) {
            return;
        }
        let Some(target_id) = self.ai_panel.target_tab_id(self) else {
            return;
        };
        let Some(tab) = self.tabs.iter().find(|t| t.id == target_id) else {
            return;
        };
        let Content::Query(query) = &tab.content else {
            return;
        };
        let session = tab
            .profile
            .as_deref()
            .and_then(|pid| self.sessions.get(pid));
        let active_schema = session.and_then(|s| s.default_schema.as_deref());
        let (cursor_line, _) = editor::cursor(ctx, tab.id, &query.sql);

        let mut hasher = DefaultHasher::new();
        tab.id.hash(&mut hasher);
        tab.name.hash(&mut hasher);
        query.path.hash(&mut hasher);
        active_schema.hash(&mut hasher);
        cursor_line.hash(&mut hasher);
        query.sql.len().hash(&mut hasher);
        if query.sql.len() <= 256 * 1024 {
            query.sql.hash(&mut hasher);
        }
        let sig = hasher.finish();
        if sig == self.ai_panel.last_sync_sig {
            return;
        }
        self.ai_panel.last_sync_sig = sig;

        let snapshot = self.build_tab_snapshot(ctx, Some(target_id), "");
        let _ = ai::sync_tab_backing_file(&snapshot, false);
    }

    fn cancel_ai_request(&mut self) {
        if let Some(job) = self.ai_panel.active_job.take() {
            job.cancel.store(true, Ordering::Relaxed);
            if job.inline_mode
                && let Some(Tab {
                    content: Content::Query(query),
                    ..
                }) = self.tabs.iter_mut().find(|t| t.id == job.tab_id)
            {
                query.assist.ai.running = false;
                query.assist.ai.streaming.clear();
            }
        }
    }

    fn start_ai_request(
        &mut self,
        ctx: &Context,
        tab_id: Option<u64>,
        prompt: String,
        inline_mode: bool,
    ) {
        self.cancel_ai_request();
        let snapshot = self.build_tab_snapshot(ctx, tab_id, &prompt);
        let api_key = ai::load_api_key(&self.settings.ai);
        let history = if inline_mode {
            if let Some(Tab {
                content: Content::Query(query),
                ..
            }) = self.tabs.iter_mut().find(|t| t.id == snapshot.tab_id)
            {
                query.assist.ai.running = true;
                query.assist.ai.streaming.clear();
                query.assist.ai.preview_sql = None;
                query.assist.ai.error = None;
            }
            Vec::new()
        } else {
            self.ai_panel.error = None;
            let hist = self.ai_panel.messages.clone();
            self.ai_panel.messages.push(ai::ChatMessage {
                role: ai::ChatRole::User,
                text: prompt.clone(),
                updated_file: None,
            });
            hist
        };

        let (rx, cancel) = ai::start_request(
            ctx.clone(),
            self.settings.ai.clone(),
            api_key,
            snapshot.clone(),
            history,
            prompt,
            inline_mode,
        );
        self.ai_panel.active_job = Some(ai_panel::ActiveAiJob {
            tab_id: snapshot.tab_id,
            backing_file: snapshot.backing_file,
            inline_mode,
            streaming_text: String::new(),
            rx,
            cancel,
        });
    }

    fn ensure_ai_models(&mut self, ctx: &Context, force: bool) {
        if cfg!(test) {
            return;
        }
        let key = ai::backend_cache_key(&self.settings.ai);
        if force {
            self.ai_panel.model_fetch_attempted.remove(&key);
            self.ai_panel.model_fetch_error = None;
        } else if self.ai_panel.model_catalogs.contains_key(&key)
            || self.ai_panel.model_fetch_attempted.contains(&key)
            || self.ai_panel.model_fetch_key.as_deref() == Some(key.as_str())
        {
            return;
        }
        if self.settings.ai.engine == AiEngine::DirectApi {
            let base = self.settings.ai.base_url.trim();
            let is_local = base.contains("127.0.0.1") || base.contains("localhost");
            if base.is_empty()
                || (!force && self.settings.ai.api_key_credential_id.is_none() && !is_local)
            {
                return;
            }
        }
        self.ai_panel.model_fetch_attempted.insert(key.clone());
        self.ai_panel.model_fetch_key = Some(key);
        self.ai_panel.model_fetch_error = None;
        let api_key = ai::load_api_key(&self.settings.ai);
        self.ai_panel.model_fetch_rx = Some(ai::fetch_models_async(
            ctx.clone(),
            self.settings.ai.clone(),
            api_key,
        ));
    }

    fn poll_ai(&mut self, ctx: &Context) {
        if let Some(rx) = &self.ai_panel.model_fetch_rx {
            match rx.try_recv() {
                Ok(result) => {
                    let key = self.ai_panel.model_fetch_key.take();
                    self.ai_panel.model_fetch_rx = None;
                    match result {
                        Ok(catalog) => {
                            let first_model = catalog.models.first().map(|m| m.id.clone());
                            if let Some(k) = key {
                                self.ai_panel.model_catalogs.insert(k, catalog);
                            }
                            self.ai_panel.model_fetch_error = None;
                            if self.settings.ai.engine == AiEngine::DirectApi
                                && self.settings.ai.model.trim().is_empty()
                                && let Some(first) = first_model
                            {
                                let mut draft = self.settings.clone();
                                draft.ai.model = first;
                                let _ = self.save_settings(ctx, draft);
                            }
                        }
                        Err(err) => {
                            self.ai_panel.model_fetch_error = Some(err);
                        }
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.ai_panel.model_fetch_rx = None;
                    self.ai_panel.model_fetch_key = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if self.settings.ai_panel {
            self.ensure_ai_models(ctx, false);
        }

        let mut finished: Option<ai::AiEvent> = None;
        let mut inline_delta: Option<(u64, String)> = None;
        if let Some(job) = &mut self.ai_panel.active_job {
            loop {
                match job.rx.try_recv() {
                    Ok(ai::AiEvent::Delta(chunk)) => {
                        job.streaming_text.push_str(&chunk);
                        if job.inline_mode {
                            inline_delta = Some((job.tab_id, job.streaming_text.clone()));
                        }
                    }
                    Ok(done @ ai::AiEvent::Done { .. }) => {
                        finished = Some(done);
                        break;
                    }
                    Ok(err @ ai::AiEvent::Error(_)) => {
                        finished = Some(err);
                        break;
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        finished = Some(ai::AiEvent::Error(
                            tr("AI request stopped unexpectedly.").to_owned(),
                        ));
                        break;
                    }
                }
            }
        }
        if let Some((tab_id, text)) = inline_delta
            && let Some(Tab {
                content: Content::Query(query),
                ..
            }) = self.tabs.iter_mut().find(|t| t.id == tab_id)
        {
            query.assist.ai.streaming = text;
        }
        let Some(event) = finished else {
            return;
        };
        let Some(job) = self.ai_panel.active_job.take() else {
            return;
        };
        match event {
            ai::AiEvent::Done {
                full_text,
                updated_file_content,
            } => {
                if let Some(new_sql) = &updated_file_content
                    && let Some(Tab {
                        content: Content::Query(query),
                        ..
                    }) = self.tabs.iter_mut().find(|t| t.id == job.tab_id)
                {
                    let has_real_path = query.path.is_some();
                    editor::apply_ai_sql(
                        ctx,
                        job.tab_id,
                        query,
                        new_sql,
                        editor::AiApplyMode::ReplaceAll,
                    );
                    if has_real_path {
                        query.dirty = false;
                    }
                    self.notice(
                        tr("AI updated the backing SQL file and reloaded the tab."),
                        false,
                    );
                }

                if job.inline_mode {
                    let sql = ai::extract_sql_blocks(&full_text)
                        .into_iter()
                        .next()
                        .unwrap_or_else(|| full_text.trim().to_owned());
                    if let Some(Tab {
                        content: Content::Query(query),
                        ..
                    }) = self.tabs.iter_mut().find(|t| t.id == job.tab_id)
                    {
                        query.assist.ai.running = false;
                        query.assist.ai.streaming.clear();
                        if sql.is_empty() {
                            query.assist.ai.error =
                                Some(tr("AI returned an empty response.").to_owned());
                        } else {
                            query.assist.ai.preview_sql = Some(sql);
                        }
                    }
                } else {
                    self.ai_panel.messages.push(ai::ChatMessage {
                        role: ai::ChatRole::Assistant,
                        text: full_text,
                        updated_file: updated_file_content.map(|_| job.backing_file),
                    });
                }
            }
            ai::AiEvent::Error(err) => {
                if job.inline_mode {
                    if let Some(Tab {
                        content: Content::Query(query),
                        ..
                    }) = self.tabs.iter_mut().find(|t| t.id == job.tab_id)
                    {
                        query.assist.ai.running = false;
                        query.assist.ai.streaming.clear();
                        query.assist.ai.error = Some(err);
                    }
                } else {
                    self.ai_panel.error = Some(err);
                }
            }
            ai::AiEvent::Delta(_) => {}
        }
    }

    fn apply_ai_sql(
        &mut self,
        ctx: &Context,
        tab_id: u64,
        sql: String,
        mode: editor::AiApplyMode,
        close_inline: bool,
    ) {
        let auto_save = self.settings.ai.auto_save_backing_file;
        let mut saved_notice: Option<PathBuf> = None;
        let mut save_err: Option<String> = None;
        if let Some(Tab {
            content: Content::Query(query),
            ..
        }) = self.tabs.iter_mut().find(|t| t.id == tab_id)
        {
            editor::apply_ai_sql(ctx, tab_id, query, &sql, mode);
            if close_inline {
                query.assist.ai.open = false;
                query.assist.ai.preview_sql = None;
                query.assist.ai.error = None;
            }
            if auto_save && let Some(path) = query.path.clone() {
                match fs::write(&path, &query.sql) {
                    Ok(()) => {
                        query.dirty = false;
                        saved_notice = Some(path);
                    }
                    Err(e) => save_err = Some(e.to_string()),
                }
            }
            self.active = tab_id;
        }
        if let Some(path) = saved_notice {
            self.notice(
                msg!(
                    "Applied AI SQL and saved {}",
                    "已应用 AI SQL 并保存 {}",
                    path.display()
                ),
                false,
            );
        } else if let Some(err) = save_err {
            self.notice(
                msg!(
                    "Applied AI SQL, but auto-save failed: {err}",
                    "已应用 AI SQL，但自动保存失败：{err}"
                ),
                true,
            );
        }
    }

    fn run_ai_sql(&mut self, tab_id: u64, sql: String) {
        let Some(profile_id) = self
            .tabs
            .iter()
            .find(|t| t.id == tab_id)
            .and_then(|t| t.profile.clone())
        else {
            self.notice(tr("Select a MySQL connection before running SQL."), true);
            return;
        };
        if !self
            .sessions
            .get(&profile_id)
            .is_some_and(|s| s.info.is_some())
        {
            self.notice(tr("Connect to MySQL before running SQL."), true);
            return;
        }
        self.active = tab_id;
        self.run_sql(sql, profile_id, tab_id);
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
            Action::DuplicateConnection(id) => {
                if let Some(profile) = self.get_profile(&id) {
                    let mut copy = profile.clone();
                    copy.id = profiles::new_id();
                    copy.credential_id = None;
                    copy.pinned = false;
                    copy.name = msg!("{} (copy)", "{}（副本）", copy.name);
                    self.dialog = Some(Dialog::Connection(Box::new(dialog::Connection::new(
                        copy,
                        false,
                        self.settings.remember_password,
                    ))));
                }
            }
            Action::OpenMonitor(id, kind) => self.open_monitor(id, kind),
            Action::RefreshMonitor(tab_id) => self.refresh_monitor(tab_id),
            Action::KillProcess {
                tab,
                process_id,
                query_only,
            } => self.kill_process(tab, process_id, query_only),
            Action::SetServerVariable {
                tab,
                name,
                value,
                global,
            } => self.set_server_variable(tab, name, value, global),
            Action::OpenUsers(id) => self.open_users(id),
            Action::RefreshUsers(tab_id) => self.refresh_users(tab_id),
            Action::LoadAccountGrants { tab, user, host } => {
                self.load_account_grants(tab, user, host);
            }
            Action::RunAccountSql {
                tab,
                sql,
                summary,
                reload_users,
                reload_grants_for,
            } => self.run_account_sql(tab, sql, summary, reload_users, reload_grants_for),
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
            Action::ToggleConnectionFold(id) => {
                if !self.collapsed_connections.remove(&id) {
                    self.collapsed_connections.insert(id);
                }
            }
            Action::ToggleConnectionGroup(group) => {
                if !self.collapsed_groups.remove(&group) {
                    self.collapsed_groups.insert(group);
                }
            }
            Action::TogglePinConnection(id) => {
                if let Some(p) = self.profiles.iter_mut().find(|p| p.id == id) {
                    p.pinned = !p.pinned;
                    let pinned = p.pinned;
                    let name = p.name.clone();
                    if let Err(error) = profiles::save(&self.profiles) {
                        self.notice(
                            msg!(
                                "Could not save connections: {error}",
                                "无法保存连接：{error}"
                            ),
                            true,
                        );
                    } else {
                        self.notice(
                            if pinned {
                                msg!("Pinned {name}", "已置顶 {name}")
                            } else {
                                msg!("Unpinned {name}", "已取消置顶 {name}")
                            },
                            false,
                        );
                    }
                }
            }
            Action::CollapseAll(target) => match target {
                Some(id) => {
                    if let Some(session) = self.sessions.get_mut(&id) {
                        session.expanded.clear();
                        session.expanded_tables.clear();
                        for groups in session.groups.values_mut() {
                            for group in groups.values_mut() {
                                group.expanded = false;
                            }
                        }
                    }
                }
                None => {
                    for (id, session) in &mut self.sessions {
                        self.collapsed_connections.insert(id.clone());
                        session.expanded.clear();
                        session.expanded_tables.clear();
                        for groups in session.groups.values_mut() {
                            for group in groups.values_mut() {
                                group.expanded = false;
                            }
                        }
                    }
                }
            },
            Action::ToggleTableExpand(id, schema, table) => {
                if let Some(session) = self.sessions.get_mut(&id) {
                    let key = (schema.clone(), table.clone());
                    if !session.expanded_tables.remove(&key) {
                        session.expanded_tables.insert(key);
                        suggestions::load(session, suggestions::Need::Columns(schema, table));
                    }
                }
            }
            Action::UseSchema(id, schema) => {
                if let Some(session) = self.sessions.get_mut(&id)
                    && session.info.is_some()
                    && session.running.is_none()
                    && !session.cancelling
                    && session
                        .workers
                        .query
                        .send(db::QueryJob::UseSchema(schema))
                        .is_err()
                {
                    self.disconnect(&id);
                    self.notice(tr("The query session ended. Reconnect to run SQL."), true);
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
            Action::OpenObject(profile, object) => self.open_object(profile, object, None),
            Action::OpenDataPreview(profile, object) => {
                self.open_object(profile, object, Some(db::Inspection::Data))
            }
            Action::OpenDefinition(profile, object) => {
                self.open_object(profile, object, Some(db::Inspection::Definition))
            }
            Action::EditSchema(profile, schema) => {
                if let Some(session) = self.sessions.get(&profile).filter(|s| s.info.is_some()) {
                    if session
                        .workers
                        .browse
                        .send(db::Browse::SchemaMetadata {
                            schema: schema.clone(),
                        })
                        .is_ok()
                    {
                        self.notice(
                            msg!("Loading database {schema}…", "正在加载数据库 {schema}…"),
                            false,
                        );
                    } else {
                        self.notice(tr("The catalog session is unavailable."), true);
                    }
                }
            }
            Action::EditObject(profile, object) => {
                if let Some(session) = self.sessions.get(&profile).filter(|s| s.info.is_some()) {
                    let sent = match object.kind {
                        db::ObjectKind::Table => session
                            .workers
                            .browse
                            .send(db::Browse::TableStructure {
                                schema: object.schema.clone(),
                                table: object.name.clone(),
                            })
                            .is_ok(),
                        _ => session
                            .workers
                            .browse
                            .send(db::Browse::EditObjectDdl {
                                object: object.clone(),
                            })
                            .is_ok(),
                    };
                    if sent {
                        self.notice(
                            msg!(
                                "Loading {} for editing…",
                                "正在加载 {} 以进行编辑…",
                                object.name
                            ),
                            false,
                        );
                    } else {
                        self.notice(tr("The catalog session is unavailable."), true);
                    }
                }
            }
            Action::CreateObjectTemplate(profile, schema, kind) => {
                let db_id = db::identifier(&schema);
                let (title, sql) = match kind {
                    db::ObjectKind::Table => (
                        msg!("New table · {schema}", "新建表 · {schema}"),
                        format!(
                            "USE {db_id};\n\nCREATE TABLE {db_id}.`new_table` (\n    `id` BIGINT UNSIGNED NOT NULL AUTO_INCREMENT COMMENT 'Primary key',\n    `name` VARCHAR(128) NOT NULL DEFAULT '' COMMENT 'Name',\n    `created_at` DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,\n    PRIMARY KEY (`id`)\n) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COMMENT='';\n"
                        ),
                    ),
                    db::ObjectKind::View => (
                        msg!("New view · {schema}", "新建视图 · {schema}"),
                        format!(
                            "USE {db_id};\n\nCREATE OR REPLACE VIEW {db_id}.`new_view` AS\nSELECT 1 AS `id`;\n"
                        ),
                    ),
                    db::ObjectKind::Procedure => (
                        msg!("New procedure · {schema}", "新建存储过程 · {schema}"),
                        format!(
                            "USE {db_id};\nDROP PROCEDURE IF EXISTS {db_id}.`new_procedure`;\nDELIMITER $$\nCREATE PROCEDURE {db_id}.`new_procedure`()\nBEGIN\n    SELECT 1;\nEND$$\nDELIMITER ;\n"
                        ),
                    ),
                    db::ObjectKind::Function => (
                        msg!("New function · {schema}", "新建函数 · {schema}"),
                        format!(
                            "USE {db_id};\nDROP FUNCTION IF EXISTS {db_id}.`new_function`;\nDELIMITER $$\nCREATE FUNCTION {db_id}.`new_function`()\nRETURNS INT\nDETERMINISTIC\nBEGIN\n    RETURN 1;\nEND$$\nDELIMITER ;\n"
                        ),
                    ),
                    db::ObjectKind::Trigger => (
                        msg!("New trigger · {schema}", "新建触发器 · {schema}"),
                        format!(
                            "USE {db_id};\nDROP TRIGGER IF EXISTS {db_id}.`new_trigger`;\nDELIMITER $$\nCREATE TRIGGER {db_id}.`new_trigger`\nBEFORE INSERT ON {db_id}.`target_table`\nFOR EACH ROW\nBEGIN\n    -- trigger body\nEND$$\nDELIMITER ;\n"
                        ),
                    ),
                    db::ObjectKind::Event => (
                        msg!("New event · {schema}", "新建事件 · {schema}"),
                        format!(
                            "USE {db_id};\nDROP EVENT IF EXISTS {db_id}.`new_event`;\nDELIMITER $$\nCREATE EVENT {db_id}.`new_event`\nON SCHEDULE EVERY 1 DAY\nDO\nBEGIN\n    -- event body\nEND$$\nDELIMITER ;\n"
                        ),
                    ),
                };
                self.new_query_titled(Some(title), sql, Some(profile), None);
            }
            Action::LookupDefinition(tab, object) => self.lookup_definition(tab, object),
            Action::Inspect(kind, refresh) => self.inspect(kind, refresh),
            Action::NewQuery => self.new_query(String::new(), self.preferred.clone(), None),
            Action::DuplicateTab(id) => {
                if let Some((sql, profile)) = self.tabs.iter().find_map(|tab| match &tab.content {
                    Content::Query(q) if tab.id == id => Some((q.sql.clone(), tab.profile.clone())),
                    _ => None,
                }) {
                    self.new_query(sql, profile, None);
                }
            }
            Action::CloseOtherTabs(keep_id) => {
                let ids: Vec<_> = self
                    .tabs
                    .iter()
                    .filter(|t| {
                        t.id != keep_id && !matches!(&t.content, Content::Query(q) if q.dirty)
                    })
                    .map(|t| t.id)
                    .collect();
                for id in ids {
                    self.close_tab(id);
                }
                self.active = keep_id;
            }
            Action::CloseTabsRight(anchor_id) => {
                if let Some(pos) = self.tabs.iter().position(|t| t.id == anchor_id) {
                    let ids: Vec<_> = self.tabs[pos + 1..]
                        .iter()
                        .filter(|t| !matches!(&t.content, Content::Query(q) if q.dirty))
                        .map(|t| t.id)
                        .collect();
                    for id in ids {
                        self.close_tab(id);
                    }
                }
            }
            Action::CloseAllTabs => {
                let ids: Vec<_> = self
                    .tabs
                    .iter()
                    .filter(|t| !matches!(&t.content, Content::Query(q) if q.dirty))
                    .map(|t| t.id)
                    .collect();
                for id in ids {
                    self.close_tab(id);
                }
            }
            Action::SwitchTab(delta) => {
                if self.tabs.len() > 1
                    && let Some(pos) = self.tabs.iter().position(|t| t.id == self.active)
                {
                    let len = self.tabs.len() as isize;
                    let next = (pos as isize + delta).rem_euclid(len) as usize;
                    self.active = self.tabs[next].id;
                }
            }
            Action::ToggleAutoLimit => {
                let mut draft = self.settings.clone();
                draft.results.auto_limit = !draft.results.auto_limit;
                if let Err(error) = self.save_settings(ctx, draft) {
                    self.notice(
                        msg!("Could not save settings: {error}", "无法保存设置：{error}"),
                        true,
                    );
                }
            }
            Action::QueryPage {
                tab,
                page,
                page_size,
            } => {
                let target = self.tabs.iter().find_map(|t| match &t.content {
                    Content::Query(q) if t.id == tab => {
                        Some((t.profile.clone()?, q.last_executed_sql.clone()?))
                    }
                    _ => None,
                });
                if let Some((profile_id, sql)) = target {
                    self.run_sql_unchecked_opts(
                        sql,
                        profile_id,
                        tab,
                        Some((page, page_size)),
                        false,
                    );
                }
            }
            Action::CountQueryRows(tab) => {
                let target = self.tabs.iter().find_map(|t| match &t.content {
                    Content::Query(q) if t.id == tab && !q.counting_rows => {
                        Some((t.profile.clone()?, q.last_executed_sql.clone()?))
                    }
                    _ => None,
                });
                if let Some((profile_id, sql)) = target
                    && let Some(session) = self
                        .sessions
                        .get(&profile_id)
                        .filter(|s| s.info.is_some() && s.running.is_none() && !s.cancelling)
                {
                    if session
                        .workers
                        .query
                        .send(db::QueryJob::CountRows { tab, sql })
                        .is_ok()
                    {
                        if let Some(Tab {
                            content: Content::Query(q),
                            ..
                        }) = self.tabs.iter_mut().find(|t| t.id == tab)
                        {
                            q.counting_rows = true;
                        }
                    } else {
                        self.disconnect(&profile_id);
                        self.notice(tr("The query session ended. Reconnect to run SQL."), true);
                    }
                }
            }
            Action::EditSql(command) => {
                let tab = self.active;
                let editor_settings = self.settings.editor.clone();
                if let Some(query) = self.active_query() {
                    editor::command(ctx, tab, query, command, &editor_settings);
                }
            }
            Action::View(change) => self.change_view(ctx, change),
            Action::Settings => self.open_settings(dialog::SettingsPage::Appearance),
            Action::OpenAiSettings => self.open_settings(dialog::SettingsPage::Ai),
            Action::AiOpenInline => {
                if let Some(query) = self.active_query() {
                    editor::open_inline_ai(query);
                } else {
                    if !self.settings.ai_panel {
                        self.change_view(ctx, menu::View::AiPanel);
                    }
                    self.ai_panel.focus_input = true;
                }
            }
            Action::AiSendChat { tab, prompt } => {
                self.start_ai_request(ctx, tab, prompt, false);
            }
            Action::AiInlineGenerate { tab, prompt } => {
                self.start_ai_request(ctx, Some(tab), prompt, true);
            }
            Action::AiCancel => self.cancel_ai_request(),
            Action::AiApplySql {
                tab,
                sql,
                mode,
                close_inline,
            } => self.apply_ai_sql(ctx, tab, sql, mode, close_inline),
            Action::AiRunSql { tab, sql } => self.run_ai_sql(tab, sql),
            Action::AiSelectBackend { engine, agent } => {
                let mut draft = self.settings.clone();
                draft.ai.engine = engine;
                if let Some(kind) = agent {
                    draft.ai.agent_kind = kind;
                }
                if let Err(error) = self.save_settings(ctx, draft) {
                    self.notice(
                        msg!("Could not save settings: {error}", "无法保存设置：{error}"),
                        true,
                    );
                } else {
                    self.ensure_ai_models(ctx, false);
                }
            }
            Action::AiSelectModel(model_id) => {
                let mut draft = self.settings.clone();
                match draft.ai.engine {
                    AiEngine::DirectApi => draft.ai.model = model_id,
                    AiEngine::LocalAgent => draft.ai.agent_model = model_id,
                }
                if let Err(error) = self.save_settings(ctx, draft) {
                    self.notice(
                        msg!("Could not save settings: {error}", "无法保存设置：{error}"),
                        true,
                    );
                }
            }
            Action::AiSelectThinking(effort) => {
                let mut draft = self.settings.clone();
                draft.ai.thinking_effort = effort;
                if let Err(error) = self.save_settings(ctx, draft) {
                    self.notice(
                        msg!("Could not save settings: {error}", "无法保存设置：{error}"),
                        true,
                    );
                }
            }
            Action::AiRefreshModels => self.ensure_ai_models(ctx, true),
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
                let tab = self.active;
                if let Some(query) = self.active_query() {
                    editor::open_find(ctx, tab, query, false);
                }
            }
            Action::Replace => {
                let tab = self.active;
                if let Some(query) = self.active_query() {
                    editor::open_find(ctx, tab, query, true);
                }
            }
            Action::Shortcuts => self.dialog = Some(Dialog::Shortcuts),
            Action::CheckUpdates => self.start_update_check(ctx, true),
            Action::About => self.dialog = Some(Dialog::About),
            Action::Exit => ctx.send_viewport_cmd(ViewportCommand::Close),
            Action::QueryWith(profile, sql) => self.new_query(sql, Some(profile), None),
            Action::OpenConsole(profile, schema) => self.open_console(profile, schema),
            Action::ConsoleSubmit(tab) => self.console_submit(tab),
            Action::InsertSql(sql) => {
                if let Some(query) = self.active_query() {
                    query.sql = sql;
                    query.dirty = true;
                    query.history = false;
                    self.focus_editor = Some(self.active);
                } else {
                    self.new_query(sql, self.preferred.clone(), None);
                }
            }
            Action::OpenFile => self.open_file(),
            Action::SaveFile(as_new) => self.save_file(as_new),
            Action::Activate(id) => {
                self.active = id;
                if let Some(profile) = self.active_tab().and_then(|tab| tab.profile.clone()) {
                    self.preferred = Some(profile);
                }
            }
            Action::Close(id) => {
                if self.settings.confirm_close_dirty
                    && self.tabs.iter().any(|tab| {
                        tab.id == id && matches!(&tab.content, Content::Query(query) if query.dirty)
                    })
                {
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
            Action::Run => self.run(ctx, false, false),
            Action::RunAll => self.run(ctx, true, false),
            Action::Explain => self.run(ctx, false, true),
            Action::Commit(id) => {
                let tab = self.active;
                self.run_sql_unchecked("COMMIT;".into(), id, tab);
            }
            Action::Rollback(id) => {
                let tab = self.active;
                self.run_sql_unchecked("ROLLBACK;".into(), id, tab);
            }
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
            Action::Export => self.open_export_dialog(),
            Action::OpenImport {
                profile,
                schema,
                table,
            } => {
                if self.get_profile(&profile).is_some_and(|p| p.read_only) {
                    self.notice(tr("Read-only connection: write statement blocked."), true);
                } else {
                    let effective_schema = if schema.is_empty() {
                        self.sessions
                            .get(&profile)
                            .and_then(|s| s.default_schema.clone())
                            .unwrap_or_default()
                    } else {
                        schema
                    };
                    self.dialog = Some(Dialog::Import(Box::new(import_dialog::ImportDialog::new(
                        profile,
                        effective_schema,
                        table,
                    ))));
                }
            }
            Action::Cell(label, value) => {
                self.dialog = Some(Dialog::Cell {
                    label,
                    value,
                    pretty: true,
                })
            }
            Action::EditCell(row, col) => {
                let tab_id = self.active;
                if let Some(Tab {
                    content: Content::Object(inspector),
                    ..
                }) = self.tabs.iter().find(|t| t.id == tab_id)
                    && let Some(Load::Ready(grid)) = inspector.results.get(&db::Inspection::Data)
                    && let Some(col_name) = grid.columns.get(col)
                {
                    let (value, is_null) = match inspector.edits.updates.get(&(row, col)) {
                        Some(None) => (String::new(), true),
                        Some(Some(s)) => (s.clone(), false),
                        None => match grid.rows.get(row).and_then(|r| r.get(col)) {
                            Some(db::Cell::Null) | None => (String::new(), true),
                            Some(c) => (c.text().to_owned(), false),
                        },
                    };
                    self.dialog = Some(Dialog::EditCell {
                        tab: tab_id,
                        row,
                        col,
                        column_name: col_name.clone(),
                        value,
                        is_null,
                    });
                }
            }
            Action::ToggleDeleteRow(row) => {
                let tab_id = self.active;
                if let Some(Tab {
                    content: Content::Object(inspector),
                    ..
                }) = self.tabs.iter_mut().find(|t| t.id == tab_id)
                {
                    inspector.edits.toggle_delete(row);
                }
            }
            Action::AddTableRow => {
                let tab_id = self.active;
                if let Some(Tab {
                    content: Content::Object(inspector),
                    ..
                }) = self.tabs.iter().find(|t| t.id == tab_id)
                    && let Some(Load::Ready(grid)) = inspector.results.get(&db::Inspection::Data)
                {
                    let columns = grid.columns.clone();
                    let values = vec![(false, String::new()); columns.len()];
                    self.dialog = Some(Dialog::InsertRow {
                        tab: tab_id,
                        columns,
                        values,
                    });
                }
            }
            Action::ReviewTableEdits => {
                let tab_id = self.active;
                if let Some(tab) = self.tabs.iter().find(|t| t.id == tab_id)
                    && let Some(profile) = tab.profile.clone()
                    && let Content::Object(inspector) = &tab.content
                    && let Some(Load::Ready(grid)) = inspector.results.get(&db::Inspection::Data)
                {
                    match inspector.edits.generate_sql(&inspector.object, grid) {
                        Ok(sql) => {
                            self.dialog = Some(Dialog::ReviewEdits {
                                tab: tab_id,
                                profile,
                                sql,
                            });
                        }
                        Err(err) => self.notice(tr(err), true),
                    }
                }
            }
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
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_workspace();
    }

    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        let size = ctx.content_rect().size();
        if size.x >= 400.0 && size.y >= 300.0 {
            self.last_window_size = Some((size.x, size.y));
        }
        locale::set(self.settings.language);
        style::sync(ctx, self.settings.accent);
        self.process_events();
        self.poll_ai(ctx);
        self.sync_active_tab_context(ctx);
        if ctx.input(|input| input.viewport().close_requested())
            && !self.allow_exit
            && ((self.settings.confirm_close_dirty
                && self
                    .tabs
                    .iter()
                    .any(|tab| matches!(&tab.content, Content::Query(query) if query.dirty)))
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
                (
                    Modifiers::CTRL | Modifiers::SHIFT,
                    Key::Enter,
                    Action::RunAll,
                ),
                (Modifiers::CTRL, Key::Enter, Action::Run),
                (Modifiers::CTRL, Key::E, Action::Explain),
                (Modifiers::CTRL, Key::T, Action::NewQuery),
                (Modifiers::CTRL, Key::W, Action::Close(self.active)),
                (Modifiers::CTRL, Key::O, Action::OpenFile),
                (Modifiers::CTRL, Key::Comma, Action::Settings),
                (Modifiers::CTRL, Key::F, Action::Find),
                (Modifiers::CTRL, Key::H, Action::Replace),
                (Modifiers::CTRL, Key::B, Action::View(menu::View::Sidebar)),
                (
                    Modifiers::CTRL | Modifiers::SHIFT,
                    Key::A,
                    Action::View(menu::View::AiPanel),
                ),
                (Modifiers::CTRL, Key::K, Action::AiOpenInline),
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
                    Key::Tab,
                    Action::SwitchTab(-1),
                ),
                (Modifiers::CTRL, Key::Tab, Action::SwitchTab(1)),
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

        #[cfg(windows)]
        {
            chrome::sync_native_frame(ctx);
            chrome::resize_handles(ctx);
        }
        let mut actions = Vec::new();
        menu::show(ctx, self, &mut actions);
        if self.settings.status_bar {
            workspace::footer(ctx, self, &mut actions);
        }
        if self.settings.sidebar {
            sidebar::show(ctx, self, &mut actions);
        }
        if self.settings.ai_panel {
            ai_panel::show(ctx, self, &mut actions);
        }
        workspace::show(ctx, self, &mut actions);
        if !actions.is_empty() {
            for action in actions {
                self.action(ctx, action);
            }
            ctx.request_repaint();
        }
        dialog::show(ctx, self);
        #[cfg(windows)]
        chrome::paint_window_border(ctx);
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
    assert_eq!(style::palette().accent, style::rgb(0xC4B5FD));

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
