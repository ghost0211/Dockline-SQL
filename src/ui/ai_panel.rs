use super::locale::{msg, tr};
use super::{Action, App, Content, Load, editor, menu, style::*};
use crate::{
    ai::{self, ChatMessage, ChatRole},
    db,
    preferences::{AiEngine, AiSettings, LocalAgentKind, ThinkingEffort},
};
use eframe::egui::*;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{Arc, atomic::AtomicBool, mpsc},
    time::{Duration, Instant},
};

pub(super) struct ActiveAiJob {
    pub tab_id: u64,
    pub backing_file: PathBuf,
    pub before_sql: String,
    pub inline_mode: bool,
    pub started_at: Instant,
    pub status: String,
    pub trace: Vec<ai::TraceItem>,
    pub streaming_text: String,
    pub rx: mpsc::Receiver<ai::AiEvent>,
    pub cancel: Arc<AtomicBool>,
}

#[derive(Default)]
pub(super) struct AiPanelState {
    pub messages: Vec<ChatMessage>,
    pub input: String,
    pub focus_input: bool,
    pub lock_tab: Option<u64>,
    pub pinned_tables: Vec<String>,
    pub active_job: Option<ActiveAiJob>,
    pub probe_rx: Option<mpsc::Receiver<Result<String, db::Failure>>>,
    pub probe_sql: Option<String>,
    pub probe_tab: Option<u64>,
    pub error: Option<String>,
    pub last_sync_sig: u64,
    pub pending_sync_sig: Option<(u64, Instant)>,
    pub model_catalogs: HashMap<String, ai::ModelCatalog>,
    pub model_fetch_attempted: HashSet<String>,
    pub model_fetch_key: Option<String>,
    pub model_fetch_rx: Option<mpsc::Receiver<Result<ai::ModelCatalog, String>>>,
    pub model_fetch_error: Option<String>,
    pub model_search: String,
}

impl AiPanelState {
    pub(super) fn current_catalog(&self, settings: &AiSettings) -> Option<&ai::ModelCatalog> {
        let key = ai::backend_cache_key(settings);
        self.model_catalogs.get(&key)
    }

    pub(super) fn is_fetching_models(&self, settings: &AiSettings) -> bool {
        let key = ai::backend_cache_key(settings);
        self.model_fetch_rx.is_some() && self.model_fetch_key.as_deref() == Some(key.as_str())
    }

    pub(super) fn target_tab_id(&self, app: &App) -> Option<u64> {
        if let Some(locked) = self.lock_tab
            && app
                .tabs
                .iter()
                .any(|t| t.id == locked && matches!(t.content, Content::Query(_)))
        {
            return Some(locked);
        }
        app.tabs
            .iter()
            .find(|t| t.id == app.active && matches!(t.content, Content::Query(_)))
            .map(|t| t.id)
    }
}

enum MdSegment {
    Prose(String),
    Sql(String),
    Probe(String),
    Code { lang: String, body: String },
}

fn split_markdown_blocks(input: &str) -> Vec<MdSegment> {
    let mut segments = Vec::new();
    let mut prose = String::new();
    let mut lines = input.lines();

    let flush_prose = |prose: &mut String, out: &mut Vec<MdSegment>| {
        let trimmed = prose.trim();
        if !trimmed.is_empty() {
            out.push(MdSegment::Prose(trimmed.to_owned()));
        }
        prose.clear();
    };

    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("```") {
            flush_prose(&mut prose, &mut segments);
            let lang = rest.trim().to_ascii_lowercase();
            let mut body = String::new();
            for inner in lines.by_ref() {
                if inner.trim().starts_with("```") {
                    break;
                }
                if !body.is_empty() {
                    body.push('\n');
                }
                body.push_str(inner);
            }
            let cleaned = body.trim();
            if !cleaned.is_empty() {
                if lang == "probe" || lang == "sql-probe" {
                    segments.push(MdSegment::Probe(cleaned.to_owned()));
                } else if lang.is_empty() || lang == "sql" || lang == "mysql" {
                    segments.push(MdSegment::Sql(cleaned.to_owned()));
                } else {
                    segments.push(MdSegment::Code {
                        lang,
                        body: cleaned.to_owned(),
                    });
                }
            }
        } else {
            if !prose.is_empty() {
                prose.push('\n');
            }
            prose.push_str(line);
        }
    }
    flush_prose(&mut prose, &mut segments);
    segments
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum BackendChoice {
    DirectApi,
    Agy,
    Codex,
    Pi,
}

impl BackendChoice {
    const ALL: [Self; 4] = [Self::DirectApi, Self::Agy, Self::Codex, Self::Pi];

    fn from_settings(engine: AiEngine, agent: LocalAgentKind) -> Self {
        match engine {
            AiEngine::DirectApi => Self::DirectApi,
            AiEngine::LocalAgent => match agent {
                LocalAgentKind::Agy => Self::Agy,
                LocalAgentKind::Codex => Self::Codex,
                LocalAgentKind::Pi => Self::Pi,
            },
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::DirectApi => tr("Direct API"),
            Self::Agy => "AGY CLI",
            Self::Codex => "Codex CLI",
            Self::Pi => "Pi CLI",
        }
    }

    fn into_action(self) -> Action {
        match self {
            Self::DirectApi => Action::AiSelectBackend {
                engine: AiEngine::DirectApi,
                agent: None,
            },
            Self::Agy => Action::AiSelectBackend {
                engine: AiEngine::LocalAgent,
                agent: Some(LocalAgentKind::Agy),
            },
            Self::Codex => Action::AiSelectBackend {
                engine: AiEngine::LocalAgent,
                agent: Some(LocalAgentKind::Codex),
            },
            Self::Pi => Action::AiSelectBackend {
                engine: AiEngine::LocalAgent,
                agent: Some(LocalAgentKind::Pi),
            },
        }
    }
}

struct TargetSummary {
    tab_id: u64,
    tab_name: String,
    profile_id: Option<String>,
    connection_name: Option<String>,
    active_schema: Option<String>,
    backing_file: PathBuf,
    is_draft: bool,
    has_selection: bool,
    has_error: bool,
    available_tables: Vec<String>,
}

fn inspect_target(ctx: &Context, app: &App) -> Option<TargetSummary> {
    let tab_id = app.ai_panel.target_tab_id(app)?;
    let tab = app.tabs.iter().find(|t| t.id == tab_id)?;
    let Content::Query(query) = &tab.content else {
        return None;
    };
    let (backing_file, is_draft) = match &query.path {
        Some(p) => (p.clone(), false),
        None => (ai::draft_path(tab_id), true),
    };
    let connection_name = tab
        .profile
        .as_deref()
        .and_then(|id| app.get_profile(id))
        .map(|p| p.name.clone());
    let session = tab.profile.as_deref().and_then(|id| app.sessions.get(id));
    let active_schema = query
        .schema
        .clone()
        .or_else(|| session.and_then(|s| s.default_schema.clone()));
    let available_tables = session
        .and_then(|s| {
            let schema = active_schema.as_deref()?;
            let group = s.groups.get(schema)?.get(&db::ObjectKind::Table)?;
            match &group.objects {
                Some(Load::Ready(list)) => {
                    Some(list.iter().map(|o| o.name.clone()).collect::<Vec<_>>())
                }
                _ => None,
            }
        })
        .unwrap_or_default();
    let has_selection = !editor::selected_text(ctx, tab_id, &query.sql)
        .trim()
        .is_empty();
    let has_error = query
        .report
        .as_ref()
        .and_then(|r| r.failure.as_ref())
        .is_some();

    Some(TargetSummary {
        tab_id,
        tab_name: tab.name.clone(),
        profile_id: tab.profile.clone(),
        connection_name,
        active_schema,
        backing_file,
        is_draft,
        has_selection,
        has_error,
        available_tables,
    })
}

pub(super) fn show(ctx: &Context, app: &mut App, actions: &mut Vec<Action>) {
    let target = inspect_target(ctx, app);
    let current_backend =
        BackendChoice::from_settings(app.settings.ai.engine, app.settings.ai.agent_kind);
    let is_running = app.ai_panel.active_job.is_some();
    let is_chat_running = app
        .ai_panel
        .active_job
        .as_ref()
        .is_some_and(|job| !job.inline_mode);

    SidePanel::right("ai assistant")
        .resizable(true)
        .default_width(356.0)
        .width_range(290.0..=560.0)
        .frame(frame(palette().nav, 0, 0).stroke(Stroke::NONE))
        .show(ctx, |ui| {
            let panel_rect = ui.max_rect();
            ui.painter().vline(
                panel_rect.left() + 0.5,
                panel_rect.y_range(),
                Stroke::new(1.0_f32, palette().border),
            );

            // Top: Header + Context Anchor Strip
            TopBottomPanel::top("ai panel header")
                .frame(frame(palette().nav, 10, 8).stroke(Stroke::NONE))
                .show_inside(ui, |ui| {
                    ui.horizontal(|ui| {
                        icon(ui, Icon::Sparkles, 15.0, palette().accent);
                        ui.label(text(tr("AI assistant"), 13.5, palette().ink).strong());
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if button(ui, Some(Icon::Close), "", ButtonKind::Ghost)
                                .on_hover_text(tr("Hide AI assistant (Ctrl+Shift+A)"))
                                .clicked()
                            {
                                actions.push(Action::View(menu::View::AiPanel));
                            }
                            if button(ui, Some(Icon::Trash), "", ButtonKind::Ghost)
                                .on_hover_text(tr("Clear conversation"))
                                .clicked()
                                && !is_running
                            {
                                app.ai_panel.messages.clear();
                                app.ai_panel.error = None;
                            }
                            if button(ui, Some(Icon::Sliders), "", ButtonKind::Ghost)
                                .on_hover_text(tr("AI settings"))
                                .clicked()
                            {
                                actions.push(Action::OpenAiSettings);
                            }
                            let mut picked = current_backend;
                            ComboBox::from_id_salt("ai_backend_quick_switch")
                                .width(92.0)
                                .selected_text(text(picked.label(), 11.5, palette().ink))
                                .show_ui(ui, |ui| {
                                    for option in BackendChoice::ALL {
                                        if ui
                                            .selectable_value(&mut picked, option, option.label())
                                            .clicked()
                                            && option != current_backend
                                        {
                                            actions.push(option.into_action());
                                        }
                                    }
                                });
                        });
                    });

                    ui.add_space(6.0);
                    // Context Anchor Strip
                    frame(palette().nav_panel, 8, 6)
                        .corner_radius(6)
                        .stroke(Stroke::new(1.0_f32, palette().border))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            if let Some(t) = &target {
                                ui.horizontal(|ui| {
                                    icon(ui, Icon::Query, 12.5, palette().accent);
                                    ui.add(
                                        Label::new(
                                            text(t.tab_name.as_str(), 12.0, palette().ink).strong(),
                                        )
                                        .truncate(),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        let locked = app.ai_panel.lock_tab == Some(t.tab_id);
                                        let lock_label = if locked {
                                            tr("Locked")
                                        } else {
                                            tr("Auto-follow")
                                        };
                                        if pill(
                                            ui,
                                            lock_label,
                                            if locked {
                                                palette().selection
                                            } else {
                                                palette().surface
                                            },
                                            if locked {
                                                palette().accent
                                            } else {
                                                palette().muted
                                            },
                                        )
                                        .on_hover_text(tr(
                                            "Click to lock AI context to this tab or auto-follow the active tab",
                                        ))
                                        .clicked()
                                        {
                                            if locked {
                                                app.ai_panel.lock_tab = None;
                                            } else {
                                                app.ai_panel.lock_tab = Some(t.tab_id);
                                            }
                                        }
                                    });
                                });

                                ui.add_space(3.0);
                                ui.horizontal(|ui| {
                                    let badge = if t.is_draft {
                                        tr("Draft")
                                    } else {
                                        tr("File")
                                    };
                                    pill(
                                        ui,
                                        badge,
                                        if t.is_draft {
                                            palette().surface
                                        } else {
                                            palette().soft
                                        },
                                        if t.is_draft {
                                            palette().muted
                                        } else {
                                            palette().accent
                                        },
                                    );
                                    let file_name = t
                                        .backing_file
                                        .file_name()
                                        .map_or_else(
                                            || t.backing_file.to_string_lossy().into_owned(),
                                            |f| f.to_string_lossy().into_owned(),
                                        );
                                    let full_path = t.backing_file.display().to_string();
                                    let tip = if t.is_draft {
                                        msg!(
                                            "Draft backing file: {}\nManifest: {}\nSynced automatically so local CLI agents and LLMs know the active tab file.",
                                            "草稿镜像实体文件：{}\n活动上下文清单：{}\n系统会自动同步该文件，确保大模型和本地 Agent 明确当前活动标签对应哪份 SQL 文件。",
                                            full_path,
                                            ai::active_context_path().display()
                                        )
                                    } else {
                                        msg!(
                                            "Physical SQL file: {}\nManifest: {}",
                                            "绑定实体 SQL 文件：{}\n活动上下文清单：{}",
                                            full_path,
                                            ai::active_context_path().display()
                                        )
                                    };
                                    ui.add(
                                        Label::new(
                                            text(file_name, 11.5, palette().muted).monospace(),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(tip);
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if button(ui, Some(Icon::Copy), "", ButtonKind::Ghost)
                                            .on_hover_text(tr("Copy backing file path"))
                                            .clicked()
                                        {
                                            ctx.copy_text(full_path);
                                        }
                                    });
                                });

                                ui.add_space(3.0);
                                ui.horizontal(|ui| {
                                    let scope = match (&t.connection_name, &t.active_schema) {
                                        (Some(c), Some(s)) => format!("{c} / {s}"),
                                        (Some(c), None) => c.clone(),
                                        (None, _) => tr("No connection bound").to_owned(),
                                    };
                                    ui.add(
                                        Label::new(text(scope, 11.5, palette().muted)).truncate(),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        let count = app.ai_panel.pinned_tables.len();
                                        let label = if count > 0 {
                                            msg!("@ Tables ({count})", "@ 参考表 ({count})")
                                        } else {
                                            tr("@ Tables").to_owned()
                                        };
                                        ui.menu_button(text(label, 11.5, palette().accent), |ui| {
                                            ui.set_min_width(190.0);
                                            if t.available_tables.is_empty() {
                                                ui.label(text(
                                                    tr("Expand tables in the active schema first"),
                                                    11.5,
                                                    palette().muted,
                                                ));
                                            } else {
                                                if !app.ai_panel.pinned_tables.is_empty()
                                                    && ui
                                                        .button(tr("Clear pinned tables"))
                                                        .clicked()
                                                {
                                                    app.ai_panel.pinned_tables.clear();
                                                }
                                                ScrollArea::vertical()
                                                    .max_height(220.0)
                                                    .show(ui, |ui| {
                                                        for tbl in &t.available_tables {
                                                            let mut checked = app
                                                                .ai_panel
                                                                .pinned_tables
                                                                .iter()
                                                                .any(|p| p == tbl);
                                                            if ui
                                                                .checkbox(&mut checked, tbl)
                                                                .changed()
                                                            {
                                                                if checked {
                                                                    app.ai_panel
                                                                        .pinned_tables
                                                                        .push(tbl.clone());
                                                                } else {
                                                                    app.ai_panel
                                                                        .pinned_tables
                                                                        .retain(|p| p != tbl);
                                                                }
                                                            }
                                                        }
                                                    });
                                            }
                                        });
                                    });
                                });

                                if !app.ai_panel.pinned_tables.is_empty() {
                                    ui.add_space(3.0);
                                    let mut remove_table: Option<String> = None;
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                                        for tbl in &app.ai_panel.pinned_tables {
                                            if pill(
                                                ui,
                                                &format!("@{tbl} ×"),
                                                palette().soft,
                                                palette().accent,
                                            )
                                            .on_hover_text(tr("Click to unpin table"))
                                            .clicked()
                                            {
                                                remove_table = Some(tbl.clone());
                                            }
                                        }
                                    });
                                    if let Some(tbl) = remove_table {
                                        app.ai_panel.pinned_tables.retain(|p| p != &tbl);
                                    }
                                }
                            } else {
                                ui.horizontal(|ui| {
                                    icon(ui, Icon::Query, 12.5, palette().muted);
                                    ui.label(text(
                                        tr("Switch to a SQL query tab to bind file & schema context"),
                                        11.5,
                                        palette().muted,
                                    ));
                                });
                            }
                        });
                });

            // Bottom: Quick Intent Chips + Multiline Composer
            TopBottomPanel::bottom("ai panel composer")
                .frame(frame(palette().nav, 10, 8).stroke(Stroke::NONE))
                .show_inside(ui, |ui| {
                    let rect = ui.max_rect();
                    ui.painter().hline(
                        rect.x_range(),
                        rect.top() - 7.5,
                        Stroke::new(1.0_f32, palette().border),
                    );
                    if let Some(t) = &target {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(5.0, 4.0);
                            if pill(
                                ui,
                                if t.has_selection {
                                    tr("Explain selection")
                                } else {
                                    tr("Explain SQL")
                                },
                                palette().nav_panel,
                                palette().ink,
                            )
                            .clicked()
                                && !is_running
                            {
                                let prompt = if t.has_selection {
                                    tr("Explain the selected SQL query clearly and point out any potential issues.")
                                } else {
                                    tr("Explain the SQL query in the current tab clearly.")
                                };
                                actions.push(Action::AiSendChat {
                                    tab: Some(t.tab_id),
                                    prompt: prompt.to_owned(),
                                });
                            }
                            if pill(ui, tr("Optimize SQL"), palette().nav_panel, palette().ink)
                                .clicked()
                                && !is_running
                            {
                                actions.push(Action::AiSendChat {
                                    tab: Some(t.tab_id),
                                    prompt: tr(
                                        "Optimize the SQL in the current tab for MySQL performance and indexing, and provide the improved SQL.",
                                    )
                                    .to_owned(),
                                });
                            }
                            if t.has_error
                                && pill(
                                    ui,
                                    tr("Fix error"),
                                    palette().error_bg,
                                    palette().error,
                                )
                                .clicked()
                                && !is_running
                            {
                                actions.push(Action::AiSendChat {
                                    tab: Some(t.tab_id),
                                    prompt: tr(
                                        "Analyze the latest MySQL error in the current tab and provide the fixed SQL.",
                                    )
                                    .to_owned(),
                                });
                            }
                            if pill(
                                ui,
                                tr("Inline Ctrl+K"),
                                palette().soft,
                                palette().accent,
                            )
                            .on_hover_text(tr("Open inline SQL generator inside the editor"))
                            .clicked()
                            {
                                actions.push(Action::AiOpenInline);
                            }
                        });
                        ui.add_space(6.0);
                    }

                    let mut send_now = false;
                    let input_id = Id::new("ai_panel_composer_input");
                    let edit = ui.add_enabled(
                        !is_running,
                        TextEdit::multiline(&mut app.ai_panel.input)
                            .id(input_id)
                            .desired_rows(3)
                            .desired_width(ui.available_width())
                            .hint_text(tr(
                                "Ask AI to write, optimize, or explain SQL… (Enter to send, Shift+Enter for newline)",
                            )),
                    );
                    if std::mem::take(&mut app.ai_panel.focus_input) {
                        edit.request_focus();
                    }
                    if edit.has_focus()
                        && !is_running
                        && ui.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.shift)
                    {
                        // Trim trailing newline added by Enter press before sending
                        let trimmed = app.ai_panel.input.trim().to_owned();
                        if !trimmed.is_empty() {
                            app.ai_panel.input = trimmed;
                            send_now = true;
                        }
                    }

                    ui.add_space(6.0);
                    // Model & Thinking Effort selectors directly below the input box
                    let current_model_id = match app.settings.ai.engine {
                        AiEngine::DirectApi => app.settings.ai.model.clone(),
                        AiEngine::LocalAgent => app.settings.ai.agent_model.clone(),
                    };
                    let catalog_snapshot = app.ai_panel.current_catalog(&app.settings.ai).cloned();
                    let fetching_models = app.ai_panel.is_fetching_models(&app.settings.ai);
                    let active_model_info = catalog_snapshot
                        .as_ref()
                        .and_then(|c| c.find_model(&current_model_id))
                        .cloned();
                    let model_btn_label = if let Some(info) = &active_model_info {
                        if current_model_id.trim().is_empty() {
                            msg!("Default ({})", "默认 ({})", info.short_label())
                        } else {
                            info.short_label().to_owned()
                        }
                    } else if !current_model_id.trim().is_empty() {
                        current_model_id.clone()
                    } else if let Some(def) = catalog_snapshot
                        .as_ref()
                        .and_then(|c| c.default_model.as_deref())
                    {
                        msg!("Default ({def})", "默认 ({def})")
                    } else {
                        tr("Default model").to_owned()
                    };
                    let model_btn_short: String = if model_btn_label.chars().count() > 22 {
                        format!("{}…", model_btn_label.chars().take(21).collect::<String>())
                    } else {
                        model_btn_label.clone()
                    };
                    let model_hover = if let Some(info) = &active_model_info {
                        let mut lines = vec![format!("{} ({})", info.short_label(), info.id)];
                        let meta = info.metadata_line();
                        if !meta.is_empty() {
                            lines.push(meta);
                        }
                        if !info.description.is_empty() && info.description != info.display_name {
                            lines.push(info.description.clone());
                        }
                        if !info.supported_efforts.is_empty() {
                            let lv: Vec<&str> = info
                                .supported_efforts
                                .iter()
                                .map(|e| tr(e.short_label()))
                                .collect();
                            lines.push(msg!(
                                "Thinking tiers: {}",
                                "支持思考档位：{}",
                                lv.join(" / ")
                            ));
                        }
                        lines.join("\n")
                    } else {
                        msg!(
                            "Model: {}\nClick to choose from auto-fetched models",
                            "当前模型：{}\n点击从自动获取的模型列表中切换",
                            model_btn_label
                        )
                    };

                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                        let menu_resp = ui.menu_button(
                            text(
                                msg!("Model: {model_btn_short}", "模型: {model_btn_short}"),
                                11.5,
                                palette().ink,
                            ),
                            |ui| {
                                ui.set_min_width(276.0);
                                ui.horizontal(|ui| {
                                    ui.add(
                                        TextEdit::singleline(&mut app.ai_panel.model_search)
                                            .desired_width(208.0)
                                            .hint_text(tr("Filter models…")),
                                    );
                                    if button(ui, Some(Icon::Refresh), "", ButtonKind::Ghost)
                                        .on_hover_text(tr("Refresh model list"))
                                        .clicked()
                                    {
                                        actions.push(Action::AiRefreshModels);
                                    }
                                });
                                ui.separator();
                                if app.settings.ai.engine == AiEngine::LocalAgent {
                                    let def_label = catalog_snapshot
                                        .as_ref()
                                        .and_then(|c| c.default_model.as_deref())
                                        .map_or_else(
                                            || tr("Use agent default").to_owned(),
                                            |d| msg!("Use agent default ({d})", "使用 Agent 默认 ({d})"),
                                        );
                                    if ui
                                        .selectable_label(
                                            current_model_id.trim().is_empty(),
                                            def_label,
                                        )
                                        .clicked()
                                    {
                                        actions.push(Action::AiSelectModel(String::new()));
                                        ui.close();
                                    }
                                    ui.separator();
                                }
                                if fetching_models {
                                    ui.horizontal(|ui| {
                                        ui.spinner();
                                        ui.label(text(
                                            tr("Fetching models…"),
                                            11.5,
                                            palette().muted,
                                        ));
                                    });
                                } else if let Some(catalog) = &catalog_snapshot {
                                    let needle = app.ai_panel.model_search.trim().to_ascii_lowercase();
                                    let matched: Vec<&ai::ModelInfo> = catalog
                                        .models
                                        .iter()
                                        .filter(|m| {
                                            needle.is_empty()
                                                || m.id.to_ascii_lowercase().contains(&needle)
                                                || m.display_name
                                                    .to_ascii_lowercase()
                                                    .contains(&needle)
                                                || m.provider.to_ascii_lowercase().contains(&needle)
                                        })
                                        .collect();
                                    if matched.is_empty() {
                                        ui.label(text(
                                            tr("No matching models"),
                                            11.5,
                                            palette().muted,
                                        ));
                                    } else {
                                        ScrollArea::vertical()
                                            .id_salt("ai_panel_model_picker_scroll")
                                            .max_height(260.0)
                                            .show(ui, |ui| {
                                                for m in matched {
                                                    let selected =
                                                        current_model_id.eq_ignore_ascii_case(&m.id);
                                                    let meta = m.metadata_line();
                                                    let resp = frame(
                                                        if selected {
                                                            palette().selection
                                                        } else {
                                                            Color32::TRANSPARENT
                                                        },
                                                        6,
                                                        4,
                                                    )
                                                    .corner_radius(4)
                                                    .show(ui, |ui| {
                                                        ui.set_width(ui.available_width());
                                                        ui.vertical(|ui| {
                                                            ui.spacing_mut().item_spacing.y = 1.0;
                                                            ui.label(
                                                                text(
                                                                    m.short_label(),
                                                                    12.0,
                                                                    if selected {
                                                                        palette().accent
                                                                    } else {
                                                                        palette().ink
                                                                    },
                                                                )
                                                                .strong(),
                                                            );
                                                            let sub = if meta.is_empty() {
                                                                m.id.clone()
                                                            } else {
                                                                meta
                                                            };
                                                            ui.label(text(
                                                                sub,
                                                                10.5,
                                                                palette().muted,
                                                            ));
                                                        });
                                                    })
                                                    .response
                                                    .interact(Sense::click())
                                                    .on_hover_cursor(CursorIcon::PointingHand);
                                                    let resp = if m.description.is_empty() {
                                                        resp.on_hover_text(&m.id)
                                                    } else {
                                                        resp.on_hover_text(format!(
                                                            "{}\n{}",
                                                            m.id, m.description
                                                        ))
                                                    };
                                                    if resp.clicked() {
                                                        actions.push(Action::AiSelectModel(
                                                            m.id.clone(),
                                                        ));
                                                        ui.close();
                                                    }
                                                }
                                            });
                                    }
                                    if !catalog.source.is_empty() {
                                        ui.separator();
                                        ui.label(text(
                                            msg!(
                                                "{} models · {}",
                                                "共 {} 个模型 · {}",
                                                catalog.models.len(),
                                                catalog.source
                                            ),
                                            10.5,
                                            palette().muted,
                                        ));
                                    }
                                } else {
                                    if let Some(err) = &app.ai_panel.model_fetch_error {
                                        ui.add(
                                            Label::new(text(err, 11.0, palette().error)).wrap(),
                                        );
                                    } else {
                                        ui.label(text(
                                            tr("Model list not loaded yet"),
                                            11.5,
                                            palette().muted,
                                        ));
                                    }
                                    if button(
                                        ui,
                                        Some(Icon::Refresh),
                                        tr("Fetch models"),
                                        ButtonKind::Outline,
                                    )
                                    .clicked()
                                    {
                                        actions.push(Action::AiRefreshModels);
                                    }
                                }
                            },
                        );
                        menu_resp.response.on_hover_text(model_hover);

                        if fetching_models {
                            ui.spinner();
                        }

                        // Thinking Effort selector
                        let effort_choices = ai::effort_options_for(
                            &app.settings.ai,
                            active_model_info.as_ref(),
                        );
                        let current_effort = app.settings.ai.thinking_effort;
                        let effort_text = msg!(
                            "Think: {}",
                            "思考: {}",
                            tr(current_effort.short_label())
                        );
                        let effort_tip = if current_effort == ThinkingEffort::Auto {
                            let def = active_model_info
                                .as_ref()
                                .and_then(|m| m.default_effort)
                                .or_else(|| catalog_snapshot.as_ref().and_then(|c| c.default_effort));
                            if let Some(d) = def {
                                msg!(
                                    "Thinking effort: Auto (model default: {})",
                                    "思考档位：自动（模型默认：{}）",
                                    tr(d.short_label())
                                )
                            } else {
                                tr("Thinking effort: Auto (use model / agent default)").to_owned()
                            }
                        } else {
                            msg!(
                                "Thinking effort: {}",
                                "当前思考档位：{}",
                                tr(current_effort.label())
                            )
                        };
                        let mut picked_effort = current_effort;
                        ComboBox::from_id_salt("ai_panel_thinking_effort")
                            .width(96.0)
                            .selected_text(text(effort_text, 11.5, palette().ink))
                            .show_ui(ui, |ui| {
                                for option in effort_choices {
                                    if ui
                                        .selectable_value(
                                            &mut picked_effort,
                                            option,
                                            tr(option.label()),
                                        )
                                        .clicked()
                                        && option != current_effort
                                    {
                                        actions.push(Action::AiSelectThinking(option));
                                    }
                                }
                            })
                            .response
                            .on_hover_text(effort_tip);
                    });

                    ui.add_space(5.0);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if is_running {
                            if button(ui, Some(Icon::Stop), tr("Stop"), ButtonKind::Outline)
                                .clicked()
                            {
                                actions.push(Action::AiCancel);
                            }
                        } else {
                            let can_send = !app.ai_panel.input.trim().is_empty();
                            if ui
                                .add_enabled_ui(can_send, |ui| {
                                    button(
                                        ui,
                                        Some(Icon::Sparkles),
                                        tr("Send"),
                                        ButtonKind::Primary,
                                    )
                                })
                                .inner
                                .clicked()
                            {
                                send_now = true;
                            }
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            let meta_hint = if let Some(info) = &active_model_info {
                                let line = info.metadata_line();
                                if app.settings.ai.engine == AiEngine::LocalAgent
                                    && app.settings.ai.agent_allow_file_edit
                                {
                                    if line.is_empty() {
                                        tr("File edit on").to_owned()
                                    } else {
                                        msg!("{line} · File edit on", "{line} · 允许改文件")
                                    }
                                } else {
                                    line
                                }
                            } else if let Some(err) = &app.ai_panel.model_fetch_error {
                                msg!("Model list: {err}", "模型列表：{err}")
                            } else if app.settings.ai.engine == AiEngine::LocalAgent
                                && app.settings.ai.agent_allow_file_edit
                            {
                                tr("File edit on").to_owned()
                            } else {
                                String::new()
                            };
                            if !meta_hint.is_empty() {
                                let color = if active_model_info.is_none()
                                    && app.ai_panel.model_fetch_error.is_some()
                                {
                                    palette().warn
                                } else {
                                    palette().muted
                                };
                                ui.add(Label::new(text(&meta_hint, 10.5, color)).truncate())
                                    .on_hover_text(&meta_hint);
                            }
                        });
                    });

                    if send_now {
                        let prompt = app.ai_panel.input.trim().to_owned();
                        if !prompt.is_empty() {
                            app.ai_panel.input.clear();
                            actions.push(Action::AiSendChat {
                                tab: target.as_ref().map(|t| t.tab_id),
                                prompt,
                            });
                        }
                    }
                });

            // Center: Scrollable Conversation Feed
            CentralPanel::default()
                .frame(frame(palette().nav, 10, 4).stroke(Stroke::NONE))
                .show_inside(ui, |ui| {
                    ScrollArea::vertical()
                        .id_salt("ai panel messages")
                        .stick_to_bottom(true)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            if app.ai_panel.messages.is_empty() && !is_chat_running {
                                render_empty_state(ui, app, actions);
                            } else {
                                let target_tab = target.as_ref().map(|t| t.tab_id);
                                let target_profile =
                                    target.as_ref().and_then(|t| t.profile_id.clone());
                                let target_has_sel =
                                    target.as_ref().is_some_and(|t| t.has_selection);
                                for (idx, message) in app.ai_panel.messages.iter().enumerate() {
                                    ui.push_id(idx, |ui| {
                                        render_message(
                                            ui,
                                            message,
                                            target_tab,
                                            target_profile.as_deref(),
                                            target_has_sel,
                                            actions,
                                        );
                                    });
                                    ui.add_space(8.0);
                                }
                                if let Some(job) = &app.ai_panel.active_job
                                    && !job.inline_mode
                                {
                                    ctx.request_repaint_after(Duration::from_millis(200));
                                    render_streaming_message(ui, job);
                                }
                                if let Some(probe_sql) = &app.ai_panel.probe_sql {
                                    ctx.request_repaint_after(Duration::from_millis(120));
                                    ui.add_space(6.0);
                                    frame(palette().surface, 10, 8)
                                        .corner_radius(8)
                                        .stroke(Stroke::new(1.0_f32, palette().accent))
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                ui.spinner();
                                                ui.label(
                                                    text(
                                                        tr("Running read-only database probe…"),
                                                        12.0,
                                                        palette().accent,
                                                    )
                                                    .strong(),
                                                );
                                            });
                                            ui.label(
                                                text(probe_sql, 11.0, palette().muted).monospace(),
                                            );
                                        });
                                }
                            }

                            if let Some(err) = &app.ai_panel.error {
                                ui.add_space(6.0);
                                frame(palette().error_bg, 8, 8)
                                    .corner_radius(6)
                                    .stroke(Stroke::new(1.0_f32, palette().error))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.add(
                                            Label::new(text(err, 12.0, palette().error)).wrap(),
                                        );
                                        ui.add_space(4.0);
                                        if button(
                                            ui,
                                            Some(Icon::Sliders),
                                            tr("Open AI settings"),
                                            ButtonKind::Outline,
                                        )
                                        .clicked()
                                        {
                                            actions.push(Action::OpenAiSettings);
                                        }
                                    });
                            }
                        });
                });
        });
}

fn render_empty_state(ui: &mut Ui, app: &App, actions: &mut Vec<Action>) {
    ui.add_space(12.0);
    frame(palette().surface, 12, 12)
        .corner_radius(8)
        .stroke(Stroke::new(1.0_f32, palette().border))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                icon(ui, Icon::Sparkles, 18.0, palette().accent);
                ui.label(text(tr("SQL AI Assistant"), 14.0, palette().ink).strong());
            });
            ui.add_space(6.0);
            ui.add(
                Label::new(text(
                    tr("Generate, optimize, and debug MySQL queries using your active tab, backing .sql file, and loaded table schema."),
                    12.0,
                    palette().muted,
                ))
                .wrap(),
            );
            ui.add_space(8.0);

            match app.settings.ai.engine {
                AiEngine::DirectApi => {
                    let is_local = app.settings.ai.base_url.contains("127.0.0.1")
                        || app.settings.ai.base_url.contains("localhost");
                    let has_key = app.settings.ai.api_key_credential_id.is_some();
                    if !has_key && !is_local {
                        frame(palette().warn_bg, 8, 6)
                            .corner_radius(6)
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.add(
                                    Label::new(text(
                                        tr("No API key configured yet. Add an API key or switch to a local CLI agent (AGY / Codex / Pi)."),
                                        11.5,
                                        palette().warn,
                                    ))
                                    .wrap(),
                                );
                            });
                        ui.add_space(6.0);
                    } else {
                        ui.label(text(
                            msg!(
                                "Ready · Direct API ({})",
                                "已就绪 · 直连 API ({})",
                                app.settings.ai.model
                            ),
                            11.5,
                            palette().accent,
                        ));
                        ui.add_space(6.0);
                    }
                }
                AiEngine::LocalAgent => {
                    let found = ai::resolve_agent_binary_cached(
                        app.settings.ai.agent_kind,
                        &app.settings.ai.agent_custom_path,
                        ui.ctx(),
                    );
                    if let Some(path) = found {
                        ui.label(text(
                            msg!(
                                "Ready · {} detected",
                                "已就绪 · 已检测到 {}",
                                app.settings.ai.agent_kind.label()
                            ),
                            11.5,
                            palette().accent,
                        ))
                        .on_hover_text(path.display().to_string());
                    } else {
                        frame(palette().warn_bg, 8, 6)
                            .corner_radius(6)
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.add(
                                    Label::new(text(
                                        msg!(
                                            "{} was not found automatically. Set its executable path in AI settings.",
                                            "未自动检测到 {}，请在 AI 设置中指定可执行文件路径。",
                                            app.settings.ai.agent_kind.label()
                                        ),
                                        11.5,
                                        palette().warn,
                                    ))
                                    .wrap(),
                                );
                            });
                    }
                    ui.add_space(6.0);
                }
            }

            ui.horizontal_wrapped(|ui| {
                if button(
                    ui,
                    Some(Icon::Sliders),
                    tr("AI settings"),
                    ButtonKind::Outline,
                )
                .clicked()
                {
                    actions.push(Action::OpenAiSettings);
                }
                if button(
                    ui,
                    Some(Icon::Sparkles),
                    tr("Inline Ctrl+K"),
                    ButtonKind::Ghost,
                )
                .clicked()
                {
                    actions.push(Action::AiOpenInline);
                }
            });
        });
}

fn format_duration_short(ms: u64) -> String {
    if ms < 1_000 {
        format!("{ms}ms")
    } else if ms < 60_000 {
        format!("{:.1}s", ms as f64 / 1000.0)
    } else {
        let secs = ms / 1000;
        format!("{}m{}s", secs / 60, secs % 60)
    }
}

fn render_trace_items(ui: &mut Ui, trace: &[ai::TraceItem], id_prefix: &str, live: bool) {
    let last_idx = trace.len().saturating_sub(1);
    for (idx, item) in trace.iter().enumerate() {
        if idx > 0 {
            ui.add_space(4.0);
        }
        ui.push_id((id_prefix, idx), |ui| match item {
            ai::TraceItem::Thinking {
                text: body,
                summary,
            } => {
                frame(palette().canvas, 8, 5)
                    .corner_radius(6)
                    .stroke(Stroke::new(1.0_f32, palette().border))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let header = if let Some(sum) = summary {
                            sum.clone()
                        } else if live && idx == last_idx {
                            tr("Thinking…").to_owned()
                        } else {
                            tr("Thinking").to_owned()
                        };
                        if body.trim().is_empty() {
                            ui.label(text(header, 11.0, palette().muted));
                        } else {
                            CollapsingHeader::new(text(header, 11.0, palette().muted))
                                .id_salt((id_prefix, "think", idx))
                                .default_open(live && idx == last_idx)
                                .show(ui, |ui| {
                                    ui.add(
                                        Label::new(
                                            RichText::new(body.trim())
                                                .font(FontId::proportional(11.5))
                                                .color(palette().muted),
                                        )
                                        .selectable(true)
                                        .wrap(),
                                    );
                                });
                        }
                    });
            }
            ai::TraceItem::ToolCall {
                name,
                input,
                output,
                status,
                duration_ms,
                ..
            } => {
                let border_col = match status {
                    ai::ToolStatus::Running => palette().accent,
                    ai::ToolStatus::Done => palette().border,
                    ai::ToolStatus::Failed => palette().error,
                };
                frame(palette().canvas, 8, 5)
                    .corner_radius(6)
                    .stroke(Stroke::new(1.0_f32, border_col))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            match status {
                                ai::ToolStatus::Running => {
                                    ui.add(Spinner::new().size(12.0));
                                }
                                ai::ToolStatus::Done => {
                                    pill(ui, tr("Done"), palette().soft, palette().accent);
                                }
                                ai::ToolStatus::Failed => {
                                    pill(ui, tr("Failed"), palette().error_bg, palette().error);
                                }
                            }
                            ui.label(
                                RichText::new(name)
                                    .font(results_font_id(ui.ctx(), 11.0))
                                    .color(palette().ink)
                                    .strong(),
                            );
                            if let Some(ms) = duration_ms {
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(text(
                                        format_duration_short(*ms),
                                        10.5,
                                        palette().muted,
                                    ));
                                });
                            }
                        });
                        if !input.trim().is_empty() {
                            ui.add_space(2.0);
                            ui.add(
                                Label::new(
                                    RichText::new(input.trim())
                                        .font(results_font_id(ui.ctx(), 10.5))
                                        .color(palette().muted),
                                )
                                .selectable(true)
                                .wrap(),
                            );
                        }
                        if !output.trim().is_empty() {
                            ui.add_space(2.0);
                            CollapsingHeader::new(text(tr("Tool output"), 10.5, palette().muted))
                                .id_salt((id_prefix, "tool_out", idx))
                                .default_open(*status == ai::ToolStatus::Failed)
                                .show(ui, |ui| {
                                    ui.add(
                                        Label::new(
                                            RichText::new(output.trim())
                                                .font(results_font_id(ui.ctx(), 10.5))
                                                .color(if *status == ai::ToolStatus::Failed {
                                                    palette().error
                                                } else {
                                                    palette().muted
                                                }),
                                        )
                                        .selectable(true)
                                        .wrap(),
                                    );
                                });
                        }
                    });
            }
            ai::TraceItem::Note(note) => {
                ui.add(
                    Label::new(text(note.trim(), 11.5, palette().muted))
                        .selectable(true)
                        .wrap(),
                );
            }
        });
    }
}

fn render_streaming_message(ui: &mut Ui, job: &ActiveAiJob) {
    let elapsed_secs = job.started_at.elapsed().as_secs_f32();
    let elapsed_text = if elapsed_secs < 60.0 {
        format!("{elapsed_secs:.1}s")
    } else {
        let secs = elapsed_secs as u64;
        format!("{}m{}s", secs / 60, secs % 60)
    };
    let status_label = if job.status.trim().is_empty() {
        tr("Generating…")
    } else {
        tr(&job.status)
    };
    frame(palette().surface, 10, 8)
        .corner_radius(8)
        .stroke(Stroke::new(1.0_f32, palette().accent))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(text(elapsed_text, 10.5, palette().muted));
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(Spinner::new().size(13.0));
                    ui.add(
                        Label::new(text(status_label, 12.0, palette().accent).strong()).truncate(),
                    );
                });
            });
            if !job.trace.is_empty() {
                ui.add_space(6.0);
                render_trace_items(ui, &job.trace, "live_ai_trace", true);
            }
            if !job.streaming_text.trim().is_empty() {
                ui.add_space(6.0);
                ui.add(
                    Label::new(
                        RichText::new(&job.streaming_text)
                            .font(results_font_id(ui.ctx(), 12.0))
                            .color(palette().ink),
                    )
                    .selectable(true)
                    .wrap(),
                );
            }
        });
}

fn render_message(
    ui: &mut Ui,
    msg: &ChatMessage,
    target_tab: Option<u64>,
    target_profile: Option<&str>,
    target_has_sel: bool,
    actions: &mut Vec<Action>,
) {
    match msg.role {
        ChatRole::User => {
            frame(palette().soft, 10, 8)
                .corner_radius(8)
                .stroke(Stroke::new(1.0_f32, palette().border))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(text(tr("You"), 11.0, palette().accent).strong());
                    ui.add_space(2.0);
                    ui.add(
                        Label::new(text(&msg.text, 12.5, palette().ink))
                            .selectable(true)
                            .wrap(),
                    );
                });
        }
        ChatRole::Assistant => {
            frame(palette().surface, 10, 8)
                .corner_radius(8)
                .stroke(Stroke::new(1.0_f32, palette().border))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        icon(ui, Icon::Sparkles, 12.5, palette().accent);
                        ui.label(text("AI", 11.5, palette().accent).strong());
                        if let Some(updated) = &msg.updated_file {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                pill(ui, tr("Synced to tab"), palette().soft, palette().accent)
                                    .on_hover_text(msg!(
                                        "Agent updated {} and changes were reloaded into the tab.",
                                        "Agent 已直接更新实体文件 {}，改动已热重载到标签页。",
                                        updated.display()
                                    ));
                            });
                        }
                    });
                    ui.add_space(4.0);

                    if !msg.trace.is_empty() {
                        let tool_count = msg
                            .trace
                            .iter()
                            .filter(|t| matches!(t, ai::TraceItem::ToolCall { .. }))
                            .count();
                        let has_thinking = msg
                            .trace
                            .iter()
                            .any(|t| matches!(t, ai::TraceItem::Thinking { .. }));
                        let summary = match (has_thinking, tool_count) {
                            (true, n) if n > 0 => {
                                msg!("Thinking & {n} tool calls", "思考过程与 {n} 次工具调用")
                            }
                            (false, n) if n > 0 => {
                                msg!("{n} tool calls", "{n} 次工具调用")
                            }
                            (true, 0) => tr("Thinking process").to_owned(),
                            _ => msg!(
                                "Agent activity ({})",
                                "Agent 执行过程 ({})",
                                msg.trace.len()
                            ),
                        };
                        CollapsingHeader::new(text(summary, 11.5, palette().muted))
                            .id_salt(("msg_trace", msg.text.len(), msg.trace.len()))
                            .default_open(false)
                            .show(ui, |ui| {
                                render_trace_items(ui, &msg.trace, "saved_ai_trace", false);
                            });
                        ui.add_space(4.0);
                    }

                    let segments = split_markdown_blocks(&msg.text);
                    for (seg_idx, seg) in segments.into_iter().enumerate() {
                        if seg_idx > 0 {
                            ui.add_space(6.0);
                        }
                        match seg {
                            MdSegment::Prose(body) => {
                                ui.add(
                                    Label::new(text(body, 12.5, palette().ink))
                                        .selectable(true)
                                        .wrap(),
                                );
                            }
                            MdSegment::Sql(sql) => {
                                render_sql_card(
                                    ui,
                                    &sql,
                                    target_tab,
                                    target_profile,
                                    target_has_sel,
                                    actions,
                                );
                            }
                            MdSegment::Probe(sql) => {
                                frame(palette().warn_bg, 8, 6)
                                    .corner_radius(6)
                                    .stroke(Stroke::new(1.0_f32, palette().warn))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            pill(
                                                ui,
                                                tr("READ-ONLY PROBE"),
                                                palette().surface,
                                                palette().warn,
                                            );
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    if button(
                                                        ui,
                                                        Some(Icon::Copy),
                                                        "",
                                                        ButtonKind::Ghost,
                                                    )
                                                    .on_hover_text(tr("Copy SQL"))
                                                    .clicked()
                                                    {
                                                        ui.ctx().copy_text(sql.clone());
                                                    }
                                                },
                                            );
                                        });
                                        ui.add_space(4.0);
                                        ui.add(
                                            Label::new(
                                                RichText::new(&sql)
                                                    .font(results_font_id(ui.ctx(), 11.5))
                                                    .color(palette().ink),
                                            )
                                            .selectable(true)
                                            .wrap(),
                                        );
                                        ui.add_space(6.0);
                                        if target_profile.is_some() {
                                            if button(
                                                ui,
                                                Some(Icon::Play),
                                                tr("Approve & run read-only probe"),
                                                ButtonKind::Primary,
                                            )
                                            .on_hover_text(tr(
                                                "Runs in a SET SESSION TRANSACTION READ ONLY connection (max 20 rows) and sends the result back to AI.",
                                            ))
                                            .clicked()
                                            {
                                                actions.push(Action::AiApproveProbe {
                                                    sql: sql.clone(),
                                                });
                                            }
                                        } else {
                                            ui.label(text(
                                                tr("Connect a tab to MySQL to run this probe."),
                                                11.0,
                                                palette().muted,
                                            ));
                                        }
                                    });
                            }
                            MdSegment::Code { lang, body } => {
                                frame(palette().canvas, 8, 6)
                                    .corner_radius(6)
                                    .stroke(Stroke::new(1.0_f32, palette().border))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            ui.label(text(lang, 10.5, palette().muted).monospace());
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    if button(
                                                        ui,
                                                        Some(Icon::Copy),
                                                        tr("Copy"),
                                                        ButtonKind::Ghost,
                                                    )
                                                    .clicked()
                                                    {
                                                        ui.ctx().copy_text(body.clone());
                                                    }
                                                },
                                            );
                                        });
                                        ui.add(
                                            Label::new(
                                                RichText::new(body)
                                                    .font(results_font_id(ui.ctx(), 11.5))
                                                    .color(palette().ink),
                                            )
                                            .selectable(true)
                                            .wrap(),
                                        );
                                    });
                            }
                        }
                    }
                });
        }
    }
}

fn render_sql_card(
    ui: &mut Ui,
    sql: &str,
    target_tab: Option<u64>,
    target_profile: Option<&str>,
    target_has_sel: bool,
    actions: &mut Vec<Action>,
) {
    frame(palette().canvas, 8, 6)
        .corner_radius(6)
        .stroke(Stroke::new(1.0_f32, palette().border))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                pill(ui, "SQL", palette().soft, palette().accent);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, Some(Icon::Copy), "", ButtonKind::Ghost)
                        .on_hover_text(tr("Copy SQL"))
                        .clicked()
                    {
                        ui.ctx().copy_text(sql.to_owned());
                    }
                });
            });
            ui.add_space(4.0);
            ui.add(
                Label::new(
                    RichText::new(sql)
                        .font(results_font_id(ui.ctx(), 12.0))
                        .color(palette().ink),
                )
                .selectable(true)
                .wrap(),
            );
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                if let Some(tab) = target_tab {
                    if button(ui, None, tr("Insert"), ButtonKind::Primary)
                        .on_hover_text(tr("Insert at cursor in bound SQL tab"))
                        .clicked()
                    {
                        actions.push(Action::AiApplySql {
                            tab,
                            sql: sql.to_owned(),
                            mode: editor::AiApplyMode::InsertAtCursor,
                            close_inline: false,
                        });
                    }
                    if target_has_sel
                        && button(ui, None, tr("Replace"), ButtonKind::Outline)
                            .on_hover_text(tr("Replace selection in bound SQL tab"))
                            .clicked()
                    {
                        actions.push(Action::AiApplySql {
                            tab,
                            sql: sql.to_owned(),
                            mode: editor::AiApplyMode::ReplaceSelection,
                            close_inline: false,
                        });
                    }
                    if button(ui, None, tr("Overwrite"), ButtonKind::Outline)
                        .on_hover_text(tr("Replace entire content of bound SQL tab"))
                        .clicked()
                    {
                        actions.push(Action::AiApplySql {
                            tab,
                            sql: sql.to_owned(),
                            mode: editor::AiApplyMode::ReplaceAll,
                            close_inline: false,
                        });
                    }
                    if target_profile.is_some()
                        && button(ui, Some(Icon::Play), tr("Run"), ButtonKind::Ghost)
                            .on_hover_text(tr("Run this SQL on the bound tab's connection"))
                            .clicked()
                    {
                        actions.push(Action::AiRunSql {
                            tab,
                            sql: sql.to_owned(),
                        });
                    }
                }
                if let Some(profile) = target_profile
                    && button(ui, None, tr("New tab"), ButtonKind::Ghost).clicked()
                {
                    actions.push(Action::QueryWith(profile.to_owned(), sql.to_owned()));
                }
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_markdown_prose_sql_and_other_code_blocks() {
        let md = "Use this query:\n```sql\nSELECT id FROM orders;\n```\nNotes:\n```json\n{\"ok\": true}\n```\nDone.";
        let segments = split_markdown_blocks(md);
        assert_eq!(segments.len(), 5);
        assert!(matches!(&segments[0], MdSegment::Prose(p) if p == "Use this query:"));
        assert!(matches!(&segments[1], MdSegment::Sql(s) if s == "SELECT id FROM orders;"));
        assert!(matches!(&segments[2], MdSegment::Prose(p) if p == "Notes:"));
        assert!(
            matches!(&segments[3], MdSegment::Code { lang, body } if lang == "json" && body.contains("\"ok\""))
        );
        assert!(matches!(&segments[4], MdSegment::Prose(p) if p == "Done."));
    }
}
