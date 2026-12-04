use super::locale::{msg, tr};
use super::{Action, App, Content, Load, menu, style::*};
use crate::{
    db,
    snippets::{self, ParamValue, SavedSnippet},
};
use eframe::egui::*;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PaletteMode {
    QuickOpen,
    Commands,
}

#[derive(Clone, Debug)]
pub(super) struct PaletteState {
    pub mode: PaletteMode,
    pub query: String,
    pub selected: usize,
    pub focus_input: bool,
}

impl PaletteState {
    pub fn new(mode: PaletteMode) -> Self {
        Self {
            mode,
            query: String::new(),
            selected: 0,
            focus_input: true,
        }
    }
}

struct PaletteEntry {
    category: &'static str,
    title: String,
    subtitle: String,
    score: i32,
    action: Action,
}

fn fuzzy_score(haystack: &str, needle: &str) -> Option<i32> {
    if needle.is_empty() {
        return Some(1);
    }
    let h = haystack.to_ascii_lowercase();
    let n = needle.to_ascii_lowercase();
    if h == n {
        return Some(200);
    }
    if h.starts_with(&n) {
        return Some(140);
    }
    if let Some(pos) = h.find(&n) {
        return Some(100 - (pos as i32).min(40));
    }
    // Subsequence match
    let mut hi = h.chars();
    let mut matched = 0i32;
    for nc in n.chars() {
        if hi.any(|hc| hc == nc) {
            matched += 1;
        } else {
            return None;
        }
    }
    Some(30 + matched)
}

fn collect_entries(app: &App, mode: PaletteMode, query: &str) -> Vec<PaletteEntry> {
    let q = query.trim();
    let mut out: Vec<PaletteEntry> = Vec::new();
    let mut push =
        |cat: &'static str, title: String, subtitle: String, bonus: i32, action: Action| {
            let combined = format!("{title} {subtitle}");
            if let Some(base) =
                fuzzy_score(&title, q).or_else(|| fuzzy_score(&combined, q).map(|s| s - 15))
            {
                out.push(PaletteEntry {
                    category: cat,
                    title,
                    subtitle,
                    score: base + bonus,
                    action,
                });
            }
        };

    // Built-in commands
    let active_profile = app
        .active_tab()
        .and_then(|t| t.profile.clone())
        .or_else(|| app.preferred.clone());
    let active_schema = app
        .active_tab()
        .and_then(|t| match &t.content {
            Content::Query(q) => q.schema.clone(),
            Content::Object(i) => Some(i.object.schema.clone()),
            _ => None,
        })
        .or_else(|| {
            active_profile
                .as_deref()
                .and_then(|id| app.sessions.get(id))
                .and_then(|s| s.default_schema.clone())
        });

    let cmd_bonus = if mode == PaletteMode::Commands { 40 } else { 0 };
    push(
        "Command",
        tr("New query").into(),
        "Ctrl+T".into(),
        cmd_bonus,
        Action::NewQuery,
    );
    push(
        "Command",
        tr("Open SQL file…").into(),
        "Ctrl+O".into(),
        cmd_bonus,
        Action::OpenFile,
    );
    push(
        "Command",
        tr("Saved queries & snippets…").into(),
        tr("Templates & parameterized SQL").into(),
        cmd_bonus + 2,
        Action::OpenSnippets,
    );
    push(
        "Command",
        tr("Schema diff & migration…").into(),
        tr("Compare two schemas and generate ALTER SQL").into(),
        cmd_bonus + 2,
        Action::OpenSchemaDiff,
    );
    push(
        "Command",
        tr("Global object & data search…").into(),
        tr("Search schemas, definitions, and table text values").into(),
        cmd_bonus + 2,
        Action::OpenGlobalSearch(None),
    );
    push(
        "Command",
        tr("Cross-connection data transfer…").into(),
        tr("Copy table structure and rows between connections").into(),
        cmd_bonus + 2,
        Action::OpenDataTransfer(None),
    );
    push(
        "Command",
        tr("Table data compare…").into(),
        tr("Row-by-row diff and sync SQL generation").into(),
        cmd_bonus + 2,
        Action::OpenDataCompare(None),
    );
    push(
        "Command",
        tr("Export data dictionary…").into(),
        "Markdown / HTML / Word (.docx)".into(),
        cmd_bonus + 2,
        Action::OpenDataDictionary(None),
    );
    push(
        "Command",
        tr("Code generator…").into(),
        "Java / MyBatis / Rust / TypeScript / Go / SQL".into(),
        cmd_bonus + 2,
        Action::OpenCodegen(None),
    );
    push(
        "Command",
        tr("Mock data generator…").into(),
        tr("Generate realistic test rows respecting foreign keys").into(),
        cmd_bonus + 2,
        Action::OpenMockData(None),
    );
    push(
        "Command",
        tr("Scheduled tasks…").into(),
        tr("Automate recurring SQL, exports, and backups").into(),
        cmd_bonus + 2,
        Action::OpenScheduler,
    );
    if let (Some(pid), Some(schema)) = (active_profile.clone(), active_schema.clone()) {
        push(
            "Command",
            msg!(
                "Open Visual Query Builder · {schema}",
                "打开可视化查询构建器 · {schema}"
            ),
            tr("Drag tables, link JOINs, and build SQL visually").into(),
            cmd_bonus + 2,
            Action::OpenQueryBuilder(pid, schema),
        );
    }
    push(
        "Command",
        tr("SQL backup & large script restore…").into(),
        tr("Dump schema/tables or stream big .sql files").into(),
        cmd_bonus + 2,
        Action::OpenBackupRestore,
    );
    if let Some(pid) = active_profile.clone() {
        for kind in [
            db::MonitorKind::Locks,
            db::MonitorKind::SlowSql,
            db::MonitorKind::TableHealth,
            db::MonitorKind::Replication,
        ] {
            push(
                "Command",
                tr(kind.label()).into(),
                tr("Server monitor diagnostics").into(),
                cmd_bonus + 1,
                Action::OpenMonitor(pid.clone(), kind),
            );
        }
    }
    if let (Some(pid), Some(schema)) = (active_profile.clone(), active_schema.clone()) {
        push(
            "Command",
            msg!("Open ER Diagram · {schema}", "打开 ER 关系图 · {schema}"),
            tr("Interactive table relationship canvas").into(),
            cmd_bonus + 2,
            Action::OpenErDiagram(pid.clone(), schema.clone()),
        );
        push(
            "Command",
            tr("Import Excel / CSV…").into(),
            schema,
            cmd_bonus,
            Action::OpenImport {
                profile: pid,
                schema: active_schema.clone().unwrap_or_default(),
                table: None,
            },
        );
    }
    push(
        "Command",
        tr("Export results…").into(),
        "CSV / Excel / JSON / SQL".into(),
        cmd_bonus,
        Action::Export,
    );
    push(
        "Command",
        tr("Import / export saved connections…").into(),
        "Workbench / DBeaver / Navicat / JSON".into(),
        cmd_bonus,
        Action::OpenProfileTransfer,
    );
    push(
        "Command",
        tr("Toggle AI assistant").into(),
        "Ctrl+Shift+A".into(),
        cmd_bonus,
        Action::View(menu::View::AiPanel),
    );
    push(
        "Command",
        tr("Toggle connections sidebar").into(),
        "Ctrl+B".into(),
        cmd_bonus,
        Action::View(menu::View::Sidebar),
    );
    push(
        "Command",
        tr("Preferences…").into(),
        "Ctrl+,".into(),
        cmd_bonus,
        Action::Settings,
    );
    push(
        "Command",
        tr("New connection…").into(),
        tr("Add MySQL server").into(),
        cmd_bonus,
        Action::ConnectionForm,
    );

    if mode == PaletteMode::Commands {
        out.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.title.cmp(&b.title)));
        out.truncate(40);
        return out;
    }

    // Open tabs
    for tab in &app.tabs {
        push(
            "Tab",
            tab.name.clone(),
            tr("Switch to open tab").into(),
            12,
            Action::Activate(tab.id),
        );
    }

    // Saved snippets
    for snip in &app.snippets {
        let sub = if snip.folder.is_empty() {
            snip.description.clone()
        } else {
            format!("{} · {}", snip.folder, snip.description)
        };
        push(
            "Snippet",
            snip.title.clone(),
            sub,
            15,
            Action::InsertOrRunSnippet(snip.id.clone()),
        );
    }

    // Connections
    for p in &app.profiles {
        let connected = app.sessions.get(&p.id).is_some_and(|s| s.info.is_some());
        let sub = format!(
            "{}@{}:{} · {}",
            p.user,
            p.host,
            p.port,
            if connected {
                tr("Online")
            } else {
                tr("Connect")
            }
        );
        push(
            "Connection",
            p.name.clone(),
            sub,
            8,
            if connected {
                Action::OpenMonitor(p.id.clone(), db::MonitorKind::Processes)
            } else {
                Action::Connect(p.id.clone())
            },
        );
    }

    // Loaded database schemas & objects across all connected sessions
    for (pid, session) in &app.sessions {
        let conn_name = app
            .get_profile(pid)
            .map_or(pid.as_str(), |p| p.name.as_str());
        if let Load::Ready(schemas) = &session.schemas {
            for schema in schemas {
                push(
                    "Schema",
                    schema.clone(),
                    format!("{conn_name} · USE / ER"),
                    5,
                    Action::UseSchema(pid.clone(), schema.clone()),
                );
            }
        }
        for (schema, groups) in &session.groups {
            for (kind, group) in groups {
                if let Some(Load::Ready(objs)) = &group.objects {
                    for obj in objs {
                        let cat = match kind {
                            db::ObjectKind::Table => "Table",
                            db::ObjectKind::View => "View",
                            db::ObjectKind::Procedure => "Procedure",
                            db::ObjectKind::Function => "Function",
                            db::ObjectKind::Trigger => "Trigger",
                            db::ObjectKind::Event => "Event",
                        };
                        push(
                            cat,
                            obj.name.clone(),
                            format!("{conn_name} · {schema}"),
                            10,
                            if kind.has_rows() {
                                Action::OpenDataPreview(pid.clone(), obj.clone())
                            } else {
                                Action::OpenDefinition(pid.clone(), obj.clone())
                            },
                        );
                    }
                }
            }
        }
    }

    // Recent SQL history
    for item in app.history.iter().take(25) {
        let preview: String = item
            .sql
            .lines()
            .next()
            .unwrap_or("")
            .trim()
            .chars()
            .take(64)
            .collect();
        if !preview.is_empty() && item.reopen {
            push(
                "History",
                preview,
                item.connection.clone(),
                0,
                Action::InsertSql(item.sql.clone()),
            );
        }
    }

    out.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.title.cmp(&b.title)));
    out.truncate(50);
    out
}

pub(super) fn show_palette(
    ctx: &Context,
    app: &App,
    state: &mut PaletteState,
) -> (bool, Option<Action>) {
    let entries = collect_entries(app, state.mode, &state.query);
    if !entries.is_empty() {
        state.selected = state.selected.min(entries.len() - 1);
    } else {
        state.selected = 0;
    }

    let mut chosen: Option<Action> = None;
    let mut close = false;

    if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
        return (false, None);
    }
    if !entries.is_empty() {
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowDown)) {
            state.selected = (state.selected + 1) % entries.len();
        } else if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowUp)) {
            state.selected = (state.selected + entries.len() - 1) % entries.len();
        } else if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)) {
            chosen = entries.get(state.selected).map(|e| e.action.clone());
            close = true;
        }
    }

    let modal_w = (ctx.content_rect().width() - 80.0).clamp(440.0, 660.0);
    let resp = modal("command palette").show(ctx, |ui| {
        ui.set_width(modal_w);
        ui.horizontal(|ui| {
            let hint = match state.mode {
                PaletteMode::QuickOpen => {
                    tr("Search tables, views, routines, snippets, tabs, or commands…")
                }
                PaletteMode::Commands => tr("Type a command to execute…"),
            };
            let edit = ui.add(
                TextEdit::singleline(&mut state.query)
                    .hint_text(hint)
                    .desired_width(modal_w - 130.0),
            );
            if state.focus_input {
                edit.request_focus();
                state.focus_input = false;
            }
            if edit.changed() {
                state.selected = 0;
            }
            ui.selectable_value(&mut state.mode, PaletteMode::QuickOpen, tr("All"));
            ui.selectable_value(&mut state.mode, PaletteMode::Commands, tr("Commands"));
        });
        ui.add_space(6.0);
        ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
            if entries.is_empty() {
                ui.label(text(tr("No matching items"), 12.5, palette().muted));
                return;
            }
            for (idx, entry) in entries.iter().enumerate() {
                let selected = idx == state.selected;
                let (row_rect, row_resp) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
                if ui.is_rect_visible(row_rect) {
                    let p = ui.painter();
                    if selected {
                        p.rect_filled(row_rect, 5, palette().selection);
                    } else if row_resp.hovered() {
                        p.rect_filled(row_rect, 5, palette().soft);
                    }
                    let tag_rect = Rect::from_min_size(
                        pos2(row_rect.left() + 8.0, row_rect.center().y - 9.0),
                        vec2(66.0, 18.0),
                    );
                    p.rect_filled(tag_rect, 4, palette().canvas);
                    p.text(
                        tag_rect.center(),
                        Align2::CENTER_CENTER,
                        tr(entry.category),
                        FontId::proportional(10.5),
                        palette().accent,
                    );
                    p.text(
                        pos2(tag_rect.right() + 10.0, row_rect.center().y - 6.0),
                        Align2::LEFT_CENTER,
                        &entry.title,
                        FontId::proportional(12.5),
                        palette().ink,
                    );
                    if !entry.subtitle.is_empty() {
                        p.text(
                            pos2(tag_rect.right() + 10.0, row_rect.center().y + 8.0),
                            Align2::LEFT_CENTER,
                            &entry.subtitle,
                            FontId::proportional(10.5),
                            palette().muted,
                        );
                    }
                }
                if row_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    chosen = Some(entry.action.clone());
                    close = true;
                }
            }
        });
    });
    if resp.should_close() {
        close = true;
    }
    (!close, chosen)
}

#[derive(Clone, Debug)]
pub(super) struct SnippetsDialogState {
    pub filter: String,
    pub editing: Option<SavedSnippet>,
    pub error: Option<String>,
}

impl SnippetsDialogState {
    pub fn new(initial_sql: Option<String>) -> Self {
        let editing = initial_sql.map(|sql| SavedSnippet {
            id: crate::profiles::new_id(),
            title: String::new(),
            folder: "Saved".into(),
            tags: Vec::new(),
            sql,
            is_snippet: false,
            description: String::new(),
        });
        Self {
            filter: String::new(),
            editing,
            error: None,
        }
    }
}

pub(super) fn show_snippets_dialog(
    ctx: &Context,
    app: &mut App,
    state: &mut SnippetsDialogState,
) -> bool {
    let modal_w = (ctx.content_rect().width() - 80.0).clamp(560.0, 820.0);
    let mut close = false;
    let mut action_to_run: Option<Action> = None;

    let resp = modal("saved snippets manager").show(ctx, |ui| {
        ui.set_width(modal_w);
        ui.horizontal(|ui| {
            ui.label(text(tr("Saved queries & snippets"), 18.0, palette().ink).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, Some(Icon::Plus), tr("New"), ButtonKind::Primary).clicked() {
                    state.editing = Some(SavedSnippet {
                        id: crate::profiles::new_id(),
                        title: String::new(),
                        folder: "Saved".into(),
                        tags: Vec::new(),
                        sql: String::new(),
                        is_snippet: false,
                        description: String::new(),
                    });
                }
                if app.snippets.is_empty()
                    && button(ui, None, tr("Load starter templates"), ButtonKind::Outline).clicked()
                {
                    app.snippets = snippets::starter_templates();
                    let _ = snippets::save(&app.snippets);
                }
            });
        });
        ui.add_space(6.0);

        if let Some(draft) = &mut state.editing {
            let mut tags_csv = draft.tags.join(", ");
            Grid::new("snippet_edit_grid")
                .num_columns(2)
                .spacing(vec2(10.0, 6.0))
                .show(ui, |ui| {
                    ui.label(text(tr("Title"), 12.0, palette().muted));
                    ui.add(TextEdit::singleline(&mut draft.title).desired_width(modal_w - 130.0));
                    ui.end_row();
                    ui.label(text(tr("Folder"), 12.0, palette().muted));
                    ui.add(TextEdit::singleline(&mut draft.folder).desired_width(220.0));
                    ui.end_row();
                    ui.label(text(tr("Tags"), 12.0, palette().muted));
                    if ui
                        .add(
                            TextEdit::singleline(&mut tags_csv)
                                .hint_text("tag1, tag2")
                                .desired_width(modal_w - 130.0),
                        )
                        .changed()
                    {
                        draft.tags = tags_csv
                            .split(',')
                            .map(|s| s.trim().to_owned())
                            .filter(|s| !s.is_empty())
                            .collect();
                    }
                    ui.end_row();
                    ui.label(text(tr("Description"), 12.0, palette().muted));
                    ui.add(
                        TextEdit::singleline(&mut draft.description).desired_width(modal_w - 130.0),
                    );
                    ui.end_row();
                });
            ui.checkbox(
                &mut draft.is_snippet,
                tr("Also expose as SQL editor autocomplete snippet"),
            );
            ui.label(text(
                tr("Tip: use :param_name or ${table_name} placeholders for runtime parameter prompts."),
                11.5,
                palette().muted,
            ));
            ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                ui.add(
                    TextEdit::multiline(&mut draft.sql)
                        .font(TextStyle::Monospace)
                        .desired_width(modal_w - 14.0)
                        .desired_rows(8),
                );
            });
            if let Some(err) = &state.error {
                ui.label(text(err, 12.0, palette().error));
            }
            ui.add_space(6.0);
            let mut cancel_edit = false;
            let mut save_edit = false;
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, None, tr("Save"), ButtonKind::Primary).clicked() {
                    save_edit = true;
                }
                if button(ui, None, tr("Cancel"), ButtonKind::Outline).clicked() {
                    cancel_edit = true;
                }
            });
            if save_edit {
                if draft.title.trim().is_empty() || draft.sql.trim().is_empty() {
                    state.error = Some(tr("Title and SQL are required.").into());
                } else {
                    let saved = draft.clone();
                    if let Some(slot) = app.snippets.iter_mut().find(|s| s.id == saved.id) {
                        *slot = saved;
                    } else {
                        app.snippets.push(saved);
                    }
                    match snippets::save(&app.snippets) {
                        Ok(()) => {
                            state.editing = None;
                            state.error = None;
                        }
                        Err(e) => state.error = Some(e),
                    }
                }
            } else if cancel_edit {
                state.editing = None;
                state.error = None;
            }
        } else {
            ui.add(
                TextEdit::singleline(&mut state.filter)
                    .hint_text(tr("Filter by title, folder, tag, or SQL…"))
                    .desired_width(modal_w - 16.0),
            );
            ui.add_space(6.0);
            let q = state.filter.trim().to_ascii_lowercase();
            let mut delete_id: Option<String> = None;
            ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                if app.snippets.is_empty() {
                    ui.label(text(
                        tr("No saved queries yet. Click 'New' or right-click selected SQL in the editor to save."),
                        12.5,
                        palette().muted,
                    ));
                    return;
                }
                for snip in &app.snippets {
                    if !q.is_empty()
                        && !snip.title.to_ascii_lowercase().contains(&q)
                        && !snip.folder.to_ascii_lowercase().contains(&q)
                        && !snip.sql.to_ascii_lowercase().contains(&q)
                        && !snip.tags.iter().any(|t| t.to_ascii_lowercase().contains(&q))
                    {
                        continue;
                    }
                    let params = snippets::extract_sql_params(&snip.sql);
                    Frame::new()
                        .fill(palette().canvas)
                        .stroke(Stroke::new(1.0_f32, palette().border))
                        .corner_radius(6)
                        .inner_margin(Margin::symmetric(10, 7))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(text(&snip.title, 13.0, palette().ink).strong());
                                if !snip.folder.is_empty() {
                                    pill(ui, &snip.folder, palette().surface, palette().muted);
                                }
                                if !params.is_empty() {
                                    pill(
                                        ui,
                                        &msg!("{} params", "{} 个参数", params.len()),
                                        palette().soft,
                                        palette().accent,
                                    );
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if button(ui, Some(Icon::Trash), "", ButtonKind::Ghost).clicked()
                                    {
                                        delete_id = Some(snip.id.clone());
                                    }
                                    if button(ui, None, tr("Edit"), ButtonKind::Ghost).clicked() {
                                        state.editing = Some(snip.clone());
                                    }
                                    if button(ui, None, tr("Open"), ButtonKind::Outline).clicked() {
                                        action_to_run =
                                            Some(Action::InsertOrRunSnippet(snip.id.clone()));
                                        close = true;
                                    }
                                });
                            });
                            let preview: String = snip
                                .sql
                                .lines()
                                .take(2)
                                .collect::<Vec<_>>()
                                .join(" ")
                                .chars()
                                .take(120)
                                .collect();
                            ui.label(text(preview, 11.5, palette().muted).monospace());
                        });
                    ui.add_space(4.0);
                }
            });
            if let Some(id) = delete_id {
                app.snippets.retain(|s| s.id != id);
                let _ = snippets::save(&app.snippets);
            }
            ui.add_space(6.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, None, tr("Close"), ButtonKind::Outline).clicked() {
                    close = true;
                }
            });
        }
    });

    if let Some(act) = action_to_run {
        app.action(ctx, act);
    }
    !(close || resp.should_close())
}

#[derive(Clone, Debug)]
pub(super) struct SqlParamsDialogState {
    pub title: String,
    pub template_sql: String,
    pub tab: u64,
    pub profile_id: String,
    pub params: Vec<(String, ParamValue)>,
    pub run_immediately: bool,
}

impl SqlParamsDialogState {
    pub fn new(
        title: String,
        template_sql: String,
        tab: u64,
        profile_id: String,
        names: Vec<String>,
        run_immediately: bool,
    ) -> Self {
        let params = names
            .into_iter()
            .map(|n| {
                let raw_ident = template_sql.contains(&format!("${{{n}}}"));
                (
                    n,
                    ParamValue {
                        text: String::new(),
                        quote_as_string: !raw_ident,
                    },
                )
            })
            .collect();
        Self {
            title,
            template_sql,
            tab,
            profile_id,
            params,
            run_immediately,
        }
    }
}

pub(super) fn show_sql_params_dialog(
    ctx: &Context,
    app: &mut App,
    state: &mut SqlParamsDialogState,
) -> bool {
    let mut submit = false;
    let mut close = false;
    let no_bs = app
        .sessions
        .get(&state.profile_id)
        .is_some_and(|s| s.no_backslash_escapes);
    let resp = modal("sql params dialog").show(ctx, |ui| {
        ui.set_width(500.0);
        ui.label(text(&state.title, 17.0, palette().ink).strong());
        ui.label(text(
            tr("Enter values for the named SQL parameters."),
            12.0,
            palette().muted,
        ));
        ui.add_space(6.0);
        Grid::new("sql_params_grid")
            .num_columns(3)
            .spacing(vec2(10.0, 6.0))
            .show(ui, |ui| {
                for (name, val) in &mut state.params {
                    ui.label(text(format!(":{name}"), 12.5, palette().accent).monospace());
                    ui.add(TextEdit::singleline(&mut val.text).desired_width(240.0));
                    ui.checkbox(&mut val.quote_as_string, tr("Auto quote"));
                    ui.end_row();
                }
            });
        ui.add_space(6.0);
        let map: HashMap<String, ParamValue> = state.params.iter().cloned().collect();
        let preview = snippets::substitute_sql_params(&state.template_sql, &map, no_bs);
        let mut ro = preview.as_str();
        ScrollArea::vertical().max_height(140.0).show(ui, |ui| {
            ui.add(
                TextEdit::multiline(&mut ro)
                    .font(TextStyle::Monospace)
                    .desired_width(480.0),
            );
        });
        ui.add_space(8.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let label = if state.run_immediately {
                tr("Run query")
            } else {
                tr("Insert into editor")
            };
            if button(ui, None, label, ButtonKind::Primary).clicked() {
                submit = true;
            }
            if button(ui, None, tr("Cancel"), ButtonKind::Outline).clicked() {
                close = true;
            }
        });
    });
    if submit {
        let map: HashMap<String, ParamValue> = state.params.iter().cloned().collect();
        let rendered = snippets::substitute_sql_params(&state.template_sql, &map, no_bs);
        if state.run_immediately {
            app.run_sql_with_ctx(ctx, rendered, state.profile_id.clone(), state.tab);
        } else {
            app.action(ctx, Action::InsertSql(rendered));
        }
        return false;
    }
    !(close || resp.should_close())
}
