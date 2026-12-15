use locale::{msg, tr};
mod ai_panel;
mod app_ai;
mod app_events;
mod app_files;
mod backup_dialog;
mod chart;
#[cfg(windows)]
mod chrome;
mod console;
mod data_tools_ui;
mod dev_tools_ui;
mod dialog;
mod editor;
mod edits;
mod er_diagram;
mod explain_view;
mod grid;
mod import_dialog;
mod locale;
mod menu;
mod monitor;
mod palette;
mod query_builder;
mod record_view;
mod result_diff;
mod scheduler_ui;
mod schema_diff_dialog;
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
    hash::{Hash, Hasher},
    path::PathBuf,
    sync::mpsc,
    time::{Duration, Instant},
};

const SQL_FILE_LIMIT: u64 = 4 * 1024 * 1024;
const SQL_VIEW_FILE_LIMIT: u64 = 32 * 1024 * 1024;

fn encode_sql_file(sql: &str, crlf: bool, has_bom: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(sql.len() + if has_bom { 3 } else { 0 } + 32);
    if has_bom {
        out.extend_from_slice(b"\xEF\xBB\xBF");
    }
    if crlf {
        let mut prev_cr = false;
        for b in sql.bytes() {
            if b == b'\n' && !prev_cr {
                out.push(b'\r');
            }
            out.push(b);
            prev_cr = b == b'\r';
        }
    } else {
        out.extend_from_slice(sql.as_bytes());
    }
    out
}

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

#[derive(Default)]
struct SidebarSearch {
    query: String,
    include_system: bool,
    loading: bool,
    results: Vec<db::SchemaObject>,
    error: Option<String>,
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
    no_backslash_escapes: bool,
    schemas: Load<Vec<String>>,
    expanded: HashSet<String>,
    groups: HashMap<String, HashMap<db::ObjectKind, ObjectGroup>>,
    search: SidebarSearch,
}

enum PendingExecution {
    RunSql {
        tab_id: u64,
        sql: String,
        server_page: Option<(usize, usize)>,
        reset_count: bool,
    },
    VisualExplain {
        tab_id: u64,
        sql: String,
        tab_schema: Option<String>,
        analyze: bool,
    },
}

impl PendingExecution {
    fn tab_id(&self) -> u64 {
        match self {
            Self::RunSql { tab_id, .. } | Self::VisualExplain { tab_id, .. } => *tab_id,
        }
    }
}

#[derive(Default)]
struct ObjectGroup {
    expanded: bool,
    objects: Option<Load<Vec<db::SchemaObject>>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ResultViewMode {
    #[default]
    Grid,
    Form,
    Chart,
    Explain,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum EditorSplit {
    #[default]
    None,
    Vertical,
    Horizontal,
}

impl EditorSplit {
    fn from_saved(s: Option<&str>) -> Self {
        match s {
            Some("vertical") => Self::Vertical,
            Some("horizontal") => Self::Horizontal,
            _ => Self::None,
        }
    }

    fn as_saved(self) -> Option<String> {
        match self {
            Self::None => None,
            Self::Vertical => Some("vertical".into()),
            Self::Horizontal => Some("horizontal".into()),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum EditorPane {
    #[default]
    Primary,
    Secondary,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum HistoryStatusFilter {
    #[default]
    All,
    Success,
    Error,
}

#[derive(Clone)]
struct PinnedResult {
    id: u64,
    title: String,
    sql_preview: String,
    elapsed: Duration,
    grid: db::Grid,
    selection: grid::Selection,
    view_mode: ResultViewMode,
    chart: chart::ChartState,
    form_filter: String,
}

struct Query {
    selections: HashMap<usize, grid::Selection>,
    assist: Box<editor::Assist>,
    schema: Option<String>,
    sql: String,
    last_executed_sql: Option<String>,
    path: Option<PathBuf>,
    crlf: bool,
    has_bom: bool,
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
    dedicated: Option<Box<db::DedicatedSession>>,
    explain: Box<explain_view::ExplainTabState>,
    result_view_mode: ResultViewMode,
    chart: chart::ChartState,
    form_filter: String,
    split_mode: EditorSplit,
    split_ratio: f32,
    active_pane: EditorPane,
    secondary_sql: String,
    secondary_assist: Option<Box<editor::Assist>>,
    pinned_results: Vec<PinnedResult>,
    active_pinned: Option<u64>,
    next_pin_id: u64,
    timeout_override_secs: Option<u16>,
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
    data_form_view: bool,
    form_filter: String,
    edits: edits::TableEdits,
    foreign_keys: Vec<db::TableForeignKeyDef>,
    fk_rx: Option<mpsc::Receiver<Result<Vec<db::TableForeignKeyDef>, db::Failure>>>,
    fk_loaded: bool,
    nl_filter_open: bool,
    nl_filter_prompt: String,
    nl_filter_rx: Option<mpsc::Receiver<ai::AiEvent>>,
    nl_filter_error: Option<String>,
    definition_find: editor::FindBar,
    definition_scroll_to_caret: bool,
}

enum Content {
    Query(Query),
    Object(Inspector),
    Console(console::Console),
    Monitor(monitor::Monitor),
    Users(users::UsersView),
    SchemaDiff(Box<schema_diff_dialog::SchemaDiffView>),
    ErDiagram(Box<er_diagram::ErDiagramView>),
    GlobalSearch(Box<data_tools_ui::GlobalSearchView>),
    DataTransfer(Box<data_tools_ui::DataTransferView>),
    DataCompare(Box<data_tools_ui::DataCompareView>),
    DataDictionary(Box<dev_tools_ui::DataDictionaryView>),
    Codegen(Box<dev_tools_ui::CodegenView>),
    MockData(Box<dev_tools_ui::MockDataView>),
    QueryBuilder(Box<query_builder::QueryBuilderView>),
    Scheduler(Box<scheduler_ui::SchedulerView>),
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
    schema: Option<String>,
    sql: String,
    elapsed: std::time::Duration,
    returned_rows: Option<u64>,
    affected_rows: Option<u64>,
    error: bool,
    reopen: bool,
    timestamp: u64,
}

#[derive(Clone)]
enum PendingAdminWrite {
    SetVariable {
        tab: u64,
        profile_id: String,
        name: String,
        value: String,
        global: bool,
    },
    AccountSql {
        tab: u64,
        profile_id: String,
        sql: String,
        summary: String,
        reload_users: bool,
        reload_grants_for: Option<(String, String)>,
    },
    TableMaintenance {
        profile_id: String,
        schema: String,
        table: String,
        op: db::TableMaintenanceOp,
    },
}

enum Dialog {
    Connection(Box<dialog::Connection>),
    Remove(String),
    Close(u64),
    Exit,
    ConfirmDisconnect {
        profile_id: String,
        connection_name: String,
    },
    ConfirmAdminWrite {
        connection_name: String,
        summary: String,
        sql: String,
        pending: PendingAdminWrite,
    },
    AiRemoteConsent {
        endpoint_host: String,
        pending_tab: Option<u64>,
        pending_prompt: String,
        pending_inline: bool,
    },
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
        connection_name: String,
        environment: profiles::Environment,
        sql: String,
        statements: Vec<db::TableEditStmt>,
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
    Palette(palette::PaletteState),
    Snippets(palette::SnippetsDialogState),
    SqlParams(palette::SqlParamsDialogState),
    BackupRestore(Box<backup_dialog::BackupRestoreDialog>),
    ResultDiff(Box<result_diff::ResultDiffState>),
    ProfileTransfer {
        feedback: Option<(String, bool)>,
    },
    MaintenanceResult {
        title: String,
        sql: String,
        grid: db::Grid,
    },
}

#[derive(Clone)]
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
    UseTabSchema(u64, String, String),
    NewQueryInSchema(String, String),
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
    RevertCellEdit(usize, usize),
    ToggleDeleteRow(usize),
    AddTableRow,
    ReviewTableEdits,
    OpenPalette(palette::PaletteMode),
    OpenSnippets,
    SaveSelectionAsSnippet(String),
    InsertOrRunSnippet(String),
    OpenSchemaDiff,
    OpenMigrationSql {
        profile_id: String,
        schema: String,
        sql: String,
    },
    OpenBackupRestore,
    OpenBackupForSchema(String, String),
    OpenRestoreForSchema(String, String),
    StreamRunTabScript(u64),
    OpenErDiagram(String, String),
    VisualExplain {
        tab: u64,
        analyze: bool,
    },
    AiOptimizeExplain {
        tab: u64,
        prompt: String,
    },
    ToggleDedicatedSession(u64),
    OpenProfileTransfer,
    PinDiffBaseline(String, db::Grid),
    CompareWithBaseline(String, db::Grid),
    CompareRows {
        columns: Vec<String>,
        left_label: String,
        right_label: String,
        left: Vec<String>,
        right: Vec<String>,
    },
    JumpForeignKey {
        profile: String,
        schema: String,
        table: String,
        column: String,
        value: String,
    },
    ToggleMaskReveal(u64),
    AiApproveProbe {
        sql: String,
    },
    NlFilterSubmit {
        tab: u64,
        prompt: String,
    },
    PinResultTab(u64),
    ClosePinnedResult(u64, u64),
    SetEditorSplit(u64, EditorSplit),
    SetTabTimeout(u64, Option<u16>),
    RunTableMaintenance {
        profile: String,
        schema: String,
        table: String,
        op: db::TableMaintenanceOp,
    },
    ExplainQueryInNewTab {
        profile: String,
        schema: Option<String>,
        sql: String,
    },
    AskAiPrompt {
        prompt: String,
    },
    OpenGlobalSearch(Option<(String, String)>),
    OpenDataTransfer(Option<(String, String)>),
    OpenDataCompare(Option<(String, String, String)>),
    OpenTableWithFilter {
        profile: String,
        schema: String,
        table: String,
        where_clause: String,
    },
    OpenDataDictionary(Option<(String, String)>),
    OpenCodegen(Option<(String, String, String)>),
    OpenMockData(Option<(String, String, String)>),
    OpenQueryBuilder(String, String),
    OpenScheduler,
    RunScheduledTaskNow(String),
}

pub struct App {
    settings: Preferences,
    profiles: Vec<Profile>,
    snippets: Vec<crate::snippets::SavedSnippet>,
    diff_baseline: Option<(String, db::Grid)>,
    masking_revealed: HashSet<u64>,
    profile_read_failed: bool,
    sessions: HashMap<String, Session>,
    collapsed_connections: HashSet<String>,
    collapsed_groups: HashSet<String>,
    tabs: Vec<Tab>,
    active: u64,
    next: u64,
    preferred: Option<String>,
    filter: String,
    filter_prev: String,
    filter_changed_at: Option<Instant>,
    filter_submit_now: bool,
    pending_after_connect: HashMap<String, PendingExecution>,
    history_filter: String,
    history_conn_filter: String,
    history_status_filter: HistoryStatusFilter,
    notice: Option<(String, bool)>,
    history: VecDeque<History>,
    last_sql: HashMap<String, String>,
    last_window_size: Option<(f32, f32)>,
    last_window_pos: Option<(f32, f32)>,
    last_autosave: Instant,
    last_saved_workspace_sig: u64,
    workspace_dirty: bool,
    dialog: Option<Dialog>,
    allow_exit: bool,
    focus_editor: Option<u64>,
    next_lookup: u64,
    lookup: Option<PendingLookup>,
    about_icon: Option<TextureHandle>,
    startup_update_rx: Option<mpsc::Receiver<Result<updater::CheckStatus, String>>>,
    offline_export_rx: Option<mpsc::Receiver<Result<(usize, PathBuf), String>>>,
    available_update: Option<updater::ReleaseInfo>,
    pending_table_refresh: Option<(String, String, String)>,
    ai_panel: ai_panel::AiPanelState,
    scheduled_tasks: Vec<crate::scheduler::ScheduledTask>,
    running_scheduled_tasks: HashMap<String, mpsc::Receiver<crate::scheduler::TaskRunLog>>,
    last_schedule_tick: Instant,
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
        let snippets = crate::snippets::load().unwrap_or_default();
        let mut app = Self {
            settings,
            preferred: profiles.first().map(|p| p.id.clone()),
            profile_read_failed,
            profiles,
            snippets,
            diff_baseline: None,
            masking_revealed: HashSet::new(),
            notice,
            sessions: HashMap::new(),
            collapsed_connections: HashSet::new(),
            collapsed_groups: HashSet::new(),
            tabs: Vec::new(),
            active: 0,
            next: 1,
            filter: String::new(),
            filter_prev: String::new(),
            filter_changed_at: None,
            filter_submit_now: false,
            pending_after_connect: HashMap::new(),
            history_filter: String::new(),
            history_conn_filter: String::new(),
            history_status_filter: HistoryStatusFilter::All,
            history: VecDeque::new(),
            last_sql: HashMap::new(),
            last_window_size: None,
            last_window_pos: None,
            last_autosave: Instant::now(),
            last_saved_workspace_sig: 0,
            workspace_dirty: false,
            dialog: None,
            allow_exit: false,
            focus_editor: None,
            next_lookup: 0,
            lookup: None,
            about_icon: None,
            startup_update_rx: None,
            offline_export_rx: None,
            available_update: None,
            pending_table_refresh: None,
            ai_panel: ai_panel::AiPanelState::default(),
            scheduled_tasks: crate::scheduler::load(),
            running_scheduled_tasks: HashMap::new(),
            last_schedule_tick: Instant::now(),
        };
        if cfg!(not(test)) && app.settings.check_updates_on_startup {
            app.startup_update_rx = Some(updater::check_latest_async(ctx.clone()));
        }
        let outcome = session_store::load_with_warning();
        if let Some(warning) = outcome.warning {
            app.notice.get_or_insert((warning, true));
        }
        let saved = outcome.state;
        for item in saved.history.into_iter().take(app.settings.history_limit) {
            app.history.push_back(History {
                profile_id: item.profile_id,
                connection: item.connection,
                schema: item.schema,
                sql: item.sql,
                elapsed: std::time::Duration::from_millis(item.elapsed_ms),
                returned_rows: item.returned_rows,
                affected_rows: item.affected_rows,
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
                let split_mode = EditorSplit::from_saved(tab.split_mode.as_deref());
                let assist = Box::new(editor::Assist::for_sql(&tab.sql));
                app.tabs.push(Tab {
                    id,
                    name,
                    profile,
                    content: Content::Query(Query {
                        selections: HashMap::new(),
                        assist,
                        schema: tab.schema,
                        sql: tab.sql,
                        last_executed_sql: None,
                        path: tab.path,
                        crlf: false,
                        has_bom: false,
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
                        dedicated: None,
                        explain: Box::default(),
                        result_view_mode: ResultViewMode::Grid,
                        chart: chart::ChartState::default(),
                        form_filter: String::new(),
                        split_mode,
                        split_ratio: 0.5,
                        active_pane: EditorPane::Primary,
                        secondary_sql: tab.secondary_sql,
                        secondary_assist: None,
                        pinned_results: Vec::new(),
                        active_pinned: None,
                        next_pin_id: 1,
                        timeout_override_secs: tab.timeout_override_secs,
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

    fn build_workspace_state(&self) -> session_store::WorkspaceState {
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
                    schema: q.schema.clone(),
                    sql: session_store::truncate_for_save(&q.sql),
                    path: q.path.clone(),
                    dirty: q.dirty,
                    result_fraction: q.result_fraction,
                    split_mode: q.split_mode.as_saved(),
                    secondary_sql: session_store::truncate_for_save(&q.secondary_sql),
                    timeout_override_secs: q.timeout_override_secs,
                });
            }
        }
        let history = self
            .history
            .iter()
            .map(|h| session_store::SavedHistory {
                profile_id: h.profile_id.clone(),
                connection: h.connection.clone(),
                schema: h.schema.clone(),
                sql: h.sql.clone(),
                elapsed_ms: h.elapsed.as_millis() as u64,
                returned_rows: h.returned_rows,
                affected_rows: h.affected_rows,
                error: h.error,
                reopen: h.reopen,
                timestamp: h.timestamp,
            })
            .collect();
        let (window_width, window_height) = self
            .last_window_size
            .map_or((None, None), |(w, h)| (Some(w), Some(h)));
        let (window_x, window_y) = self
            .last_window_pos
            .map_or((None, None), |(x, y)| (Some(x), Some(y)));
        session_store::WorkspaceState {
            tabs: saved_tabs,
            active_index,
            history,
            window_width,
            window_height,
            window_x,
            window_y,
        }
    }

    fn workspace_sig(&self) -> u64 {
        let mut h = DefaultHasher::new();
        self.active.hash(&mut h);
        self.history.len().hash(&mut h);
        for tab in &self.tabs {
            if let Content::Query(q) = &tab.content {
                tab.id.hash(&mut h);
                tab.name.hash(&mut h);
                tab.profile.hash(&mut h);
                q.schema.hash(&mut h);
                q.path.hash(&mut h);
                q.dirty.hash(&mut h);
                q.sql.len().hash(&mut h);
                if q.sql.len() <= 256 * 1024 {
                    q.sql.hash(&mut h);
                }
            }
        }
        h.finish()
    }

    fn save_workspace_sync(&self) {
        let _ = session_store::save(self.build_workspace_state());
    }

    fn save_workspace_async(&mut self) {
        self.workspace_dirty = false;
        self.last_autosave = Instant::now();
        self.last_saved_workspace_sig = self.workspace_sig();
        if cfg!(test) {
            return;
        }
        session_store::save_async(self.build_workspace_state());
    }

    fn new_query_titled(
        &mut self,
        title: Option<String>,
        sql: String,
        profile: Option<String>,
        schema: Option<String>,
        path: Option<PathBuf>,
    ) {
        self.new_query_with_format(title, sql, profile, schema, path, false, false);
    }

    #[allow(clippy::too_many_arguments)]
    fn new_query_with_format(
        &mut self,
        title: Option<String>,
        sql: String,
        profile: Option<String>,
        schema: Option<String>,
        path: Option<PathBuf>,
        crlf: bool,
        has_bom: bool,
    ) {
        let id = self.next;
        self.next += 1;
        let schema = schema.or_else(|| {
            profile
                .as_deref()
                .and_then(|pid| self.sessions.get(pid))
                .and_then(|s| s.default_schema.clone())
        });
        let name = title.unwrap_or_else(|| {
            path.as_ref().and_then(|path| path.file_name()).map_or_else(
                || msg!("Query {id}", "查询 {id}"),
                |name| name.to_string_lossy().into_owned(),
            )
        });
        let assist = Box::new(editor::Assist::for_sql(&sql));
        self.tabs.push(Tab {
            id,
            name,
            profile,
            content: Content::Query(Query {
                selections: HashMap::new(),
                assist,
                schema,
                sql,
                last_executed_sql: None,
                path,
                crlf,
                has_bom,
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
                dedicated: None,
                explain: Box::default(),
                result_view_mode: ResultViewMode::Grid,
                chart: chart::ChartState::default(),
                form_filter: String::new(),
                split_mode: EditorSplit::None,
                split_ratio: 0.5,
                active_pane: EditorPane::Primary,
                secondary_sql: String::new(),
                secondary_assist: None,
                pinned_results: Vec::new(),
                active_pinned: None,
                next_pin_id: 1,
                timeout_override_secs: None,
            }),
        });
        self.active = id;
        self.focus_editor = Some(id);
        self.workspace_dirty = true;
    }

    fn new_query(&mut self, sql: String, profile: Option<String>, path: Option<PathBuf>) {
        self.new_query_titled(None, sql, profile, None, path);
    }

    fn use_schema(&mut self, id: &str, schema: String, notify: bool) {
        if let Some(session) = self.sessions.get_mut(id)
            && session.info.is_some()
            && session.running.is_none()
            && !session.cancelling
            && session
                .workers
                .query
                .send(db::QueryJob::UseSchema { schema, notify })
                .is_err()
        {
            self.disconnect(id);
            self.notice(tr("The query session ended. Reconnect to run SQL."), true);
        }
    }

    fn activate_tab(&mut self, id: u64) {
        self.active = id;
        let active_info = self.active_tab().and_then(|tab| {
            let profile = tab.profile.clone()?;
            let schema = match &tab.content {
                Content::Query(q) => q.schema.clone(),
                _ => None,
            };
            Some((profile, schema))
        });
        if let Some((profile, schema)) = active_info {
            self.preferred = Some(profile.clone());
            if let Some(schema) = schema
                && self
                    .sessions
                    .get(&profile)
                    .is_some_and(|s| s.default_schema.as_deref() != Some(schema.as_str()))
            {
                self.use_schema(&profile, schema, false);
            }
        }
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
                None,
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
        session
            .workers
            .kill_process_now(tab_id, process_id, query_only);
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
        if let Some(profile) = self.get_profile(&profile_id) {
            if profile.read_only {
                self.notice(tr("Read-only connection: write statement blocked."), true);
                return;
            }
            if profile.environment == profiles::Environment::Production
                && self.settings.confirm_production_writes
            {
                let preview = db::format_set_variable_sql(&name, &value, global)
                    .unwrap_or_else(|_| format!("SET GLOBAL {name} = {value}"));
                let summary = msg!("Update variable {name}", "修改系统变量 {name}");
                self.dialog = Some(Dialog::ConfirmAdminWrite {
                    connection_name: profile.name.clone(),
                    summary,
                    sql: preview,
                    pending: PendingAdminWrite::SetVariable {
                        tab: tab_id,
                        profile_id,
                        name,
                        value,
                        global,
                    },
                });
                return;
            }
        }
        self.execute_confirmed_admin_write(PendingAdminWrite::SetVariable {
            tab: tab_id,
            profile_id,
            name,
            value,
            global,
        });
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
        if let Some(profile) = self.get_profile(&profile_id) {
            if profile.read_only {
                self.notice(tr("Read-only connection: write statement blocked."), true);
                return;
            }
            if profile.environment == profiles::Environment::Production
                && self.settings.confirm_production_writes
            {
                let display_sql = if crate::sql::contains_sensitive_secret(&sql) {
                    "/* [redacted credential statement] */".to_owned()
                } else {
                    sql.clone()
                };
                self.dialog = Some(Dialog::ConfirmAdminWrite {
                    connection_name: profile.name.clone(),
                    summary: summary.clone(),
                    sql: display_sql,
                    pending: PendingAdminWrite::AccountSql {
                        tab: tab_id,
                        profile_id,
                        sql,
                        summary,
                        reload_users,
                        reload_grants_for,
                    },
                });
                return;
            }
        }
        self.execute_confirmed_admin_write(PendingAdminWrite::AccountSql {
            tab: tab_id,
            profile_id,
            sql,
            summary,
            reload_users,
            reload_grants_for,
        });
    }

    fn execute_confirmed_admin_write(&mut self, pending: PendingAdminWrite) {
        match pending {
            PendingAdminWrite::SetVariable {
                tab,
                profile_id,
                name,
                value,
                global,
            } => {
                if self.get_profile(&profile_id).is_some_and(|p| p.read_only) {
                    self.notice(tr("Read-only connection: write statement blocked."), true);
                    return;
                }
                let Some(session) = self.sessions.get(&profile_id).filter(|s| s.info.is_some())
                else {
                    return;
                };
                if session
                    .workers
                    .browse
                    .send(db::Browse::SetVariable {
                        tab,
                        name,
                        value,
                        global,
                    })
                    .is_err()
                {
                    self.notice(tr("The catalog session is unavailable."), true);
                }
            }
            PendingAdminWrite::AccountSql {
                tab,
                profile_id,
                sql,
                summary,
                reload_users,
                reload_grants_for,
            } => {
                if self.get_profile(&profile_id).is_some_and(|p| p.read_only) {
                    self.notice(tr("Read-only connection: write statement blocked."), true);
                    return;
                }
                let Some(session) = self.sessions.get(&profile_id).filter(|s| s.info.is_some())
                else {
                    return;
                };
                if session
                    .workers
                    .browse
                    .send(db::Browse::RunAccountSql {
                        tab,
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
            PendingAdminWrite::TableMaintenance {
                profile_id,
                schema,
                table,
                op,
            } => {
                if op.is_mutating() && self.get_profile(&profile_id).is_some_and(|p| p.read_only) {
                    self.notice(tr("Read-only connection: write statement blocked."), true);
                    return;
                }
                let Some(session) = self.sessions.get(&profile_id).filter(|s| s.info.is_some())
                else {
                    self.notice(tr("Connect to MySQL first."), true);
                    return;
                };
                if session
                    .workers
                    .browse
                    .send(db::Browse::TableMaintenance {
                        schema: schema.clone(),
                        table: table.clone(),
                        op,
                    })
                    .is_ok()
                {
                    self.notice(
                        msg!(
                            "Running {} on `{schema}`.`{table}`…",
                            "正在对 `{schema}`.`{table}` 执行 {}…",
                            op.keyword()
                        ),
                        false,
                    );
                } else {
                    self.notice(tr("The catalog session is unavailable."), true);
                }
            }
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
                    None,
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
                self.run_sql_opts(None, sql, pid, tab_id, None, false);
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

    fn active_object(&mut self) -> Option<&mut Inspector> {
        self.tabs
            .iter_mut()
            .find(|tab| tab.id == self.active)
            .and_then(|tab| {
                if let Content::Object(inspector) = &mut tab.content {
                    Some(inspector)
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

    #[cfg(test)]
    fn connect(&mut self, ctx: &Context, profile: Profile, password: String) {
        self.connect_with_ssh_secret(ctx, profile, password, None);
    }

    fn connect_with_ssh_secret(
        &mut self,
        ctx: &Context,
        profile: Profile,
        password: String,
        ssh_secret: Option<String>,
    ) {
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
                workers: db::Workers::new_with_ssh_secret(
                    &profile,
                    password,
                    ssh_secret,
                    timeout,
                    ctx.clone(),
                ),
                info: None,
                running: None,
                cancelling: false,
                in_transaction: false,
                no_backslash_escapes: false,
                schemas: Load::Loading,
                expanded: HashSet::new(),
                groups: HashMap::new(),
                search: SidebarSearch::default(),
            },
        );
        self.notice(
            msg!("Connecting to {}…", "正在连接 {}…", profile.name),
            false,
        );
    }

    fn initiate_connect(&mut self, ctx: &Context, profile: Profile) -> bool {
        let ssh_secret = match profile
            .ssh
            .as_ref()
            .filter(|s| s.enabled)
            .and_then(|s| s.ssh_credential_id.as_deref())
        {
            Some(ssh_cred) => match profiles::password(ssh_cred) {
                Ok(secret) => Some(secret),
                Err(_) => {
                    self.dialog = Some(Dialog::Connection(Box::new(dialog::Connection::new(
                        profile,
                        true,
                        self.settings.remember_password,
                    ))));
                    return false;
                }
            },
            None => None,
        };
        if let Some(credential) = &profile.credential_id
            && let Ok(password) = profiles::password(credential)
        {
            self.connect_with_ssh_secret(ctx, profile, password, ssh_secret);
            true
        } else {
            self.dialog = Some(Dialog::Connection(Box::new(dialog::Connection::new(
                profile,
                true,
                self.settings.remember_password,
            ))));
            false
        }
    }

    fn poll_sidebar_search(&mut self, ctx: &Context) {
        let trimmed = self.filter.trim().to_lowercase();
        if trimmed != self.filter_prev {
            self.filter_prev = trimmed.clone();
            self.filter_changed_at = (!trimmed.is_empty()).then(Instant::now);
            if trimmed.is_empty() {
                for session in self.sessions.values_mut() {
                    session.search = SidebarSearch::default();
                }
                return;
            }
        }
        if trimmed.is_empty() {
            return;
        }
        const DEBOUNCE: Duration = Duration::from_millis(180);
        let immediate = std::mem::take(&mut self.filter_submit_now);
        if !immediate && let Some(changed_at) = self.filter_changed_at {
            let elapsed = changed_at.elapsed();
            if elapsed < DEBOUNCE {
                ctx.request_repaint_after(DEBOUNCE - elapsed);
                return;
            }
        }
        let include_system = self.settings.system_schemas;
        for session in self.sessions.values_mut() {
            if session.info.is_none() {
                continue;
            }
            if session.search.query != trimmed || session.search.include_system != include_system {
                session.search.query = trimmed.clone();
                session.search.include_system = include_system;
                session.search.loading = true;
                session.search.error = None;
                let _ = session.workers.browse.send(db::Browse::SearchObjects {
                    query: trimmed.clone(),
                    include_system,
                });
            }
        }
    }

    fn execute_pending_after_connect(&mut self, pid: String, pending: PendingExecution) {
        let tab_id = pending.tab_id();
        let tab_valid = self.tabs.iter().any(|t| {
            t.id == tab_id
                && t.profile.as_deref() == Some(pid.as_str())
                && matches!(t.content, Content::Query(_))
        });
        if !tab_valid {
            return;
        }
        match pending {
            PendingExecution::RunSql {
                tab_id,
                sql,
                server_page,
                reset_count,
            } => {
                self.run_sql_unchecked_opts(None, sql, pid, tab_id, server_page, reset_count);
            }
            PendingExecution::VisualExplain {
                tab_id,
                sql,
                tab_schema,
                analyze,
            } => {
                self.start_visual_explain(tab_id, pid, tab_schema, sql, analyze);
            }
        }
    }

    fn start_visual_explain(
        &mut self,
        tab: u64,
        pid: String,
        tab_schema: Option<String>,
        sql: String,
        analyze: bool,
    ) {
        let Some(session) = self.sessions.get(&pid).filter(|s| s.info.is_some()) else {
            self.notice(tr("Connect to MySQL before running EXPLAIN."), true);
            return;
        };
        let effective_schema = tab_schema.or_else(|| session.default_schema.clone());
        match session
            .workers
            .run_explain_async(sql.clone(), effective_schema, analyze)
        {
            Ok(rx) => {
                if let Some(Tab {
                    content: Content::Query(q),
                    ..
                }) = self.tabs.iter_mut().find(|t| t.id == tab)
                {
                    q.explain.sql = sql;
                    q.explain.loading = true;
                    q.explain.plan = None;
                    q.explain.rx = Some(rx);
                    q.history = false;
                    q.result_view_mode = ResultViewMode::Explain;
                }
            }
            Err(e) => self.notice(e, true),
        }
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

    #[cfg_attr(not(test), allow(dead_code))]
    fn save_profile(
        &mut self,
        profile: Profile,
        password: Option<&str>,
        remember: bool,
    ) -> Result<Profile, String> {
        self.save_profile_with_ssh_secret(profile, password, None, remember)
    }

    fn save_profile_with_ssh_secret(
        &mut self,
        mut profile: Profile,
        password: Option<&str>,
        ssh_secret: Option<&str>,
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
        let previous_ssh = profile
            .ssh
            .as_mut()
            .and_then(|s| s.ssh_credential_id.take());
        if let Some(ssh) = &mut profile.ssh
            && ssh.enabled
        {
            ssh.ssh_credential_id = if !remember {
                None
            } else if let Some(sec) = ssh_secret {
                if sec.is_empty() {
                    None
                } else {
                    let cred = format!("{}-ssh-{}", std::process::id(), profiles::new_id());
                    Some(profiles::store_password(&cred, sec)?)
                }
            } else {
                previous_ssh.clone()
            };
        }
        let changed = profile.credential_id != previous;
        let new_ssh_cred = profile
            .ssh
            .as_ref()
            .and_then(|s| s.ssh_credential_id.clone());
        let ssh_changed = new_ssh_cred != previous_ssh;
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
            if ssh_changed && let Some(cred) = &new_ssh_cred {
                let _ = profiles::forget_password(cred);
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
        if ssh_changed && let Some(prev_ssh) = previous_ssh {
            let _ = profiles::forget_password(&prev_ssh);
        }
        Ok(profile)
    }

    fn remove_profile(&mut self, id: &str) {
        let credential = self
            .get_profile(id)
            .and_then(|profile| profile.credential_id.clone());
        let ssh_credential = self
            .get_profile(id)
            .and_then(|p| p.ssh.as_ref())
            .and_then(|s| s.ssh_credential_id.clone());
        let mut list = self.profiles.clone();
        list.retain(|p| p.id != id);
        match self.persist(list) {
            Ok(()) => {
                if let Some(ssh_cred) = ssh_credential {
                    let _ = profiles::forget_password(&ssh_cred);
                }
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

    fn apply_table_ddl(&mut self, profile_id: String, schema: String, table: String, sql: String) {
        self.pending_table_refresh = Some((profile_id.clone(), schema, table));
        let tab_id = self.active;
        self.run_sql(sql, profile_id, tab_id);
    }

    fn run_sql(&mut self, sql: String, profile_id: String, tab_id: u64) {
        self.run_sql_opts(None, sql, profile_id, tab_id, None, true);
    }

    pub(super) fn run_sql_with_ctx(
        &mut self,
        ctx: &Context,
        sql: String,
        profile_id: String,
        tab_id: u64,
    ) {
        self.run_sql_opts(Some(ctx), sql, profile_id, tab_id, None, true);
    }

    fn run_sql_opts(
        &mut self,
        ctx: Option<&Context>,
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
        self.run_sql_unchecked_opts(ctx, sql, profile_id, tab_id, server_page, reset_count);
    }

    pub(super) fn run_sql_unchecked(
        &mut self,
        ctx: Option<&Context>,
        sql: String,
        profile_id: String,
        tab_id: u64,
    ) {
        self.run_sql_unchecked_opts(ctx, sql, profile_id, tab_id, None, true);
    }

    fn run_sql_unchecked_opts(
        &mut self,
        ctx: Option<&Context>,
        sql: String,
        profile_id: String,
        tab_id: u64,
        server_page: Option<(usize, usize)>,
        reset_count: bool,
    ) {
        if sql.trim().is_empty() {
            return;
        }
        // Route to dedicated independent session if this Query tab has one active
        let dedicated_schema = self
            .sessions
            .get(&profile_id)
            .and_then(|s| s.default_schema.clone());
        let tab_timeout_ms = self.tabs.iter().find_map(|t| match &t.content {
            Content::Query(q) if t.id == tab_id => {
                q.timeout_override_secs.map(|secs| u64::from(secs) * 1000)
            }
            _ => None,
        });
        let has_dedicated = self.tabs.iter().any(|t| {
            t.id == tab_id && matches!(&t.content, Content::Query(q) if q.dedicated.is_some())
        });
        if has_dedicated {
            let row_limit = self.settings.results.query_rows;
            let auto_limit = self.settings.results.auto_limit;
            let mut failed_send = false;
            if let Some(Tab {
                content: Content::Query(q),
                ..
            }) = self.tabs.iter_mut().find(|t| t.id == tab_id)
                && let Some(ded) = &mut q.dedicated
            {
                if ded.info.is_none() || ded.running {
                    return;
                }
                let schema = q.schema.clone().or(dedicated_schema);
                if ded
                    .query
                    .send(db::QueryJob::Execute(db::Run {
                        tab: tab_id,
                        sql: sql.clone(),
                        schema,
                        row_limit,
                        auto_limit,
                        server_page,
                        max_execution_time_ms: tab_timeout_ms,
                    }))
                    .is_ok()
                {
                    ded.running = true;
                    q.last_executed_sql = Some(sql.clone());
                    q.history = false;
                    q.active_pinned = None;
                    if reset_count {
                        q.total_row_count = None;
                        q.counting_rows = false;
                        q.page_jump.clear();
                    }
                } else {
                    q.dedicated = None;
                    failed_send = true;
                }
            }
            if failed_send {
                self.notice(
                    tr("The dedicated session ended. Re-enable or run on the shared session."),
                    true,
                );
            } else {
                self.notice(tr("Running on dedicated session…"), false);
            }
            return;
        }
        let session_state = self
            .sessions
            .get(&profile_id)
            .map(|s| (s.info.is_some(), s.running.is_some() || s.cancelling));
        match session_state {
            Some((true, false)) => {}
            Some((true, true)) => {
                self.notice(tr("A query is already running on this connection."), true);
                return;
            }
            Some((false, _)) => {
                let conn_name = self
                    .get_profile(&profile_id)
                    .map_or_else(|| profile_id.clone(), |p| p.name.clone());
                self.pending_after_connect.insert(
                    profile_id,
                    PendingExecution::RunSql {
                        tab_id,
                        sql,
                        server_page,
                        reset_count,
                    },
                );
                self.notice(
                    msg!(
                        "Connecting to {conn_name}… SQL will run once connected.",
                        "正在连接 {conn_name}，连接成功后将自动执行 SQL…"
                    ),
                    false,
                );
                return;
            }
            None => {
                if let Some(ctx) = ctx
                    && let Some(profile) = self.get_profile(&profile_id).cloned()
                {
                    let conn_name = profile.name.clone();
                    self.pending_after_connect.insert(
                        profile_id,
                        PendingExecution::RunSql {
                            tab_id,
                            sql,
                            server_page,
                            reset_count,
                        },
                    );
                    if self.initiate_connect(ctx, profile) {
                        self.notice(
                            msg!(
                                "Connecting to {conn_name}… SQL will run once connected.",
                                "正在连接 {conn_name}，连接成功后将自动执行 SQL…"
                            ),
                            false,
                        );
                    } else {
                        self.notice(
                            msg!(
                                "Enter password to connect {conn_name} and run SQL.",
                                "请输入 {conn_name} 的密码，连接成功后将自动执行 SQL。"
                            ),
                            false,
                        );
                    }
                } else {
                    self.notice(tr("Connect to MySQL first."), true);
                }
                return;
            }
        }
        let Some(session) = self
            .sessions
            .get(&profile_id)
            .filter(|s| s.info.is_some() && s.running.is_none() && !s.cancelling)
        else {
            return;
        };
        let schema = self
            .tabs
            .iter()
            .find_map(|t| match &t.content {
                Content::Query(q) if t.id == tab_id => q.schema.clone(),
                _ => None,
            })
            .or_else(|| session.default_schema.clone());
        if session
            .workers
            .query
            .send(db::QueryJob::Execute(db::Run {
                tab: tab_id,
                sql: sql.clone(),
                schema,
                row_limit: self.settings.results.query_rows,
                auto_limit: self.settings.results.auto_limit,
                server_page,
                max_execution_time_ms: tab_timeout_ms,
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
            q.active_pinned = None;
            if reset_count {
                q.total_row_count = None;
                q.counting_rows = false;
                q.page_jump.clear();
            }
        }
        self.last_sql.insert(profile_id, sql);
        self.notice(tr("Running query…"), false);
    }

    fn record_history(
        &mut self,
        profile_id: String,
        connection: String,
        schema: Option<String>,
        sql: String,
        report: &db::RunReport,
    ) {
        let error = report.failure.is_some();
        let mut grid_rows = 0u64;
        let mut has_grid = false;
        let mut affected_sum = 0u64;
        let mut has_status = false;
        for out in &report.outputs {
            match out {
                db::Output::Grid(g) => {
                    has_grid = true;
                    grid_rows = grid_rows.saturating_add(g.total_rows as u64);
                }
                db::Output::Status { affected, .. } => {
                    has_status = true;
                    affected_sum = affected_sum.saturating_add(*affected);
                }
            }
        }
        let sensitive = crate::sql::contains_sensitive_secret(&sql);
        let reopen = !sensitive && sql.len() <= 128 * 1024;
        let sql = if sensitive {
            "/* [redacted sensitive statement] */".to_owned()
        } else if reopen {
            sql
        } else {
            format!("{}…", sql.chars().take(400).collect::<String>())
        };
        let timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        self.history.push_front(History {
            profile_id,
            connection,
            schema,
            sql,
            elapsed: report.elapsed,
            returned_rows: has_grid.then_some(grid_rows),
            affected_rows: has_status.then_some(affected_sum),
            error,
            reopen,
            timestamp,
        });
        self.history.truncate(self.settings.history_limit);
        self.save_workspace_async();
    }

    fn run(&mut self, ctx: &Context, run_all: bool, explain: bool) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let Content::Query(query) = &tab.content else {
            return;
        };
        let Some(id) = tab.profile.clone() else {
            self.notice(tr("Select a MySQL connection first."), true);
            return;
        };
        let tab_id = tab.id;
        let tab_name = tab.name.clone();
        let page_size = query
            .server_page_size
            .unwrap_or(self.settings.results.page_size);
        let (editor_tab, sql_src, is_large_readonly, selected_line_sql) = if query.split_mode
            != EditorSplit::None
            && query.active_pane == EditorPane::Secondary
        {
            let sec_readonly = query
                .secondary_assist
                .as_deref()
                .is_some_and(editor::Assist::is_large_readonly);
            let sel_line = query
                .secondary_assist
                .as_deref()
                .and_then(|a| a.viewer_selected_line_slice(&query.secondary_sql))
                .map(str::to_owned);
            (
                editor::pane_editor_id(tab_id, EditorPane::Secondary),
                query.secondary_sql.as_str(),
                sec_readonly,
                sel_line,
            )
        } else {
            let sel_line = query
                .assist
                .viewer_selected_line_slice(&query.sql)
                .map(str::to_owned);
            (
                tab_id,
                query.sql.as_str(),
                query.assist.is_large_readonly(),
                sel_line,
            )
        };
        let mut sql = if is_large_readonly {
            if !run_all && let Some(line_sql) = selected_line_sql {
                line_sql
            } else if !explain {
                self.open_stream_runner_for_tab(tab_id);
                return;
            } else {
                self.notice(
                    tr("Select a line or switch to edit mode to run EXPLAIN on a large script."),
                    true,
                );
                return;
            }
        } else {
            editor::active_sql(ctx, editor_tab, sql_src, run_all)
        };
        if sql.trim().is_empty() {
            return;
        }
        if !explain && !run_all {
            let params = crate::snippets::extract_sql_params(&sql);
            if !params.is_empty() {
                self.dialog = Some(Dialog::SqlParams(palette::SqlParamsDialogState::new(
                    tab_name, sql, tab_id, id, params, true,
                )));
                return;
            }
        }
        if explain {
            sql = format!("EXPLAIN {sql}");
        }
        let server_page =
            (!run_all && !explain && self.settings.results.auto_limit).then_some((0, page_size));
        self.run_sql_opts(Some(ctx), sql, id, tab_id, server_page, true);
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
                data_form_view: false,
                form_filter: String::new(),
                edits: edits::TableEdits::default(),
                foreign_keys: Vec::new(),
                fk_rx: None,
                fk_loaded: false,
                nl_filter_open: false,
                nl_filter_prompt: String::new(),
                nl_filter_rx: None,
                nl_filter_error: None,
                definition_find: editor::FindBar::default(),
                definition_scroll_to_caret: false,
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
        let tab_schema = self.active_tab().and_then(|t| match &t.content {
            Content::Object(inspector) => Some(inspector.object.schema.clone()),
            Content::Query(query) => query.schema.clone(),
            _ => None,
        });
        if object.schema.is_none() {
            object.schema = tab_schema.or_else(|| session.default_schema.clone());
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
        if kind == db::Inspection::Data
            && inspector.object.kind == db::ObjectKind::Table
            && !inspector.fk_loaded
            && inspector.fk_rx.is_none()
            && let Ok(rx) = session.workers.load_table_fks_async(
                inspector.object.schema.clone(),
                inspector.object.name.clone(),
            )
        {
            inspector.fk_rx = Some(rx);
        }
    }

    fn stage_table_cell(&mut self, tab_id: u64, row: usize, col: usize, value: Option<String>) {
        let result = if let Some(Tab {
            content: Content::Object(inspector),
            ..
        }) = self.tabs.iter_mut().find(|t| t.id == tab_id)
            && let Some(Load::Ready(grid)) = inspector.results.get(&db::Inspection::Data)
        {
            Some(inspector.edits.stage_cell(row, col, value, grid))
        } else {
            None
        };
        if let Some(Err(err)) = result {
            self.notice(tr(err), true);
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

    fn apply_table_edits(
        &mut self,
        tab_id: u64,
        profile_id: String,
        sql: String,
        statements: Vec<db::TableEditStmt>,
    ) {
        if statements.is_empty() {
            return;
        }
        if self.get_profile(&profile_id).is_some_and(|p| p.read_only) {
            self.notice(tr("Read-only connection: write statement blocked."), true);
            return;
        }
        let Some(session) = self
            .sessions
            .get(&profile_id)
            .filter(|s| s.info.is_some() && s.running.is_none() && !s.cancelling)
        else {
            self.notice(
                tr("Connection is busy or offline. Finish the active query before applying table edits."),
                true,
            );
            return;
        };
        if session.in_transaction {
            self.notice(
                tr("Commit or roll back the open transaction on this connection before applying inline table edits."),
                true,
            );
            return;
        }
        if session
            .workers
            .query
            .send(db::QueryJob::ApplyTableEdits {
                tab: tab_id,
                statements,
            })
            .is_err()
        {
            self.disconnect(&profile_id);
            self.notice(tr("The query session ended. Reconnect to run SQL."), true);
            return;
        }
        if let Some(session) = self.sessions.get_mut(&profile_id) {
            session.running = Some(tab_id);
        }
        self.last_sql.insert(profile_id, sql);
        self.notice(tr("Applying table changes…"), false);
    }

    fn tab_has_unsaved(tab: &Tab) -> bool {
        match &tab.content {
            Content::Query(query) => query.dirty,
            Content::Object(inspector) => !inspector.edits.is_empty(),
            Content::Console(_)
            | Content::Monitor(_)
            | Content::Users(_)
            | Content::SchemaDiff(_)
            | Content::ErDiagram(_)
            | Content::GlobalSearch(_)
            | Content::DataTransfer(_)
            | Content::DataCompare(_)
            | Content::DataDictionary(_)
            | Content::Codegen(_)
            | Content::MockData(_)
            | Content::QueryBuilder(_)
            | Content::Scheduler(_) => false,
        }
    }

    fn has_open_transactions(&self) -> bool {
        self.sessions.values().any(|s| s.in_transaction)
            || self.tabs.iter().any(|t| {
                matches!(
                    &t.content,
                    Content::Query(q) if q.dedicated.as_ref().is_some_and(|d| d.in_transaction)
                )
            })
    }

    fn open_settings(&mut self, page: dialog::SettingsPage) {
        self.dialog = Some(Dialog::Settings {
            draft: Box::new(self.settings.clone()),
            error: None,
            page,
            ai: Box::new(dialog::AiSettingsDraft::from_settings(&self.settings.ai)),
        });
    }

    fn close_tab(&mut self, id: u64) {
        self.pending_after_connect.retain(|_, p| p.tab_id() != id);
        if let Some(index) = self.tabs.iter().position(|tab| tab.id == id) {
            self.tabs.remove(index);
            ai::remove_draft_file(id);
            self.workspace_dirty = true;
            if self.active == id {
                let next_id = self
                    .tabs
                    .get(index.min(self.tabs.len().saturating_sub(1)))
                    .map_or(0, |t| t.id);
                if next_id == 0 {
                    self.active = 0;
                } else {
                    self.activate_tab(next_id);
                }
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
                    self.initiate_connect(ctx, profile);
                }
            }
            Action::Disconnect(id) => {
                if let Some(session) = self
                    .sessions
                    .get(&id)
                    .filter(|s| s.running.is_none() && !s.cancelling)
                {
                    if session.in_transaction {
                        let connection_name = self
                            .get_profile(&id)
                            .map_or_else(|| id.clone(), |p| p.name.clone());
                        self.dialog = Some(Dialog::ConfirmDisconnect {
                            profile_id: id,
                            connection_name,
                        });
                    } else {
                        self.disconnect(&id);
                        self.notice(tr("Disconnected"), false);
                    }
                }
            }
            Action::Remove(id) => self.dialog = Some(Dialog::Remove(id)),
            Action::Refresh(id) => {
                if let Some(session) = self.sessions.get_mut(&id)
                    && session.info.is_some()
                    && !matches!(session.schemas, Load::Loading)
                {
                    session.columns.clear();
                    session.search.query.clear();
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
                if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == self.active)
                    && tab.profile.as_deref() == Some(id.as_str())
                    && let Content::Query(query) = &mut tab.content
                {
                    query.schema = Some(schema.clone());
                }
                self.use_schema(&id, schema, true);
            }
            Action::UseTabSchema(tab_id, profile_id, schema) => {
                if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id)
                    && let Content::Query(query) = &mut tab.content
                {
                    query.schema = Some(schema.clone());
                }
                self.use_schema(&profile_id, schema, true);
            }
            Action::NewQueryInSchema(profile, schema) => {
                self.preferred = Some(profile.clone());
                self.new_query_titled(
                    None,
                    String::new(),
                    Some(profile.clone()),
                    Some(schema.clone()),
                    None,
                );
                if self
                    .sessions
                    .get(&profile)
                    .is_some_and(|s| s.default_schema.as_deref() != Some(schema.as_str()))
                {
                    self.use_schema(&profile, schema, false);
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
                    session.search.query.clear();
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
                self.new_query_titled(Some(title), sql, Some(profile), Some(schema), None);
            }
            Action::LookupDefinition(tab, object) => self.lookup_definition(tab, object),
            Action::Inspect(kind, refresh) => self.inspect(kind, refresh),
            Action::NewQuery => self.new_query(String::new(), self.preferred.clone(), None),
            Action::DuplicateTab(id) => {
                if let Some((sql, profile, schema)) =
                    self.tabs.iter().find_map(|tab| match &tab.content {
                        Content::Query(q) if tab.id == id => {
                            Some((q.sql.clone(), tab.profile.clone(), q.schema.clone()))
                        }
                        _ => None,
                    })
                {
                    self.new_query_titled(None, sql, profile, schema, None);
                }
            }
            Action::CloseOtherTabs(keep_id) => {
                let ids: Vec<_> = self
                    .tabs
                    .iter()
                    .filter(|t| t.id != keep_id && !Self::tab_has_unsaved(t))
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
                        .filter(|t| !Self::tab_has_unsaved(t))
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
                    .filter(|t| !Self::tab_has_unsaved(t))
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
                    let target = self.tabs[next].id;
                    self.activate_tab(target);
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
                        Some(ctx),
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
                    Content::Query(q) if t.id == tab && !q.counting_rows => Some((
                        t.profile.clone()?,
                        q.last_executed_sql.clone()?,
                        q.schema.clone(),
                        q.dedicated.is_some(),
                    )),
                    _ => None,
                });
                if let Some((profile_id, sql, tab_schema, is_dedicated)) = target {
                    if is_dedicated {
                        let fallback_schema = self
                            .sessions
                            .get(&profile_id)
                            .and_then(|s| s.default_schema.clone());
                        if let Some(Tab {
                            content: Content::Query(q),
                            ..
                        }) = self.tabs.iter_mut().find(|t| t.id == tab)
                            && let Some(ded) = &mut q.dedicated
                            && ded.info.is_some()
                            && !ded.running
                        {
                            let schema = tab_schema.or(fallback_schema);
                            if ded
                                .query
                                .send(db::QueryJob::CountRows { tab, sql, schema })
                                .is_ok()
                            {
                                q.counting_rows = true;
                            }
                        }
                    } else if let Some(session) = self
                        .sessions
                        .get(&profile_id)
                        .filter(|s| s.info.is_some() && s.running.is_none() && !s.cancelling)
                    {
                        let schema = tab_schema.or_else(|| session.default_schema.clone());
                        if session
                            .workers
                            .query
                            .send(db::QueryJob::CountRows { tab, sql, schema })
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
            }
            Action::EditSql(command) => {
                let tab = self.active;
                let editor_settings = self.settings.editor.clone();
                if let Some(query) = self.active_query() {
                    editor::with_active_pane(tab, query, |ed_tab, q| {
                        editor::command(ctx, ed_tab, q, command, &editor_settings);
                    });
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
                    editor::with_active_pane(tab, query, |ed_tab, q| {
                        editor::open_find(ctx, ed_tab, q, false);
                    });
                } else if let Some(inspector) = self.active_object()
                    && inspector.kind == db::Inspection::Definition
                {
                    let sql = inspector
                        .results
                        .get(&db::Inspection::Definition)
                        .and_then(|load| match load {
                            Load::Ready(grid) => inspector.object.kind.definition(grid),
                            _ => None,
                        })
                        .map(|cell| cell.text().to_owned())
                        .unwrap_or_default();
                    editor::open_definition_find(ctx, tab, &sql, &mut inspector.definition_find);
                }
            }
            Action::Replace => {
                let tab = self.active;
                if let Some(query) = self.active_query() {
                    editor::with_active_pane(tab, query, |ed_tab, q| {
                        editor::open_find(ctx, ed_tab, q, true);
                    });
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
                    query.assist.changed();
                    query.assist.sync_large_mode(query.sql.len());
                    self.focus_editor = Some(self.active);
                    self.workspace_dirty = true;
                } else {
                    self.new_query(sql, self.preferred.clone(), None);
                }
            }
            Action::OpenFile => self.open_file(),
            Action::SaveFile(as_new) => self.save_file(as_new),
            Action::Activate(id) => self.activate_tab(id),
            Action::Close(id) => {
                if self.settings.confirm_close_dirty
                    && self
                        .tabs
                        .iter()
                        .any(|tab| tab.id == id && Self::tab_has_unsaved(tab))
                {
                    self.dialog = Some(Dialog::Close(id));
                } else {
                    self.close_tab(id);
                }
            }
            Action::Bind(profile) => {
                let default_schema = self
                    .sessions
                    .get(&profile)
                    .and_then(|s| s.default_schema.clone());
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
                if let Content::Query(query) = &mut tab.content {
                    query.schema = default_schema;
                    query.dedicated = None;
                }
                self.preferred = Some(profile);
            }
            Action::Run => self.run(ctx, false, false),
            Action::RunAll => self.run(ctx, true, false),
            Action::Explain => self.run(ctx, false, true),
            Action::Commit(id) => {
                let tab = self.active;
                self.run_sql_unchecked(None, "COMMIT;".into(), id, tab);
            }
            Action::Rollback(id) => {
                let tab = self.active;
                self.run_sql_unchecked(None, "ROLLBACK;".into(), id, tab);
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
                        self.active_tab()
                            .filter(|t| t.profile.as_deref() == Some(profile.as_str()))
                            .and_then(|t| match &t.content {
                                Content::Query(q) => q.schema.clone(),
                                _ => None,
                            })
                            .or_else(|| {
                                self.sessions
                                    .get(&profile)
                                    .and_then(|s| s.default_schema.clone())
                            })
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
                let mut err_msg: Option<&'static str> = None;
                let mut modal_data: Option<Dialog> = None;
                if let Some(Tab {
                    content: Content::Object(inspector),
                    ..
                }) = self.tabs.iter().find(|t| t.id == tab_id)
                    && let Some(Load::Ready(grid)) = inspector.results.get(&db::Inspection::Data)
                    && let Some(col_name) = grid.columns.get(col)
                {
                    let orig_cell = grid.rows.get(row).and_then(|r| r.get(col));
                    if matches!(orig_cell, Some(db::Cell::Truncated(_))) {
                        err_msg = Some(
                            "Cannot edit a truncated value (> 64 KiB) inline without risking data loss.",
                        );
                    } else if grid.column_meta.get(col).is_some_and(|m| m.is_binary) {
                        err_msg = Some("Binary / BLOB columns cannot be edited inline.");
                    } else {
                        let (value, is_null) = match inspector.edits.updates.get(&(row, col)) {
                            Some(None) => (String::new(), true),
                            Some(Some(s)) => (s.clone(), false),
                            None => match orig_cell {
                                Some(db::Cell::Null) | None => (String::new(), true),
                                Some(c) => (c.text().to_owned(), false),
                            },
                        };
                        modal_data = Some(Dialog::EditCell {
                            tab: tab_id,
                            row,
                            col,
                            column_name: col_name.clone(),
                            value,
                            is_null,
                        });
                    }
                }
                if let Some(msg) = err_msg {
                    self.notice(tr(msg), true);
                } else if let Some(dlg) = modal_data {
                    self.dialog = Some(dlg);
                }
            }
            Action::RevertCellEdit(row, col) => {
                let tab_id = self.active;
                if let Some(Tab {
                    content: Content::Object(inspector),
                    ..
                }) = self.tabs.iter_mut().find(|t| t.id == tab_id)
                {
                    inspector.edits.revert_cell(row, col);
                }
            }
            Action::ToggleDeleteRow(row) => {
                let tab_id = self.active;
                let res = if let Some(Tab {
                    content: Content::Object(inspector),
                    ..
                }) = self.tabs.iter_mut().find(|t| t.id == tab_id)
                    && let Some(Load::Ready(grid)) = inspector.results.get(&db::Inspection::Data)
                {
                    Some(inspector.edits.toggle_delete(row, grid))
                } else {
                    None
                };
                if let Some(Err(err)) = res {
                    self.notice(tr(err), true);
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
                    && let Some(profile_id) = tab.profile.clone()
                    && let Content::Object(inspector) = &tab.content
                    && let Some(Load::Ready(grid)) = inspector.results.get(&db::Inspection::Data)
                {
                    if self.get_profile(&profile_id).is_some_and(|p| p.read_only) {
                        self.notice(tr("Read-only connection: write statement blocked."), true);
                        return;
                    }
                    if self
                        .sessions
                        .get(&profile_id)
                        .is_some_and(|s| s.in_transaction)
                    {
                        self.notice(
                            tr("Commit or roll back the open transaction on this connection before applying inline table edits."),
                            true,
                        );
                        return;
                    }
                    let no_backslash = self
                        .sessions
                        .get(&profile_id)
                        .is_some_and(|s| s.no_backslash_escapes);
                    let (connection_name, environment) = self.get_profile(&profile_id).map_or_else(
                        || (profile_id.clone(), profiles::Environment::Default),
                        |p| (p.name.clone(), p.environment),
                    );
                    match inspector
                        .edits
                        .generate_statements(&inspector.object, grid, no_backslash)
                    {
                        Ok(statements) => {
                            let sql = statements
                                .iter()
                                .map(|s| s.sql.as_str())
                                .collect::<Vec<_>>()
                                .join("\n");
                            self.dialog = Some(Dialog::ReviewEdits {
                                tab: tab_id,
                                profile: profile_id,
                                connection_name,
                                environment,
                                sql,
                                statements,
                            });
                        }
                        Err(err) => self.notice(tr(err), true),
                    }
                }
            }
            Action::OpenPalette(mode) => {
                self.dialog = Some(Dialog::Palette(palette::PaletteState::new(mode)));
            }
            Action::OpenSnippets => {
                self.dialog = Some(Dialog::Snippets(palette::SnippetsDialogState::new(None)));
            }
            Action::SaveSelectionAsSnippet(sql) => {
                self.dialog = Some(Dialog::Snippets(palette::SnippetsDialogState::new(Some(
                    sql,
                ))));
            }
            Action::InsertOrRunSnippet(id) => {
                if let Some(snip) = self.snippets.iter().find(|s| s.id == id).cloned() {
                    let params = crate::snippets::extract_sql_params(&snip.sql);
                    if !params.is_empty() {
                        let tab = self.active;
                        let profile_id = self
                            .active_tab()
                            .and_then(|t| t.profile.clone())
                            .or_else(|| self.preferred.clone())
                            .unwrap_or_default();
                        self.dialog = Some(Dialog::SqlParams(palette::SqlParamsDialogState::new(
                            snip.title, snip.sql, tab, profile_id, params, false,
                        )));
                    } else {
                        self.action(ctx, Action::InsertSql(snip.sql));
                    }
                }
            }
            Action::OpenSchemaDiff => {
                let default_profile = self
                    .active_tab()
                    .and_then(|t| t.profile.clone())
                    .or_else(|| self.preferred.clone())
                    .unwrap_or_default();
                let default_schema = self
                    .active_tab()
                    .and_then(|t| match &t.content {
                        Content::Query(q) => q.schema.clone(),
                        Content::Object(i) => Some(i.object.schema.clone()),
                        _ => None,
                    })
                    .or_else(|| {
                        self.sessions
                            .get(&default_profile)
                            .and_then(|s| s.default_schema.clone())
                    })
                    .unwrap_or_default();
                let id = self.next;
                self.next += 1;
                self.tabs.push(Tab {
                    id,
                    name: tr("Schema Diff").into(),
                    profile: (!default_profile.is_empty()).then_some(default_profile.clone()),
                    content: Content::SchemaDiff(Box::new(
                        schema_diff_dialog::SchemaDiffView::new(default_profile, default_schema),
                    )),
                });
                self.active = id;
            }
            Action::OpenMigrationSql {
                profile_id,
                schema,
                sql,
            } => {
                let title = msg!("Migration · {schema}", "迁移脚本 · {schema}");
                self.new_query_titled(
                    Some(title),
                    sql,
                    (!profile_id.is_empty()).then_some(profile_id),
                    (!schema.is_empty()).then_some(schema),
                    None,
                );
            }
            Action::OpenBackupRestore => {
                let pid = self
                    .active_tab()
                    .and_then(|t| t.profile.clone())
                    .or_else(|| self.preferred.clone())
                    .unwrap_or_default();
                let schema = self
                    .active_tab()
                    .and_then(|t| match &t.content {
                        Content::Query(q) => q.schema.clone(),
                        Content::Object(i) => Some(i.object.schema.clone()),
                        _ => None,
                    })
                    .or_else(|| {
                        self.sessions
                            .get(&pid)
                            .and_then(|s| s.default_schema.clone())
                    })
                    .unwrap_or_default();
                self.dialog = Some(Dialog::BackupRestore(Box::new(
                    backup_dialog::BackupRestoreDialog::new(
                        pid,
                        schema,
                        backup_dialog::BackupMode::ExportSql,
                    ),
                )));
            }
            Action::OpenBackupForSchema(pid, schema) => {
                self.dialog = Some(Dialog::BackupRestore(Box::new(
                    backup_dialog::BackupRestoreDialog::new(
                        pid,
                        schema,
                        backup_dialog::BackupMode::ExportSql,
                    ),
                )));
            }
            Action::OpenRestoreForSchema(pid, schema) => {
                self.dialog = Some(Dialog::BackupRestore(Box::new(
                    backup_dialog::BackupRestoreDialog::new(
                        pid,
                        schema,
                        backup_dialog::BackupMode::RestoreScript,
                    ),
                )));
            }
            Action::StreamRunTabScript(tab_id) => {
                self.open_stream_runner_for_tab(tab_id);
            }
            Action::OpenErDiagram(profile_id, schema) => {
                if let Some(existing) = self.tabs.iter().find_map(|t| match &t.content {
                    Content::ErDiagram(er)
                        if t.profile.as_deref() == Some(profile_id.as_str())
                            && er.schema == schema =>
                    {
                        Some(t.id)
                    }
                    _ => None,
                }) {
                    self.active = existing;
                    return;
                }
                let Some(session) = self.sessions.get(&profile_id).filter(|s| s.info.is_some())
                else {
                    self.notice(tr("Connect to MySQL to open the ER diagram."), true);
                    return;
                };
                match session.workers.load_er_diagram_async(schema.clone()) {
                    Ok(rx) => {
                        let id = self.next;
                        self.next += 1;
                        self.tabs.push(Tab {
                            id,
                            name: msg!("ER · {schema}", "ER 图 · {schema}"),
                            profile: Some(profile_id),
                            content: Content::ErDiagram(Box::new(er_diagram::ErDiagramView::new(
                                schema, rx,
                            ))),
                        });
                        self.active = id;
                    }
                    Err(e) => self.notice(e, true),
                }
            }
            Action::VisualExplain { tab, analyze } => {
                let target = self.tabs.iter().find_map(|t| match &t.content {
                    Content::Query(q) if t.id == tab => {
                        let (ed_tab, src) = if q.split_mode != EditorSplit::None
                            && q.active_pane == EditorPane::Secondary
                        {
                            (
                                editor::pane_editor_id(tab, EditorPane::Secondary),
                                q.secondary_sql.as_str(),
                            )
                        } else {
                            (tab, q.sql.as_str())
                        };
                        Some((
                            t.profile.clone()?,
                            q.schema.clone(),
                            editor::active_sql(ctx, ed_tab, src, false),
                        ))
                    }
                    _ => None,
                });
                let Some((pid, tab_schema, sql)) = target else {
                    return;
                };
                if sql.trim().is_empty() {
                    return;
                }
                match self.sessions.get(&pid).map(|s| s.info.is_some()) {
                    Some(true) => {
                        self.start_visual_explain(tab, pid, tab_schema, sql, analyze);
                    }
                    Some(false) => {
                        let conn_name = self
                            .get_profile(&pid)
                            .map_or_else(|| pid.clone(), |p| p.name.clone());
                        self.pending_after_connect.insert(
                            pid,
                            PendingExecution::VisualExplain {
                                tab_id: tab,
                                sql,
                                tab_schema,
                                analyze,
                            },
                        );
                        self.notice(
                            msg!(
                                "Connecting to {conn_name}… EXPLAIN will run once connected.",
                                "正在连接 {conn_name}，连接成功后将自动执行 EXPLAIN…"
                            ),
                            false,
                        );
                    }
                    None => {
                        if let Some(profile) = self.get_profile(&pid).cloned() {
                            let conn_name = profile.name.clone();
                            self.pending_after_connect.insert(
                                pid,
                                PendingExecution::VisualExplain {
                                    tab_id: tab,
                                    sql,
                                    tab_schema,
                                    analyze,
                                },
                            );
                            if self.initiate_connect(ctx, profile) {
                                self.notice(
                                    msg!(
                                        "Connecting to {conn_name}… EXPLAIN will run once connected.",
                                        "正在连接 {conn_name}，连接成功后将自动执行 EXPLAIN…"
                                    ),
                                    false,
                                );
                            } else {
                                self.notice(
                                    msg!(
                                        "Enter password to connect {conn_name} and run EXPLAIN.",
                                        "请输入 {conn_name} 的密码，连接成功后将自动执行 EXPLAIN。"
                                    ),
                                    false,
                                );
                            }
                        } else {
                            self.notice(tr("Connect to MySQL before running EXPLAIN."), true);
                        }
                    }
                }
            }
            Action::AiOptimizeExplain { tab, prompt } => {
                if !self.settings.ai_panel {
                    self.change_view(ctx, menu::View::AiPanel);
                }
                self.start_ai_request(ctx, Some(tab), prompt, false);
            }
            Action::ToggleDedicatedSession(tab_id) => {
                let currently_dedicated = self.tabs.iter().any(|t| {
                    t.id == tab_id
                        && matches!(&t.content, Content::Query(q) if q.dedicated.is_some())
                });
                if currently_dedicated {
                    if let Some(Tab {
                        content: Content::Query(q),
                        ..
                    }) = self.tabs.iter_mut().find(|t| t.id == tab_id)
                    {
                        if q.dedicated.as_ref().is_some_and(|d| d.in_transaction) {
                            self.notice(
                                tr("Commit or roll back the open transaction on this dedicated session before closing it."),
                                true,
                            );
                            return;
                        }
                        q.dedicated = None;
                    }
                    self.notice(tr("Switched tab back to shared connection session."), false);
                } else {
                    let pid = self
                        .tabs
                        .iter()
                        .find(|t| t.id == tab_id)
                        .and_then(|t| t.profile.clone());
                    let Some(pid) = pid else {
                        return;
                    };
                    let Some(session) = self.sessions.get(&pid).filter(|s| s.info.is_some()) else {
                        self.notice(
                            tr("Connect to MySQL before opening a dedicated session."),
                            true,
                        );
                        return;
                    };
                    match session.workers.spawn_dedicated_session() {
                        Ok(ded) => {
                            if let Some(Tab {
                                content: Content::Query(q),
                                ..
                            }) = self.tabs.iter_mut().find(|t| t.id == tab_id)
                            {
                                q.dedicated = Some(Box::new(ded));
                            }
                            self.notice(tr("Opening dedicated MySQL session for this tab…"), false);
                        }
                        Err(e) => self.notice(e, true),
                    }
                }
            }
            Action::OpenProfileTransfer => {
                self.dialog = Some(Dialog::ProfileTransfer { feedback: None });
            }
            Action::PinDiffBaseline(label, grid) => {
                self.diff_baseline = Some((label.clone(), grid));
                self.notice(
                    msg!("Pinned diff baseline · {label}", "已固定对比基准 · {label}"),
                    false,
                );
            }
            Action::CompareWithBaseline(right_label, right_grid) => {
                if let Some((left_label, left_grid)) = self.diff_baseline.clone() {
                    self.dialog = Some(Dialog::ResultDiff(Box::new(
                        result_diff::ResultDiffState::Grids {
                            left_label,
                            right_label,
                            left: left_grid,
                            right: right_grid,
                            changed_only: false,
                        },
                    )));
                } else {
                    self.notice(
                        tr("Pin a result set as baseline first, then compare with another result."),
                        true,
                    );
                }
            }
            Action::CompareRows {
                columns,
                left_label,
                right_label,
                left,
                right,
            } => {
                self.dialog = Some(Dialog::ResultDiff(Box::new(
                    result_diff::ResultDiffState::Rows {
                        left_label,
                        right_label,
                        columns,
                        left,
                        right,
                        changed_only: false,
                    },
                )));
            }
            Action::JumpForeignKey {
                profile,
                schema,
                table,
                column,
                value,
            } => {
                let no_bs = self
                    .sessions
                    .get(&profile)
                    .is_some_and(|s| s.no_backslash_escapes);
                let val_sql = if db::is_sql_decimal_literal(&value) {
                    value
                } else {
                    db::format_sql_string(&value, no_bs)
                };
                let filter_expr = format!("{} = {val_sql}", db::identifier(&column));
                let obj = db::SchemaObject {
                    schema,
                    name: table,
                    kind: db::ObjectKind::Table,
                };
                self.open_object(profile, obj, Some(db::Inspection::Data));
                if let Some(Tab {
                    content: Content::Object(insp),
                    ..
                }) = self.tabs.iter_mut().find(|t| t.id == self.active)
                {
                    insp.data_filter = filter_expr;
                    insp.data_page = 0;
                }
                self.inspect(db::Inspection::Data, true);
            }
            Action::ToggleMaskReveal(tab_id) => {
                if !self.masking_revealed.remove(&tab_id) {
                    self.masking_revealed.insert(tab_id);
                }
            }
            Action::AiApproveProbe { sql } => self.approve_ai_probe(sql),
            Action::NlFilterSubmit { tab, prompt } => {
                self.start_nl_where_filter(ctx, tab, prompt);
            }
            Action::PinResultTab(tab_id) => {
                if let Some(Tab {
                    content: Content::Query(q),
                    ..
                }) = self.tabs.iter_mut().find(|t| t.id == tab_id)
                    && let Some(report) = &q.report
                    && let Some(db::Output::Grid(grid)) = report.outputs.get(q.selected_output)
                {
                    let pin_id = q.next_pin_id;
                    q.next_pin_id += 1;
                    let sql_src = q
                        .last_executed_sql
                        .as_deref()
                        .unwrap_or(&q.sql)
                        .lines()
                        .find(|l| !l.trim().is_empty())
                        .unwrap_or("")
                        .trim()
                        .to_owned();
                    let short_sql: String = sql_src.chars().take(24).collect();
                    let title = if short_sql.is_empty() {
                        msg!("Pinned #{pin_id}", "固定 #{pin_id}")
                    } else {
                        msg!("#{pin_id} · {short_sql}", "#{pin_id} · {short_sql}")
                    };
                    let sel = q
                        .selections
                        .get(&q.selected_output)
                        .cloned()
                        .unwrap_or_default();
                    let view_mode = match q.result_view_mode {
                        ResultViewMode::Form => ResultViewMode::Form,
                        ResultViewMode::Chart => ResultViewMode::Chart,
                        _ => ResultViewMode::Grid,
                    };
                    q.pinned_results.push(PinnedResult {
                        id: pin_id,
                        title,
                        sql_preview: sql_src,
                        elapsed: report.elapsed,
                        grid: grid.clone(),
                        selection: sel,
                        view_mode,
                        chart: q.chart.clone(),
                        form_filter: String::new(),
                    });
                    q.active_pinned = Some(pin_id);
                    q.history = false;
                    self.notice(
                        tr("Pinned result tab — subsequent queries will not overwrite it."),
                        false,
                    );
                }
            }
            Action::ClosePinnedResult(tab_id, pin_id) => {
                if let Some(Tab {
                    content: Content::Query(q),
                    ..
                }) = self.tabs.iter_mut().find(|t| t.id == tab_id)
                {
                    q.pinned_results.retain(|p| p.id != pin_id);
                    if q.active_pinned == Some(pin_id) {
                        q.active_pinned = None;
                    }
                }
            }
            Action::SetEditorSplit(tab_id, mode) => {
                if let Some(Tab {
                    content: Content::Query(q),
                    ..
                }) = self.tabs.iter_mut().find(|t| t.id == tab_id)
                {
                    q.split_mode = mode;
                    if mode == EditorSplit::None {
                        q.active_pane = EditorPane::Primary;
                    } else if q.secondary_assist.is_none() {
                        q.secondary_assist = Some(Box::default());
                    }
                    self.workspace_dirty = true;
                }
            }
            Action::SetTabTimeout(tab_id, secs) => {
                if let Some(Tab {
                    content: Content::Query(q),
                    ..
                }) = self.tabs.iter_mut().find(|t| t.id == tab_id)
                {
                    q.timeout_override_secs = secs;
                    self.workspace_dirty = true;
                }
            }
            Action::RunTableMaintenance {
                profile,
                schema,
                table,
                op,
            } => {
                let is_prod = self
                    .get_profile(&profile)
                    .is_some_and(|p| p.environment == profiles::Environment::Production);
                if op.is_mutating() && self.get_profile(&profile).is_some_and(|p| p.read_only) {
                    self.notice(tr("Read-only connection: write statement blocked."), true);
                    return;
                }
                if op.is_mutating() && is_prod && self.settings.confirm_production_writes {
                    let connection_name = self
                        .get_profile(&profile)
                        .map_or_else(|| profile.clone(), |p| p.name.clone());
                    let sql = op.build_sql(&schema, &table);
                    self.dialog = Some(Dialog::ConfirmAdminWrite {
                        connection_name,
                        summary: format!("{} `{schema}`.`{table}`", op.keyword()),
                        sql,
                        pending: PendingAdminWrite::TableMaintenance {
                            profile_id: profile,
                            schema,
                            table,
                            op,
                        },
                    });
                } else {
                    self.execute_confirmed_admin_write(PendingAdminWrite::TableMaintenance {
                        profile_id: profile,
                        schema,
                        table,
                        op,
                    });
                }
            }
            Action::ExplainQueryInNewTab {
                profile,
                schema,
                sql,
            } => {
                let title = tr("EXPLAIN query").to_owned();
                self.new_query_titled(Some(title), sql, Some(profile), schema, None);
                let new_tab = self.active;
                self.action(
                    ctx,
                    Action::VisualExplain {
                        tab: new_tab,
                        analyze: false,
                    },
                );
            }
            Action::AskAiPrompt { prompt } => {
                if !self.settings.ai_panel {
                    self.change_view(ctx, menu::View::AiPanel);
                }
                let cur = self.active;
                let active_tab = self.active_query().map(|_| cur);
                self.start_ai_request(ctx, active_tab, prompt, false);
            }
            Action::OpenGlobalSearch(target) => {
                if let Some(existing) = self
                    .tabs
                    .iter()
                    .find(|t| matches!(t.content, Content::GlobalSearch(_)))
                    .map(|t| t.id)
                {
                    if let Some((pid, sc)) = target
                        && let Some(Tab {
                            content: Content::GlobalSearch(v),
                            ..
                        }) = self.tabs.iter_mut().find(|t| t.id == existing)
                    {
                        v.profile_id = pid;
                        v.schema_filter = sc;
                    }
                    self.active = existing;
                    return;
                }
                let (pid, sc) = target.unwrap_or_else(|| {
                    let p = self
                        .active_tab()
                        .and_then(|t| t.profile.clone())
                        .or_else(|| self.sessions.keys().next().cloned())
                        .unwrap_or_default();
                    let s = self
                        .sessions
                        .get(&p)
                        .and_then(|sess| sess.default_schema.clone())
                        .unwrap_or_default();
                    (p, s)
                });
                let id = self.next;
                self.next += 1;
                self.tabs.push(Tab {
                    id,
                    name: tr("Global search").into(),
                    profile: (!pid.is_empty()).then_some(pid.clone()),
                    content: Content::GlobalSearch(Box::new(data_tools_ui::GlobalSearchView::new(
                        pid, sc,
                    ))),
                });
                self.active = id;
            }
            Action::OpenDataTransfer(target) => {
                let (pid, sc) = target.unwrap_or_else(|| {
                    let p = self
                        .active_tab()
                        .and_then(|t| t.profile.clone())
                        .or_else(|| self.sessions.keys().next().cloned())
                        .unwrap_or_default();
                    let s = self
                        .sessions
                        .get(&p)
                        .and_then(|sess| sess.default_schema.clone())
                        .unwrap_or_default();
                    (p, s)
                });
                let id = self.next;
                self.next += 1;
                self.tabs.push(Tab {
                    id,
                    name: tr("Data transfer").into(),
                    profile: (!pid.is_empty()).then_some(pid.clone()),
                    content: Content::DataTransfer(Box::new(data_tools_ui::DataTransferView::new(
                        pid, sc,
                    ))),
                });
                self.active = id;
            }
            Action::OpenDataCompare(target) => {
                let (pid, sc, tb) = target.unwrap_or_else(|| {
                    let p = self
                        .active_tab()
                        .and_then(|t| t.profile.clone())
                        .or_else(|| self.sessions.keys().next().cloned())
                        .unwrap_or_default();
                    let s = self
                        .sessions
                        .get(&p)
                        .and_then(|sess| sess.default_schema.clone())
                        .unwrap_or_default();
                    (p, s, String::new())
                });
                let id = self.next;
                self.next += 1;
                self.tabs.push(Tab {
                    id,
                    name: tr("Data compare").into(),
                    profile: (!pid.is_empty()).then_some(pid.clone()),
                    content: Content::DataCompare(Box::new(data_tools_ui::DataCompareView::new(
                        pid, sc, tb,
                    ))),
                });
                self.active = id;
            }
            Action::OpenTableWithFilter {
                profile,
                schema,
                table,
                where_clause,
            } => {
                let obj = db::SchemaObject {
                    schema,
                    name: table,
                    kind: db::ObjectKind::Table,
                };
                self.open_object(profile, obj, Some(db::Inspection::Data));
                if let Some(Tab {
                    content: Content::Object(insp),
                    ..
                }) = self.tabs.iter_mut().find(|t| t.id == self.active)
                {
                    insp.data_filter = where_clause;
                    insp.data_page = 0;
                }
                self.inspect(db::Inspection::Data, true);
            }
            Action::OpenDataDictionary(target) => {
                let (pid, sc) = target.unwrap_or_else(|| {
                    let p = self
                        .active_tab()
                        .and_then(|t| t.profile.clone())
                        .or_else(|| self.sessions.keys().next().cloned())
                        .unwrap_or_default();
                    let s = self
                        .sessions
                        .get(&p)
                        .and_then(|sess| sess.default_schema.clone())
                        .unwrap_or_default();
                    (p, s)
                });
                let mut view = dev_tools_ui::DataDictionaryView::new(pid.clone(), sc.clone());
                if !sc.is_empty()
                    && let Some(sess) = self.sessions.get(&pid).filter(|s| s.info.is_some())
                    && let Ok(rx) = sess.workers.load_schema_snapshot_async(sc.clone())
                {
                    view.loading = true;
                    view.rx = Some(rx);
                }
                let id = self.next;
                self.next += 1;
                let title = if sc.is_empty() {
                    tr("Data dictionary").into()
                } else {
                    msg!("Dictionary · {sc}", "数据字典 · {sc}")
                };
                self.tabs.push(Tab {
                    id,
                    name: title,
                    profile: (!pid.is_empty()).then_some(pid),
                    content: Content::DataDictionary(Box::new(view)),
                });
                self.active = id;
            }
            Action::OpenCodegen(target) => {
                let (pid, sc, tb) = target.unwrap_or_else(|| {
                    let p = self
                        .active_tab()
                        .and_then(|t| t.profile.clone())
                        .or_else(|| self.sessions.keys().next().cloned())
                        .unwrap_or_default();
                    let s = self
                        .sessions
                        .get(&p)
                        .and_then(|sess| sess.default_schema.clone())
                        .unwrap_or_default();
                    (p, s, String::new())
                });
                let mut view = dev_tools_ui::CodegenView::new(pid.clone(), sc.clone(), tb.clone());
                if !sc.is_empty()
                    && !tb.is_empty()
                    && let Some(sess) = self.sessions.get(&pid).filter(|s| s.info.is_some())
                    && let Ok(rx) = sess
                        .workers
                        .load_table_structure_with_fk_samples_async(sc.clone(), tb.clone())
                {
                    view.loading = true;
                    view.rx = Some(rx);
                }
                let id = self.next;
                self.next += 1;
                let title = if tb.is_empty() {
                    tr("Code generator").into()
                } else {
                    msg!("Codegen · {tb}", "代码生成 · {tb}")
                };
                self.tabs.push(Tab {
                    id,
                    name: title,
                    profile: (!pid.is_empty()).then_some(pid),
                    content: Content::Codegen(Box::new(view)),
                });
                self.active = id;
            }
            Action::OpenMockData(target) => {
                let (pid, sc, tb) = target.unwrap_or_else(|| {
                    let p = self
                        .active_tab()
                        .and_then(|t| t.profile.clone())
                        .or_else(|| self.sessions.keys().next().cloned())
                        .unwrap_or_default();
                    let s = self
                        .sessions
                        .get(&p)
                        .and_then(|sess| sess.default_schema.clone())
                        .unwrap_or_default();
                    (p, s, String::new())
                });
                let mut view = dev_tools_ui::MockDataView::new(pid.clone(), sc.clone(), tb.clone());
                if !sc.is_empty()
                    && !tb.is_empty()
                    && let Some(sess) = self.sessions.get(&pid).filter(|s| s.info.is_some())
                    && let Ok(rx) = sess
                        .workers
                        .load_table_structure_with_fk_samples_async(sc.clone(), tb.clone())
                {
                    view.loading = true;
                    view.load_rx = Some(rx);
                }
                let id = self.next;
                self.next += 1;
                let title = if tb.is_empty() {
                    tr("Mock data").into()
                } else {
                    msg!("Mock · {tb}", "测试数据 · {tb}")
                };
                self.tabs.push(Tab {
                    id,
                    name: title,
                    profile: (!pid.is_empty()).then_some(pid),
                    content: Content::MockData(Box::new(view)),
                });
                self.active = id;
            }
            Action::OpenQueryBuilder(profile, schema) => {
                let Some(session) = self.sessions.get(&profile).filter(|s| s.info.is_some()) else {
                    self.notice(tr("Connect to MySQL first."), true);
                    return;
                };
                match session.workers.load_er_diagram_async(schema.clone()) {
                    Ok(rx) => {
                        let id = self.next;
                        self.next += 1;
                        self.tabs.push(Tab {
                            id,
                            name: msg!("Query Builder · {schema}", "查询构建器 · {schema}"),
                            profile: Some(profile.clone()),
                            content: Content::QueryBuilder(Box::new(
                                query_builder::QueryBuilderView::new(profile, schema, rx),
                            )),
                        });
                        self.active = id;
                    }
                    Err(e) => self.notice(e, true),
                }
            }
            Action::OpenScheduler => {
                if let Some(existing) = self
                    .tabs
                    .iter()
                    .find(|t| matches!(t.content, Content::Scheduler(_)))
                    .map(|t| t.id)
                {
                    self.active = existing;
                    return;
                }
                let id = self.next;
                self.next += 1;
                let view = scheduler_ui::SchedulerView::new(&self.scheduled_tasks);
                self.tabs.push(Tab {
                    id,
                    name: tr("Scheduled tasks").into(),
                    profile: None,
                    content: Content::Scheduler(Box::new(view)),
                });
                self.active = id;
            }
            Action::RunScheduledTaskNow(task_id) => {
                self.trigger_scheduled_task(&task_id);
            }
        }
    }

    fn trigger_scheduled_task(&mut self, task_id: &str) {
        if self.running_scheduled_tasks.contains_key(task_id) {
            return;
        }
        let Some(task) = self
            .scheduled_tasks
            .iter()
            .find(|t| t.id == task_id)
            .cloned()
        else {
            return;
        };
        let Some(session) = self
            .sessions
            .get(&task.profile_id)
            .filter(|s| s.info.is_some())
        else {
            self.notice(
                msg!(
                    "Scheduled task '{}' skipped: target connection is offline.",
                    "定时任务「{}」跳过：目标连接未在线。",
                    task.name
                ),
                true,
            );
            return;
        };
        match session.workers.run_scheduled_task_async(
            task.clone(),
            self.settings.results.csv_bom,
            self.settings.results.csv_null_literal,
        ) {
            Ok(rx) => {
                self.running_scheduled_tasks.insert(task.id.clone(), rx);
                self.notice(
                    msg!(
                        "Running scheduled task '{}'…",
                        "正在执行定时任务「{}」…",
                        task.name
                    ),
                    false,
                );
            }
            Err(err) => self.notice(err, true),
        }
    }

    fn poll_scheduled_tasks(&mut self, ctx: &Context) {
        let mut finished: Vec<(String, crate::scheduler::TaskRunLog)> = Vec::new();
        let mut disconnected: Vec<String> = Vec::new();
        for (id, rx) in &self.running_scheduled_tasks {
            match rx.try_recv() {
                Ok(log) => finished.push((id.clone(), log)),
                Err(mpsc::TryRecvError::Disconnected) => disconnected.push(id.clone()),
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        for id in disconnected {
            self.running_scheduled_tasks.remove(&id);
        }
        let mut changed = false;
        for (id, log) in finished {
            self.running_scheduled_tasks.remove(&id);
            let ok = log.success;
            let summary = log.summary.clone();
            let err_text = log.error.clone();
            let mut task_name = id.clone();
            if let Some(task) = self.scheduled_tasks.iter_mut().find(|t| t.id == id) {
                task_name = task.name.clone();
                task.record_log(log);
                changed = true;
            }
            if ok {
                self.notice(
                    msg!(
                        "Scheduled task '{task_name}' finished · {summary}",
                        "定时任务「{task_name}」完成 · {summary}"
                    ),
                    false,
                );
            } else {
                let detail = err_text.unwrap_or(summary);
                self.notice(
                    msg!(
                        "Scheduled task '{task_name}' failed: {detail}",
                        "定时任务「{task_name}」失败：{detail}"
                    ),
                    true,
                );
            }
        }
        if changed {
            let _ = crate::scheduler::save(&self.scheduled_tasks);
        }

        let has_enabled = self.scheduled_tasks.iter().any(|t| t.enabled);
        if has_enabled && self.last_schedule_tick.elapsed() >= Duration::from_secs(1) {
            self.last_schedule_tick = Instant::now();
            let now = crate::scheduler::now_unix_secs();
            let due_ids: Vec<String> = self
                .scheduled_tasks
                .iter()
                .filter(|t| {
                    t.is_due(now)
                        && !self.running_scheduled_tasks.contains_key(&t.id)
                        && self
                            .sessions
                            .get(&t.profile_id)
                            .is_some_and(|s| s.info.is_some())
                })
                .map(|t| t.id.clone())
                .collect();
            for id in due_ids {
                self.trigger_scheduled_task(&id);
            }
        }
        if has_enabled || !self.running_scheduled_tasks.is_empty() {
            ctx.request_repaint_after(Duration::from_secs(1));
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
        self.save_workspace_sync();
        ai::cleanup_draft_files();
    }

    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        let size = ctx.content_rect().size();
        if size.x >= 400.0 && size.y >= 300.0 {
            self.last_window_size = Some((size.x, size.y));
        }
        if let Some(outer) = ctx.input(|i| i.viewport().outer_rect)
            && outer.min.x.is_finite()
            && outer.min.y.is_finite()
            && outer.min.x > -30_000.0
            && outer.min.y > -30_000.0
        {
            self.last_window_pos = Some((outer.min.x, outer.min.y));
        }
        locale::set(self.settings.language);
        style::sync(ctx, self.settings.accent);
        self.process_events();
        self.poll_sidebar_search(ctx);
        self.poll_scheduled_tasks(ctx);
        self.poll_ai(ctx);
        self.handle_dropped_files(ctx);
        self.sync_active_tab_context(ctx);
        if self.last_autosave.elapsed() >= Duration::from_secs(10) {
            let sig = self.workspace_sig();
            if self.workspace_dirty || sig != self.last_saved_workspace_sig {
                self.save_workspace_async();
            } else {
                self.last_autosave = Instant::now();
            }
        }
        if ctx.input(|input| input.viewport().close_requested())
            && !self.allow_exit
            && ((self.settings.confirm_close_dirty && self.tabs.iter().any(Self::tab_has_unsaved))
                || self.has_open_transactions()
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
                    Key::P,
                    Action::OpenPalette(palette::PaletteMode::Commands),
                ),
                (
                    Modifiers::CTRL,
                    Key::P,
                    Action::OpenPalette(palette::PaletteMode::QuickOpen),
                ),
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
                (
                    Modifiers::CTRL | Modifiers::SHIFT,
                    Key::F,
                    Action::EditSql(editor::Command::Format),
                ),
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
                let matched = ctx.input_mut(|input| {
                    let mods_ok = if key == Key::Plus {
                        input.modifiers.ctrl == mods.ctrl && input.modifiers.alt == mods.alt
                    } else {
                        input.modifiers.ctrl == mods.ctrl
                            && input.modifiers.shift == mods.shift
                            && input.modifiers.alt == mods.alt
                    };
                    mods_ok && input.consume_key(mods, key)
                });
                if matched {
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
        self.paint_drop_overlay(ctx);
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

#[cfg(test)]
#[test]
fn run_on_disconnected_tab_auto_connects_and_executes_pending_sql() {
    let ctx = Context::default();
    let mut app = App::new(&ctx);
    app.profiles = vec![Profile {
        id: "srv-1".into(),
        name: "Unified Dev".into(),
        host: "127.0.0.1".into(),
        port: 3306,
        user: "root".into(),
        credential_id: None,
        ..Profile::default()
    }];
    app.tabs.clear();
    app.new_query_titled(
        None,
        "SELECT 42;".into(),
        Some("srv-1".into()),
        Some("erow_biz".into()),
        None,
    );
    let tab_id = app.active;

    // 1. Disconnected tab with unsaved password opens Connection dialog and queues pending SQL.
    app.action(&ctx, Action::Run);
    assert!(matches!(app.dialog, Some(Dialog::Connection(_))));
    assert!(app.pending_after_connect.contains_key("srv-1"));

    // 2. Simulate connecting session created after user submits credentials.
    app.dialog = None;
    let (workers, qrx, _brx, ev_tx) = db::Workers::dummy_with_channels(ctx.clone());
    app.sessions.insert(
        "srv-1".into(),
        Session {
            default_schema: Some("default_db".into()),
            columns: HashMap::new(),
            expanded_tables: HashSet::new(),
            workers,
            info: None,
            running: None,
            cancelling: false,
            in_transaction: false,
            no_backslash_escapes: false,
            schemas: Load::Loading,
            expanded: HashSet::new(),
            groups: HashMap::new(),
            search: SidebarSearch::default(),
        },
    );

    // 3. Once Connected(Ok(info)) arrives, the queued SQL runs automatically on the preserved schema.
    ev_tx
        .send(db::Event::Connected(Ok(db::SessionInfo {
            version: "8.0.35".into(),
            id: 7,
            cancel_token: None,
            tls_tunnel_downgraded: false,
        })))
        .unwrap();
    app.process_events();

    assert!(!app.pending_after_connect.contains_key("srv-1"));
    match qrx
        .try_recv()
        .expect("expected queued SQL to execute on connect")
    {
        db::QueryJob::Execute(run) => {
            assert_eq!(run.tab, tab_id);
            assert_eq!(run.sql, "SELECT 42");
            assert_eq!(run.schema.as_deref(), Some("erow_biz"));
        }
        _ => panic!("expected QueryJob::Execute"),
    }
}
