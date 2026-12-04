use super::locale::{msg, tr};
use super::table_editor::{ColumnDraft, IndexDraft, SchemaEditState, TableEditState, TableEditTab};
use super::{App, Dialog, style::*};
use crate::{
    ai, db,
    preferences::{
        Accent, AiEngine, AiSettings, ApiProtocol, CommaStyle, IdentifierQuote, KeywordCase,
        Language, ListLayout, LocalAgentKind, NullStyle, Preferences, Theme as ThemeSetting,
    },
    profiles::{self, Environment, Profile, SshConfig, TlsMode},
    sql, updater,
};
use eframe::egui::*;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{
        atomic::Ordering,
        mpsc::{self, Receiver},
    },
    thread,
};

pub struct AiSettingsDraft {
    pub api_key: String,
    pub api_key_dirty: bool,
    pub key_bound_host: Option<String>,
    pub base_url_edited: bool,
    pub show_api_key: bool,
    pub testing: Option<Receiver<Result<String, String>>>,
    pub test_feedback: Option<(String, bool)>,
    pub model_catalogs: HashMap<String, ai::ModelCatalog>,
    pub models_attempted: HashSet<String>,
    pub models_key: Option<String>,
    pub models_rx: Option<Receiver<Result<ai::ModelCatalog, String>>>,
    pub models_error: Option<String>,
    pub model_filter: String,
    pub agents_refresh_started: bool,
}

impl AiSettingsDraft {
    pub fn from_settings(settings: &AiSettings) -> Self {
        Self {
            api_key: ai::load_api_key(settings),
            api_key_dirty: false,
            key_bound_host: ai::url_host(&settings.base_url),
            base_url_edited: false,
            show_api_key: false,
            testing: None,
            test_feedback: None,
            model_catalogs: HashMap::new(),
            models_attempted: HashSet::new(),
            models_key: None,
            models_rx: None,
            models_error: None,
            model_filter: String::new(),
            agents_refresh_started: false,
        }
    }

    fn clear_key_if_host_changed(&mut self, new_url: &str) {
        let new_host = ai::url_host(new_url);
        if new_host != self.key_bound_host {
            if !self.api_key.trim().is_empty() {
                self.api_key.clear();
                self.api_key_dirty = true;
            }
            self.key_bound_host = new_host;
            self.base_url_edited = true;
        }
    }

    fn cache_key(&self, draft: &AiSettings) -> String {
        match draft.engine {
            AiEngine::DirectApi => format!(
                "api:{:?}:{}:{}",
                draft.protocol,
                draft.base_url.trim().trim_end_matches('/'),
                !self.api_key.trim().is_empty()
            ),
            AiEngine::LocalAgent => ai::backend_cache_key(draft),
        }
    }

    fn current_catalog(&self, draft: &AiSettings) -> Option<&ai::ModelCatalog> {
        let key = self.cache_key(draft);
        self.model_catalogs.get(&key)
    }

    fn ensure_models(&mut self, ctx: &Context, draft: &AiSettings, force: bool) {
        if cfg!(test) {
            return;
        }
        if !self.agents_refresh_started {
            self.agents_refresh_started = true;
            ai::refresh_detected_agents_async(ctx.clone());
        }
        // Never auto-send API keys to a newly typed or switched Direct API URL; wait for explicit refresh.
        if !force && draft.engine == AiEngine::DirectApi && self.base_url_edited {
            return;
        }
        let key = self.cache_key(draft);
        if force {
            self.base_url_edited = false;
            self.models_attempted.remove(&key);
            self.models_error = None;
        } else if self.model_catalogs.contains_key(&key)
            || self.models_attempted.contains(&key)
            || self.models_key.as_deref() == Some(key.as_str())
        {
            return;
        }
        if draft.engine == AiEngine::DirectApi {
            let base = draft.base_url.trim();
            let is_local = ai::url_host(base).is_some_and(|h| ai::is_loopback_host(&h));
            if base.is_empty() || (!force && self.api_key.trim().is_empty() && !is_local) {
                return;
            }
        }
        self.models_attempted.insert(key.clone());
        self.models_key = Some(key);
        self.models_error = None;
        self.models_rx = Some(ai::fetch_models_async(
            ctx.clone(),
            draft.clone(),
            self.api_key.clone(),
        ));
    }

    fn poll(&mut self) {
        if let Some(rx) = &self.models_rx {
            match rx.try_recv() {
                Ok(res) => {
                    let key = self.models_key.take();
                    self.models_rx = None;
                    match res {
                        Ok(catalog) => {
                            if let Some(k) = key {
                                self.model_catalogs.insert(k, catalog);
                            }
                            self.models_error = None;
                        }
                        Err(err) => {
                            self.models_error = Some(err);
                        }
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.models_rx = None;
                    self.models_key = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let Some(rx) = &self.testing else {
            return;
        };
        let res = match rx.try_recv() {
            Ok(res) => res,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err(tr("AI connection test stopped unexpectedly.").to_owned())
            }
        };
        self.testing = None;
        self.test_feedback = Some(match res {
            Ok(detail) => (
                msg!("Connection ready · {detail}", "连接正常 · {detail}"),
                false,
            ),
            Err(err) => (err, true),
        });
    }
}

pub enum UpdateDialog {
    Checking(Receiver<Result<updater::CheckStatus, String>>),
    UpToDate {
        current: String,
    },
    Available(updater::ReleaseInfo),
    Downloading {
        release: updater::ReleaseInfo,
        job: updater::DownloadJob,
    },
    ReadyToInstall {
        release: updater::ReleaseInfo,
        installer_path: PathBuf,
    },
    Error(String),
}

pub struct Connection {
    profile: Profile,
    password: String,
    ssh_password: String,
    ssh_password_edited: bool,
    port: String,
    ssh_port: String,
    query_timeout: String,
    connect_only: bool,
    remember: bool,
    password_edited: bool,
    saved_password_unavailable: bool,
    feedback: Option<(String, bool)>,
    testing: Option<Receiver<Result<db::SessionInfo, db::Failure>>>,
}

impl Connection {
    pub fn new(profile: Profile, connect_only: bool, remember_by_default: bool) -> Self {
        let remember = cfg!(windows) && (profile.credential_id.is_some() || remember_by_default);
        let saved_password = profile
            .credential_id
            .as_deref()
            .map(profiles::password)
            .transpose();
        let saved_password_unavailable = saved_password.is_err();
        let password = saved_password.ok().flatten().unwrap_or_default();
        let ssh_password = profile
            .ssh
            .as_ref()
            .and_then(|s| s.ssh_credential_id.as_deref())
            .and_then(|id| profiles::password(id).ok())
            .unwrap_or_default();
        let ssh_port = profile.ssh.as_ref().map_or(22, |s| s.port).to_string();
        let query_timeout = profile
            .query_timeout_secs
            .map(|v| v.to_string())
            .unwrap_or_default();
        Self {
            port: profile.port.to_string(),
            ssh_port,
            query_timeout,
            profile,
            password,
            ssh_password,
            ssh_password_edited: false,
            connect_only,
            remember,
            password_edited: false,
            saved_password_unavailable,
            feedback: None,
            testing: None,
        }
    }

    fn validated(&self) -> Result<Profile, String> {
        let mut profile = self.profile.clone();
        profile.name = profile.name.trim().into();
        profile.group = profile.group.trim().into();
        profile.note = profile.note.trim().into();
        profile.host = profile.host.trim().into();
        profile.user = profile.user.trim().into();
        profile.database = profile.database.trim().into();
        profile.port = self
            .port
            .trim()
            .parse::<u16>()
            .ok()
            .filter(|port| *port > 0)
            .ok_or_else(|| tr("Enter a port between 1 and 65535.").to_owned())?;
        if profile.host.is_empty() || profile.user.is_empty() {
            return Err(tr("Host and username are required.").into());
        }
        if let Some(ssh) = &mut profile.ssh
            && ssh.enabled
        {
            ssh.host = ssh.host.trim().into();
            ssh.user = ssh.user.trim().into();
            ssh.proxy_jump = ssh.proxy_jump.trim().into();
            ssh.port = self
                .ssh_port
                .trim()
                .parse::<u16>()
                .ok()
                .filter(|port| *port > 0)
                .ok_or_else(|| tr("Enter an SSH port between 1 and 65535.").to_owned())?;
            if ssh.host.is_empty() || ssh.user.is_empty() {
                return Err(tr("SSH host and username are required.").into());
            }
        } else {
            profile.ssh = None;
        }
        let timeout_trimmed = self.query_timeout.trim();
        if timeout_trimmed.is_empty() {
            profile.query_timeout_secs = None;
        } else {
            let secs = timeout_trimmed
                .parse::<u16>()
                .ok()
                .filter(|v| *v <= 3600)
                .ok_or_else(|| {
                    tr("Enter a query timeout between 0 (no limit) and 3600 seconds.").to_owned()
                })?;
            profile.query_timeout_secs = Some(secs);
        }
        profile.keepalive_secs = profile.keepalive_secs.min(600);
        if profile.name.is_empty() {
            profile.name = format!("{} @ {}", profile.user, profile.host);
        }
        Ok(profile)
    }

    fn test(&mut self, ctx: &Context, profile: Profile) {
        let (sender, receiver) = mpsc::channel();
        let password = self.password.clone();
        let ssh_secret = (!self.ssh_password.is_empty()).then(|| self.ssh_password.clone());
        let ctx = ctx.clone();
        self.feedback = None;
        self.testing = Some(receiver);
        thread::spawn(move || {
            let _ = sender.send(db::test_connection_with_ssh_secret(
                &profile, password, ssh_secret,
            ));
            ctx.request_repaint();
        });
    }

    fn poll(&mut self) {
        let Some(receiver) = &self.testing else {
            return;
        };
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err(db::Failure::local(
                tr("The connection test ended unexpectedly."),
                true,
            )),
        };
        self.testing = None;
        self.feedback = Some(match result {
            Ok(info) => (
                msg!(
                    "Connection successful · MySQL {}",
                    "连接成功 · MySQL {}",
                    info.version
                ),
                false,
            ),
            Err(error) => (error.message, true),
        });
    }
}

enum Submit {
    None,
    Dismiss,
    Test,
    Save,
    Connect,
}

pub fn show(ctx: &Context, app: &mut App) {
    let Some(mut dialog) = app.dialog.take() else {
        return;
    };
    let keep = match &mut dialog {
        Dialog::Settings {
            draft,
            error,
            page,
            ai,
        } => settings(ctx, app, draft, error, page, ai),
        Dialog::Shortcuts => shortcuts(ctx),
        Dialog::About => about(ctx, app),
        Dialog::Update(state) => update_dialog(ctx, app, state),
        Dialog::EditSchema { state, error } => edit_schema(ctx, app, state, error),
        Dialog::EditTable { state, error } => edit_table(ctx, app, state, error),
        Dialog::Connection(form) => connection(ctx, app, form),
        Dialog::Remove(id) => {
            let name = app
                .get_profile(id)
                .map_or(tr("this connection"), |profile| profile.name.as_str());
            match confirm(
                ctx,
                tr("Remove saved connection?"),
                &msg!(
                    "Remove {name} and its saved password from Dockline SQL.",
                    "从 Dockline SQL 中删除 {name} 及其保存的密码。"
                ),
                tr("Remove connection"),
            ) {
                Choice::Yes => {
                    app.remove_profile(id);
                    false
                }
                Choice::No => false,
                Choice::Pending => true,
            }
        }
        Dialog::Close(id) => {
            let is_object = app
                .tabs
                .iter()
                .any(|t| t.id == *id && matches!(t.content, super::Content::Object(_)));
            match confirm(
                ctx,
                if is_object {
                    tr("Close tab with staged table edits?")
                } else {
                    tr("Close unsaved query?")
                },
                if is_object {
                    tr("Pending inline table edits have not been applied and will be discarded.")
                } else {
                    tr("Save the SQL before closing to keep your edits.")
                },
                tr("Discard edits"),
            ) {
                Choice::Yes => {
                    app.close_tab(*id);
                    false
                }
                Choice::No => false,
                Choice::Pending => true,
            }
        }
        Dialog::Exit => {
            let has_tx = app.has_open_transactions();
            let detail = if has_tx {
                tr(
                    "Open transactions will be rolled back, unsaved edits discarded, and all sessions closed.",
                )
            } else {
                tr("Unsaved edits will be discarded and open sessions will close.")
            };
            match confirm(ctx, tr("Exit Dockline SQL?"), detail, tr("Exit")) {
                Choice::Yes => {
                    app.allow_exit = true;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                    false
                }
                Choice::No => false,
                Choice::Pending => true,
            }
        }
        Dialog::ConfirmDisconnect {
            profile_id,
            connection_name,
        } => {
            let response = modal("confirm disconnect tx").show(ctx, |ui| {
                ui.set_width(440.0);
                ui.horizontal(|ui| {
                    pill(ui, "TX", palette().warn_bg, palette().warn);
                    ui.label(text(tr("Uncommitted transaction"), 18.0, palette().ink).strong());
                });
                ui.add_space(4.0);
                ui.label(text(
                    msg!(
                        "{connection_name} has an uncommitted transaction. Disconnecting now will roll back uncommitted changes.",
                        "{connection_name} 存在未提交的事务。现在断开将自动回滚未提交的修改。"
                    ),
                    13.0,
                    palette().muted,
                ));
                ui.add_space(10.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, None, tr("Rollback & disconnect"), ButtonKind::Danger).clicked() {
                        Submit::Save
                    } else if button(ui, None, tr("Cancel"), ButtonKind::Outline).clicked() {
                        Submit::Dismiss
                    } else {
                        Submit::None
                    }
                })
                .inner
            });
            if matches!(response.inner, Submit::Save) {
                app.disconnect(profile_id);
                app.notice(tr("Disconnected"), false);
                false
            } else {
                !(matches!(response.inner, Submit::Dismiss) || response.should_close())
            }
        }
        Dialog::ConfirmAdminWrite {
            connection_name,
            summary,
            sql,
            pending,
        } => {
            let modal_w = (ctx.content_rect().width() - 96.0).clamp(440.0, 620.0);
            let response = modal("confirm admin write").show(ctx, |ui| {
                ui.set_width(modal_w);
                ui.horizontal(|ui| {
                    pill(ui, tr("PRODUCTION"), palette().error_bg, palette().error);
                    ui.label(text(tr("Confirm production change"), 18.0, palette().ink).strong());
                });
                ui.add_space(4.0);
                ui.label(text(
                    format!("{connection_name} · {summary}"),
                    13.0,
                    palette().error,
                ));
                ui.add_space(4.0);
                let mut read_only = sql.as_str();
                ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                    ui.add(
                        TextEdit::multiline(&mut read_only)
                            .font(TextStyle::Monospace)
                            .desired_width(modal_w - 14.0),
                    );
                });
                ui.add_space(8.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, None, tr("Execute anyway"), ButtonKind::Danger).clicked() {
                        Submit::Save
                    } else if button(ui, None, tr("Cancel"), ButtonKind::Outline).clicked() {
                        Submit::Dismiss
                    } else {
                        Submit::None
                    }
                })
                .inner
            });
            if matches!(response.inner, Submit::Save) {
                let pending = pending.clone();
                app.execute_confirmed_admin_write(pending);
                false
            } else {
                !(matches!(response.inner, Submit::Dismiss) || response.should_close())
            }
        }
        Dialog::AiRemoteConsent {
            endpoint_host,
            pending_tab,
            pending_prompt,
            pending_inline,
        } => {
            let response = modal("ai remote consent").show(ctx, |ui| {
                ui.set_width(480.0);
                ui.horizontal(|ui| {
                    pill(ui, "AI", palette().soft, palette().accent);
                    ui.label(
                        text(tr("Confirm sending context to remote AI"), 18.0, palette().ink)
                            .strong(),
                    );
                });
                ui.add_space(6.0);
                ui.label(text(
                    msg!(
                        "Your request will be sent to external endpoint {endpoint_host}.\n\nIncluded context:\n• Database schema metadata (table/column names and comments when enabled)\n• Active tab SQL, selection, and latest MySQL error (only when 'Include current tab SQL & selection' is enabled)\n• Query result row data and passwords are NEVER sent.",
                        "本次请求将发送至外部接口 {endpoint_host}。\n\n将附带的上下文：\n• 数据库结构元数据（表名、列名及开启时的列注释）\n• 当前标签页 SQL、选中文本及最近报错（仅在开启「附带当前标签 SQL 与选区」时发送）\n• 绝不会发送查询结果行数据或数据库密码。"
                    ),
                    12.5,
                    palette().muted,
                ));
                ui.add_space(10.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, None, tr("Continue & remember"), ButtonKind::Primary).clicked() {
                        Submit::Save
                    } else if button(ui, None, tr("Cancel"), ButtonKind::Outline).clicked() {
                        Submit::Dismiss
                    } else {
                        Submit::None
                    }
                })
                .inner
            });
            if matches!(response.inner, Submit::Save) {
                let tab = *pending_tab;
                let prompt = pending_prompt.clone();
                let inline = *pending_inline;
                app.accept_ai_remote_consent(ctx, tab, prompt, inline);
                false
            } else {
                !(matches!(response.inner, Submit::Dismiss) || response.should_close())
            }
        }
        Dialog::Cell {
            label,
            value,
            pretty,
        } => {
            let parsed_json = serde_json::from_str::<serde_json::Value>(value)
                .ok()
                .filter(|v| {
                    matches!(
                        v,
                        serde_json::Value::Object(_) | serde_json::Value::Array(_)
                    )
                })
                .and_then(|v| serde_json::to_string_pretty(&v).ok());
            let shown = if *pretty {
                parsed_json.as_deref().unwrap_or(value.as_str())
            } else {
                value.as_str()
            };
            let modal_w = (ctx.content_rect().width() - 96.0).clamp(440.0, 680.0);
            let response = modal("cell detail").show(ctx, |ui| {
                ui.set_width(modal_w);
                ui.horizontal(|ui| {
                    ui.add(
                        Label::new(text(label.as_str(), 17.0, palette().ink).strong()).truncate(),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let meta = msg!(
                            "{} chars · {} B",
                            "{} 字符 · {} 字节",
                            value.chars().count(),
                            value.len()
                        );
                        ui.label(text(meta, 11.5, palette().muted));
                        if parsed_json.is_some()
                            && pill(
                                ui,
                                if *pretty { "JSON" } else { "RAW" },
                                palette().soft,
                                palette().accent,
                            )
                            .on_hover_text(tr("Toggle pretty JSON / raw view"))
                            .clicked()
                        {
                            *pretty = !*pretty;
                        }
                    });
                });
                ui.add_space(4.0);
                let mut read_only = shown;
                ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
                    ui.add(
                        TextEdit::multiline(&mut read_only)
                            .font(TextStyle::Monospace)
                            .desired_width(modal_w - 14.0),
                    );
                });
                ui.add_space(6.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let close = button(ui, None, tr("Close"), ButtonKind::Outline).clicked();
                    if button(ui, Some(Icon::Copy), tr("Copy value"), ButtonKind::Primary).clicked()
                    {
                        ctx.copy_text(shown.to_owned());
                    }
                    if parsed_json.is_some()
                        && *pretty
                        && button(ui, None, tr("Copy raw"), ButtonKind::Ghost).clicked()
                    {
                        ctx.copy_text(value.clone());
                    }
                    close
                })
                .inner
            });
            !(response.inner || response.should_close())
        }
        Dialog::EditCell {
            tab,
            row,
            col,
            column_name,
            value,
            is_null,
        } => {
            let response = modal("edit cell").show(ctx, |ui| {
                ui.set_width(480.0);
                ui.label(
                    text(
                        msg!(
                            "Edit {} · Row {}",
                            "编辑 {} · 第 {} 行",
                            column_name,
                            *row + 1
                        ),
                        17.0,
                        palette().ink,
                    )
                    .strong(),
                );
                ui.checkbox(is_null, tr("Set as SQL NULL"));
                ui.add_enabled_ui(!*is_null, |ui| {
                    ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                        ui.add(
                            TextEdit::multiline(value)
                                .font(TextStyle::Monospace)
                                .desired_width(460.0)
                                .desired_rows(5),
                        );
                    });
                });
                ui.add_space(6.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, None, tr("Stage change"), ButtonKind::Primary).clicked() {
                        Submit::Save
                    } else if button(ui, None, tr("Cancel"), ButtonKind::Ghost).clicked() {
                        Submit::Dismiss
                    } else {
                        Submit::None
                    }
                })
                .inner
            });
            if matches!(response.inner, Submit::Save) {
                let staged = if *is_null { None } else { Some(value.clone()) };
                app.stage_table_cell(*tab, *row, *col, staged);
                false
            } else {
                !(matches!(response.inner, Submit::Dismiss) || response.should_close())
            }
        }
        Dialog::InsertRow {
            tab,
            columns,
            values,
        } => {
            let response = modal("insert row").show(ctx, |ui| {
                ui.set_width(520.0);
                ui.label(text(tr("Add new row"), 18.0, palette().ink).strong());
                ui.label(text(
                    tr("Leave fields unchecked to use column DEFAULT / AUTO_INCREMENT."),
                    12.0,
                    palette().muted,
                ));
                ui.add_space(4.0);
                ScrollArea::vertical().max_height(340.0).show(ui, |ui| {
                    Grid::new("insert row fields")
                        .num_columns(3)
                        .spacing(vec2(10.0, 6.0))
                        .show(ui, |ui| {
                            for (idx, col) in columns.iter().enumerate() {
                                let (enabled, text_val) = &mut values[idx];
                                ui.checkbox(enabled, "");
                                ui.label(text(col, 12.5, palette().ink).monospace());
                                let edit = ui.add(
                                    TextEdit::singleline(text_val)
                                        .hint_text("DEFAULT / NULL")
                                        .desired_width(270.0),
                                );
                                if edit.changed() && !text_val.is_empty() {
                                    *enabled = true;
                                }
                                ui.end_row();
                            }
                        });
                });
                ui.add_space(6.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, None, tr("Stage row"), ButtonKind::Primary).clicked() {
                        Submit::Save
                    } else if button(ui, None, tr("Cancel"), ButtonKind::Ghost).clicked() {
                        Submit::Dismiss
                    } else {
                        Submit::None
                    }
                })
                .inner
            });
            if matches!(response.inner, Submit::Save) {
                let row: Vec<Option<String>> = values
                    .iter()
                    .map(|(enabled, v)| enabled.then(|| v.clone()))
                    .collect();
                app.stage_insert_row(*tab, row);
                false
            } else {
                !(matches!(response.inner, Submit::Dismiss) || response.should_close())
            }
        }
        Dialog::ReviewEdits {
            tab,
            profile,
            connection_name,
            environment,
            sql,
            statements,
        } => {
            let modal_w = (ctx.content_rect().width() - 96.0).clamp(480.0, 680.0);
            let is_prod = *environment == Environment::Production;
            let response = modal("review table edits").show(ctx, |ui| {
                ui.set_width(modal_w);
                ui.horizontal(|ui| {
                    ui.label(text(tr("Review generated SQL"), 18.0, palette().ink).strong());
                    pill(ui, connection_name, palette().soft, palette().accent);
                    if is_prod {
                        pill(ui, tr("PRODUCTION"), palette().error_bg, palette().error);
                    }
                });
                ui.label(text(
                    if is_prod {
                        tr("PRODUCTION connection: all statements run inside a transaction with row-count verification, and roll back on any mismatch.")
                    } else {
                        tr("Verify the SQL statements before applying changes to MySQL (runs atomically in a transaction).")
                    },
                    12.5,
                    if is_prod {
                        palette().error
                    } else {
                        palette().muted
                    },
                ));
                ui.add_space(4.0);
                let mut read_only = sql.as_str();
                ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                    ui.add(
                        TextEdit::multiline(&mut read_only)
                            .font(TextStyle::Monospace)
                            .desired_width(modal_w - 14.0),
                    );
                });
                ui.add_space(6.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let apply_kind = if is_prod {
                        ButtonKind::Danger
                    } else {
                        ButtonKind::Primary
                    };
                    if button(ui, None, tr("Apply changes"), apply_kind).clicked() {
                        Submit::Save
                    } else if button(ui, None, tr("Cancel"), ButtonKind::Ghost).clicked() {
                        Submit::Dismiss
                    } else {
                        if button(ui, Some(Icon::Copy), tr("Copy"), ButtonKind::Outline).clicked() {
                            ctx.copy_text(sql.clone());
                        }
                        Submit::None
                    }
                })
                .inner
            });
            if matches!(response.inner, Submit::Save) {
                app.apply_table_edits(*tab, profile.clone(), sql.clone(), statements.clone());
                false
            } else {
                !(matches!(response.inner, Submit::Dismiss) || response.should_close())
            }
        }
        Dialog::ConfirmSql {
            tab,
            profile_id,
            connection_name,
            reason,
            sql,
        } => {
            let modal_w = (ctx.content_rect().width() - 96.0).clamp(440.0, 620.0);
            let response = modal("confirm unsafe sql").show(ctx, |ui| {
                ui.set_width(modal_w);
                ui.horizontal(|ui| {
                    pill(ui, tr("WARNING"), palette().error_bg, palette().error);
                    ui.label(text(tr("Confirm SQL execution"), 18.0, palette().ink).strong());
                });
                ui.add_space(4.0);
                ui.label(text(
                    msg!(
                        "{connection_name} · {}",
                        "{connection_name} · {}",
                        tr(reason)
                    ),
                    13.0,
                    palette().error,
                ));
                ui.add_space(4.0);
                let mut read_only = sql.as_str();
                ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                    ui.add(
                        TextEdit::multiline(&mut read_only)
                            .font(TextStyle::Monospace)
                            .desired_width(modal_w - 14.0),
                    );
                });
                ui.add_space(8.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, None, tr("Execute anyway"), ButtonKind::Primary).clicked() {
                        Submit::Save
                    } else if button(ui, None, tr("Cancel"), ButtonKind::Outline).clicked() {
                        Submit::Dismiss
                    } else {
                        Submit::None
                    }
                })
                .inner
            });
            if matches!(response.inner, Submit::Save) {
                app.run_sql_unchecked(Some(ctx), sql.clone(), profile_id.clone(), *tab);
                false
            } else {
                !(matches!(response.inner, Submit::Dismiss) || response.should_close())
            }
        }
        Dialog::Export {
            format,
            full_query,
            can_stream,
        } => {
            let response = modal("export results").show(ctx, |ui| {
                ui.set_width(450.0);
                ui.label(text(tr("Export results"), 18.0, palette().ink).strong());
                ui.add_space(6.0);
                ui.label(text(tr("Format"), 12.5, palette().muted));
                ui.horizontal_wrapped(|ui| {
                    for option in db::ExportFormat::ALL {
                        ui.selectable_value(format, option, option.label());
                    }
                });
                ui.add_space(6.0);
                ui.label(text(tr("Scope"), 12.5, palette().muted));
                ui.radio_value(full_query, false, tr("Loaded rows in current view"));
                ui.add_enabled_ui(*can_stream, |ui| {
                    ui.radio_value(
                        full_query,
                        true,
                        tr("Full query (stream directly from MySQL)"),
                    );
                });
                ui.add_space(10.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, Some(Icon::Export), tr("Export…"), ButtonKind::Primary).clicked()
                    {
                        Submit::Save
                    } else if button(ui, None, tr("Cancel"), ButtonKind::Ghost).clicked() {
                        Submit::Dismiss
                    } else {
                        Submit::None
                    }
                })
                .inner
            });
            if matches!(response.inner, Submit::Save) {
                app.perform_export(ctx, *format, *full_query);
                false
            } else {
                !(matches!(response.inner, Submit::Dismiss) || response.should_close())
            }
        }
        Dialog::Import(state) => super::import_dialog::show(ctx, app, state),
        Dialog::ChooseObject {
            profile,
            name,
            objects,
        } => {
            let response = modal("choose source object").show(ctx, |ui| {
                ui.set_width(460.0);
                ui.label(
                    text(
                        msg!("Open source · {name}", "打开源码 · {name}"),
                        20.0,
                        palette().ink,
                    )
                    .strong(),
                );
                ScrollArea::vertical()
                    .max_height(280.0)
                    .show(ui, |ui| {
                        for object in objects.iter() {
                            if button(
                                ui,
                                Some(object_icon(object.kind)),
                                &format!("{} {}", tr(object.kind.keyword()), object.qualified()),
                                ButtonKind::Ghost,
                            )
                            .clicked()
                            {
                                return Some(object.clone());
                            }
                        }
                        None
                    })
                    .inner
            });
            if let Some(object) = response.inner {
                app.open_object(profile.clone(), object, Some(db::Inspection::Definition));
                false
            } else {
                !response.should_close()
            }
        }
        Dialog::Palette(state) => {
            let (keep, chosen) = super::palette::show_palette(ctx, app, state);
            if let Some(act) = chosen {
                app.action(ctx, act);
            }
            keep
        }
        Dialog::Snippets(state) => super::palette::show_snippets_dialog(ctx, app, state),
        Dialog::SqlParams(state) => super::palette::show_sql_params_dialog(ctx, app, state),
        Dialog::BackupRestore(state) => super::backup_dialog::show(ctx, app, state),
        Dialog::ResultDiff(state) => super::result_diff::show(ctx, state),
        Dialog::ProfileTransfer { feedback } => profile_transfer_dialog(ctx, app, feedback),
        Dialog::MaintenanceResult { title, sql, grid } => {
            let modal_w = (ctx.content_rect().width() - 96.0).clamp(520.0, 740.0);
            let response = modal("table maintenance result").show(ctx, |ui| {
                ui.set_width(modal_w);
                ui.label(text(title.as_str(), 18.0, palette().ink).strong());
                ui.label(text(sql.as_str(), 12.0, palette().muted).monospace());
                ui.add_space(6.0);
                ScrollArea::both().max_height(280.0).show(ui, |ui| {
                    Grid::new("maintenance_result_grid")
                        .striped(true)
                        .spacing(vec2(14.0, 6.0))
                        .show(ui, |ui| {
                            for col in &grid.columns {
                                ui.label(text(col, 12.0, palette().muted).strong());
                            }
                            ui.end_row();
                            for row in &grid.rows {
                                for cell in row {
                                    let txt = cell.text();
                                    let color = if txt.eq_ignore_ascii_case("error") {
                                        palette().error
                                    } else if txt.eq_ignore_ascii_case("warning")
                                        || txt.eq_ignore_ascii_case("note")
                                    {
                                        palette().warn
                                    } else {
                                        palette().ink
                                    };
                                    ui.label(text(txt, 12.0, color).monospace());
                                }
                                ui.end_row();
                            }
                        });
                });
                ui.add_space(8.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, None, tr("Close"), ButtonKind::Primary).clicked() {
                        Submit::Dismiss
                    } else {
                        if button(ui, Some(Icon::Copy), tr("Copy SQL"), ButtonKind::Outline)
                            .clicked()
                        {
                            ctx.copy_text(sql.clone());
                        }
                        Submit::None
                    }
                })
                .inner
            });
            !(matches!(response.inner, Submit::Dismiss) || response.should_close())
        }
    };
    if keep {
        app.dialog = Some(dialog);
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum SettingsPage {
    Appearance,
    Editor,
    Formatting,
    Results,
    Connections,
    Export,
    Ai,
    Updates,
}

impl SettingsPage {
    const ALL: [Self; 8] = [
        Self::Appearance,
        Self::Editor,
        Self::Formatting,
        Self::Results,
        Self::Connections,
        Self::Export,
        Self::Ai,
        Self::Updates,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Appearance => tr("Appearance"),
            Self::Editor => tr("SQL editor"),
            Self::Formatting => tr("SQL formatting"),
            Self::Results => tr("Results"),
            Self::Connections => tr("Connections"),
            Self::Export => tr("Export"),
            Self::Ai => tr("AI assistant"),
            Self::Updates => tr("Updates"),
        }
    }

    fn icon(self) -> Icon {
        match self {
            Self::Appearance => Icon::Sliders,
            Self::Editor => Icon::Query,
            Self::Formatting => Icon::Format,
            Self::Results => Icon::Table,
            Self::Connections => Icon::Shield,
            Self::Export => Icon::Export,
            Self::Ai => Icon::Sparkles,
            Self::Updates => Icon::Download,
        }
    }
}

fn accent_swatch(accent: Accent) -> Color32 {
    match accent {
        Accent::Teal => rgb(0x0D7A66),
        Accent::Blue => rgb(0x2563EB),
        Accent::Purple => rgb(0x7C3AED),
        Accent::Amber => rgb(0xB45309),
    }
}

fn settings_card(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui)) {
    frame(palette().canvas, 14, 12)
        .corner_radius(8)
        .stroke(Stroke::new(1.0_f32, palette().border))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.visuals_mut().widgets.inactive.weak_bg_fill = palette().surface;
            ui.label(text(title, 12.0, palette().accent).strong());
            ui.add_space(6.0);
            body(ui);
        });
    ui.add_space(8.0);
}

fn setting_row_sized(
    ui: &mut Ui,
    title: &str,
    subtitle: &str,
    control_w: f32,
    control: impl FnOnce(&mut Ui),
) {
    ui.horizontal(|ui| {
        let gap = ui.spacing().item_spacing.x;
        let left_w = (ui.available_width() - control_w - gap).max(140.0);
        ui.allocate_ui_with_layout(vec2(left_w, 0.0), Layout::top_down(Align::LEFT), |ui| {
            ui.label(text(title, 13.0, palette().ink));
            if !subtitle.is_empty() {
                ui.add(Label::new(text(subtitle, 11.5, palette().muted)).wrap());
            }
        });
        ui.with_layout(Layout::right_to_left(Align::Center), control);
    });
    ui.add_space(6.0);
}

fn setting_row(ui: &mut Ui, title: &str, subtitle: &str, control: impl FnOnce(&mut Ui)) {
    setting_row_sized(ui, title, subtitle, 196.0, control);
}

fn setting_toggle(ui: &mut Ui, title: &str, subtitle: &str, value: &mut bool) {
    setting_row_sized(ui, title, subtitle, 36.0, |ui| {
        ui.visuals_mut().widgets.inactive.bg_fill = palette().surface;
        ui.checkbox(value, "");
    });
}

fn setting_slider(ui: &mut Ui, title: &str, subtitle: &str, slider: Slider<'_>) {
    setting_row_sized(ui, title, subtitle, 210.0, |ui| {
        ui.allocate_ui_with_layout(
            vec2(210.0, 26.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.spacing_mut().slider_width = 132.0;
                ui.spacing_mut().slider_rail_height = 6.0;
                let colors = palette();
                let visuals = ui.visuals_mut();
                visuals.widgets.inactive.bg_fill = colors.nav_line;
                visuals.widgets.inactive.weak_bg_fill = colors.surface;
                visuals.widgets.inactive.fg_stroke = Stroke::new(1.5_f32, colors.accent);
                visuals.widgets.hovered.bg_fill = colors.surface;
                visuals.widgets.hovered.fg_stroke = Stroke::new(1.75_f32, colors.accent);
                visuals.widgets.active.bg_fill = colors.surface;
                visuals.widgets.active.fg_stroke = Stroke::new(2.0_f32, colors.accent);
                visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(
                    colors.accent.r(),
                    colors.accent.g(),
                    colors.accent.b(),
                    190,
                );
                ui.add(
                    slider
                        .trailing_fill(true)
                        .handle_shape(eframe::egui::style::HandleShape::Circle),
                );
            },
        );
    });
}

fn choice_control<T: Copy + PartialEq>(
    ui: &mut Ui,
    id: &'static str,
    value: &mut T,
    options: &[T],
    name: impl Fn(T) -> &'static str,
) {
    ComboBox::from_id_salt(id)
        .width(160.0)
        .selected_text(tr(name(*value)))
        .show_ui(ui, |ui| {
            for &option in options {
                ui.selectable_value(value, option, tr(name(option)));
            }
        });
}

fn font_picker(ui: &mut Ui, id: &'static str, value: &mut String, code_font: bool) {
    if button(ui, Some(Icon::Folder), "", ButtonKind::Outline)
        .on_hover_text(tr("Choose custom font file (.ttf / .otf / .ttc)"))
        .clicked()
        && let Some(path) = rfd::FileDialog::new()
            .add_filter(tr("Font files"), &["ttf", "otf", "ttc"])
            .pick_file()
    {
        *value = path.to_string_lossy().into_owned();
    }
    let display = if value.trim().is_empty() {
        tr("System default").to_owned()
    } else if std::path::Path::new(value).is_file() {
        std::path::Path::new(value)
            .file_name()
            .map_or_else(|| value.clone(), |f| f.to_string_lossy().into_owned())
    } else {
        value.clone()
    };
    ComboBox::from_id_salt(id)
        .width(196.0)
        .selected_text(display)
        .show_ui(ui, |ui| {
            ui.selectable_value(value, String::new(), tr("System default"));
            if code_font {
                let default_name = crate::preferences::DEFAULT_CODE_FONT;
                if !installed_fonts()
                    .iter()
                    .any(|f| f.label.eq_ignore_ascii_case(default_name))
                {
                    ui.selectable_value(
                        value,
                        default_name.to_owned(),
                        format!("{default_name} ({})", tr("if installed")),
                    );
                }
            }
            for font in installed_fonts() {
                ui.selectable_value(value, font.label.clone(), &font.label);
            }
        });
}

fn settings(
    ctx: &Context,
    app: &mut App,
    draft: &mut Preferences,
    error: &mut Option<String>,
    page: &mut SettingsPage,
    ai_draft: &mut AiSettingsDraft,
) -> bool {
    ai_draft.poll();
    let mut trigger_update_check = false;
    let modal_w = (ctx.content_rect().width() - 64.0).clamp(520.0, 760.0);
    let body_h = (ctx.content_rect().height() - 190.0).clamp(260.0, 460.0);
    let response = modal("application settings").show(ctx, |ui| {
        ui.set_width(modal_w);
        ui.horizontal(|ui| {
            icon(ui, Icon::Sliders, 19.0, palette().accent);
            ui.label(text(tr("Settings"), 20.0, palette().ink).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(text(
                    format!("v{}", updater::CURRENT_VERSION),
                    11.5,
                    palette().muted,
                ));
            });
        });
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(4.0);

        let nav_w = 160.0;
        let nav_gap = 12.0;
        let right_w = (modal_w - nav_w - nav_gap).max(280.0);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = nav_gap;
            frame(palette().nav, 6, 6)
                .corner_radius(8)
                .stroke(Stroke::new(1.0_f32, palette().border))
                .show(ui, |ui| {
                    let inner_w = nav_w - 12.0;
                    let inner_h = (body_h - 12.0).max(200.0);
                    ui.allocate_ui_with_layout(
                        vec2(inner_w, inner_h),
                        Layout::top_down(Align::LEFT),
                        |ui| {
                            ui.set_min_size(vec2(inner_w, inner_h));
                            ui.set_max_width(inner_w);
                            ui.spacing_mut().item_spacing.y = 4.0;
                            for option in SettingsPage::ALL {
                                let active = *page == option;
                                let (rect, resp) =
                                    ui.allocate_exact_size(vec2(inner_w, 34.0), Sense::click());
                                if ui.is_rect_visible(rect) {
                                    let p = ui.painter_at(rect);
                                    if active {
                                        p.rect_filled(rect, 6, palette().soft);
                                        p.rect_filled(
                                            Rect::from_min_size(
                                                rect.min + vec2(0.0, 7.0),
                                                vec2(3.0, rect.height() - 14.0),
                                            ),
                                            1,
                                            palette().accent,
                                        );
                                    } else if resp.hovered() {
                                        p.rect_filled(rect, 6, palette().nav_panel);
                                    }
                                    let color = if active {
                                        palette().accent
                                    } else {
                                        palette().nav_text
                                    };
                                    option.icon().paint(
                                        &p,
                                        pos2(rect.left() + 18.0, rect.center().y),
                                        14.0,
                                        color,
                                    );
                                    p.text(
                                        pos2(rect.left() + 36.0, rect.center().y),
                                        Align2::LEFT_CENTER,
                                        option.label(),
                                        FontId::proportional(13.0),
                                        color,
                                    );
                                }
                                if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                    *page = option;
                                }
                            }
                        },
                    );
                });

            ui.allocate_ui_with_layout(
                vec2(right_w, body_h),
                Layout::top_down(Align::LEFT),
                |ui| {
                    ScrollArea::vertical()
                        .id_salt(("settings page", *page as u8))
                        .max_height(body_h)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            Frame::new()
                                .inner_margin(Margin {
                                    right: 10,
                                    ..Margin::ZERO
                                })
                                .show(ui, |ui| match page {
                            SettingsPage::Appearance => {
                                settings_card(ui, tr("Appearance"), |ui| {
                                    setting_row(
                                        ui,
                                        tr("Language"),
                                        tr("Switch interface display language"),
                                        |ui| {
                                            choice_control(
                                                ui,
                                                "settings_language",
                                                &mut draft.language,
                                                &Language::ALL,
                                                Language::label,
                                            );
                                        },
                                    );
                                    setting_row(
                                        ui,
                                        tr("Theme"),
                                        tr("Choose light, dark, or follow Windows"),
                                        |ui| {
                                            ui.horizontal(|ui| {
                                                for option in ThemeSetting::ALL.into_iter().rev() {
                                                    ui.selectable_value(
                                                        &mut draft.theme,
                                                        option,
                                                        tr(option.label()),
                                                    );
                                                }
                                            });
                                        },
                                    );
                                    setting_row(
                                        ui,
                                        tr("Accent color"),
                                        tr("Highlight active tabs, buttons, and focus"),
                                        |ui| {
                                            ui.horizontal(|ui| {
                                                for option in Accent::ALL.into_iter().rev() {
                                                    let selected = draft.accent == option;
                                                    let swatch = accent_swatch(option);
                                                    let (rect, resp) = ui.allocate_exact_size(
                                                        vec2(24.0, 24.0),
                                                        Sense::click(),
                                                    );
                                                    let p = ui.painter();
                                                    p.circle_filled(rect.center(), 8.5, swatch);
                                                    if selected {
                                                        p.circle_stroke(
                                                            rect.center(),
                                                            11.0,
                                                            Stroke::new(2.0_f32, palette().ink),
                                                        );
                                                    }
                                                    if resp
                                                        .on_hover_text(tr(option.label()))
                                                        .on_hover_cursor(CursorIcon::PointingHand)
                                                        .clicked()
                                                    {
                                                        draft.accent = option;
                                                    }
                                                }
                                            });
                                        },
                                    );
                                    setting_slider(
                                        ui,
                                        tr("Interface zoom"),
                                        tr("Scale the entire UI from 75% to 175%"),
                                        Slider::new(&mut draft.zoom, 75..=175).suffix("%"),
                                    );
                                });
                                settings_card(ui, tr("Fonts"), |ui| {
                                    setting_row_sized(
                                        ui,
                                        tr("SQL editor font"),
                                        tr("Default: Sarasa Term SC (auto-fallback if not installed)"),
                                        235.0,
                                        |ui| {
                                            font_picker(ui, "font_editor", &mut draft.fonts.editor, true);
                                        },
                                    );
                                    setting_row_sized(
                                        ui,
                                        tr("CLI console font"),
                                        tr("Monospace font for the interactive MySQL console"),
                                        235.0,
                                        |ui| {
                                            font_picker(ui, "font_console", &mut draft.fonts.console, true);
                                        },
                                    );
                                    setting_row_sized(
                                        ui,
                                        tr("Query results font"),
                                        tr("Font used for query result grid cells and SQL errors"),
                                        235.0,
                                        |ui| {
                                            font_picker(ui, "font_results", &mut draft.fonts.results, true);
                                        },
                                    );
                                    setting_row_sized(
                                        ui,
                                        tr("Interface font"),
                                        tr("UI font for menus, sidebar, dialogs, and labels"),
                                        235.0,
                                        |ui| {
                                            font_picker(ui, "font_ui", &mut draft.fonts.ui, false);
                                        },
                                    );
                                    ui.add_space(4.0);
                                    ui.horizontal(|ui| {
                                        if button(
                                            ui,
                                            None,
                                            tr("Sync editor font to console & results"),
                                            ButtonKind::Outline,
                                        )
                                        .clicked()
                                        {
                                            draft.fonts.console = draft.fonts.editor.clone();
                                            draft.fonts.results = draft.fonts.editor.clone();
                                        }
                                    });
                                });
                                settings_card(ui, tr("Workspace & layout"), |ui| {
                                    setting_toggle(
                                        ui,
                                        tr("Show connections sidebar"),
                                        tr("Display the left database navigation tree"),
                                        &mut draft.sidebar,
                                    );
                                    setting_toggle(
                                        ui,
                                        tr("Show AI assistant panel"),
                                        tr("Display the collapsible AI SQL assistant on the right"),
                                        &mut draft.ai_panel,
                                    );
                                    setting_toggle(
                                        ui,
                                        tr("Show status bar"),
                                        tr("Show active session, cursor position, and selection stats"),
                                        &mut draft.status_bar,
                                    );
                                    setting_toggle(
                                        ui,
                                        tr("Restore previous tabs on startup"),
                                        tr("Reopen unsaved drafts and query tabs from last session"),
                                        &mut draft.restore_workspace,
                                    );
                                    setting_toggle(
                                        ui,
                                        tr("Confirm before closing unsaved tabs"),
                                        tr("Ask before discarding unsaved SQL edits"),
                                        &mut draft.confirm_close_dirty,
                                    );
                                });
                            }
                            SettingsPage::Editor => {
                                settings_card(ui, tr("Typography & indentation"), |ui| {
                                    setting_slider(
                                        ui,
                                        tr("Font size"),
                                        tr("Monospace font size in SQL editor"),
                                        Slider::new(&mut draft.editor.font_size, 10..=28)
                                            .suffix(" px"),
                                    );
                                    setting_row(
                                        ui,
                                        tr("Indent width"),
                                        tr("Number of spaces inserted by Tab and SQL Formatter"),
                                        |ui| {
                                            ui.horizontal(|ui| {
                                                for spaces in [8u8, 4, 2] {
                                                    ui.selectable_value(
                                                        &mut draft.editor.tab_size,
                                                        spaces,
                                                        format!("{spaces}"),
                                                    );
                                                }
                                            });
                                        },
                                    );
                                    setting_toggle(
                                        ui,
                                        tr("Show line numbers"),
                                        tr("Show line numbers and syntax markers in the left gutter"),
                                        &mut draft.editor.line_numbers,
                                    );
                                    setting_toggle(
                                        ui,
                                        tr("Soft wrap long lines"),
                                        tr("Wrap long SQL lines inside the editor viewport"),
                                        &mut draft.editor.wrap,
                                    );
                                });
                                settings_card(ui, tr("Autocomplete"), |ui| {
                                    setting_toggle(
                                        ui,
                                        tr("Show suggestions while typing"),
                                        tr("Autocomplete keywords, tables, columns, and aliases"),
                                        &mut draft.editor.completion,
                                    );
                                    setting_toggle(
                                        ui,
                                        tr("Uppercase keywords on autocomplete"),
                                        tr("Insert SQL keywords, built-ins, and snippets in UPPERCASE"),
                                        &mut draft.editor.completion_uppercase_keywords,
                                    );
                                    setting_row(
                                        ui,
                                        tr("Quote database objects with backticks"),
                                        tr("Control whether autocompleted schemas, tables, columns, and routines wrap in `...`"),
                                        |ui| {
                                            choice_control(
                                                ui,
                                                "completion_quote_identifiers",
                                                &mut draft.editor.completion_quote_identifiers,
                                                &IdentifierQuote::ALL,
                                                IdentifierQuote::label,
                                            );
                                        },
                                    );
                                    setting_toggle(
                                        ui,
                                        tr("Auto-insert parentheses for routines"),
                                        tr("Append () and place cursor inside when completing functions or procedures"),
                                        &mut draft.editor.completion_auto_parens,
                                    );
                                    setting_row(
                                        ui,
                                        tr("Minimum characters before popup"),
                                        tr("How many characters trigger suggestions automatically"),
                                        |ui| {
                                            ui.horizontal(|ui| {
                                                for n in [4u8, 3, 2, 1] {
                                                    ui.selectable_value(
                                                        &mut draft.editor.completion_min_chars,
                                                        n,
                                                        format!("{n}"),
                                                    );
                                                }
                                            });
                                        },
                                    );
                                });
                                settings_card(ui, tr("Editing & syntax"), |ui| {
                                    setting_toggle(
                                        ui,
                                        tr("Highlight SQL syntax"),
                                        tr("Colorize keywords, strings, comments, and identifiers"),
                                        &mut draft.editor.syntax_colors,
                                    );
                                    setting_toggle(
                                        ui,
                                        tr("Check SQL syntax while editing"),
                                        tr("Highlight local MySQL syntax errors as you type"),
                                        &mut draft.editor.syntax_check,
                                    );
                                    setting_toggle(
                                        ui,
                                        tr("Auto-close brackets and quotes"),
                                        tr("Automatically insert matching ), ', \", and ` while typing"),
                                        &mut draft.editor.auto_close_pairs,
                                    );
                                    setting_toggle(
                                        ui,
                                        tr("Highlight active line"),
                                        tr("Tint the background of the line containing the cursor"),
                                        &mut draft.editor.highlight_active_line,
                                    );
                                    setting_toggle(
                                        ui,
                                        tr("Highlight matching parentheses"),
                                        tr("Outline matching () pairs next to the cursor"),
                                        &mut draft.editor.highlight_matching_brackets,
                                    );
                                    setting_toggle(
                                        ui,
                                        tr("Highlight matching identifiers"),
                                        tr("Highlight other occurrences of the selected parameter, variable, or identifier"),
                                        &mut draft.editor.highlight_occurrences,
                                    );
                                    setting_toggle(
                                        ui,
                                        tr("Trim trailing whitespace on save"),
                                        tr("Strip trailing spaces and tabs from each line when saving SQL files"),
                                        &mut draft.editor.trim_trailing_whitespace_on_save,
                                    );
                                });
                            }
                            SettingsPage::Formatting => {
                                settings_card(ui, tr("Keywords & list layout"), |ui| {
                                    setting_row(
                                        ui,
                                        tr("Keyword casing"),
                                        tr("How SQL keywords and data types are cased on Ctrl+Shift+F"),
                                        |ui| {
                                            choice_control(
                                                ui,
                                                "fmt_keyword_case",
                                                &mut draft.editor.format.keyword_case,
                                                &KeywordCase::ALL,
                                                KeywordCase::label,
                                            );
                                        },
                                    );
                                    setting_row(
                                        ui,
                                        tr("Indent width"),
                                        tr("Spaces per indentation level used by SQL Formatter"),
                                        |ui| {
                                            ui.horizontal(|ui| {
                                                for spaces in [8u8, 4, 2] {
                                                    ui.selectable_value(
                                                        &mut draft.editor.tab_size,
                                                        spaces,
                                                        format!("{spaces}"),
                                                    );
                                                }
                                            });
                                        },
                                    );
                                    setting_row(
                                        ui,
                                        tr("SELECT / SET column layout"),
                                        tr("Choose whether column lists wrap onto indented lines or stay inline"),
                                        |ui| {
                                            choice_control(
                                                ui,
                                                "fmt_select_columns",
                                                &mut draft.editor.format.select_columns,
                                                &ListLayout::ALL,
                                                ListLayout::label,
                                            );
                                        },
                                    );
                                    setting_row(
                                        ui,
                                        tr("Comma placement"),
                                        tr("Place commas at the end or start of wrapped list lines"),
                                        |ui| {
                                            choice_control(
                                                ui,
                                                "fmt_comma_style",
                                                &mut draft.editor.format.comma_style,
                                                &CommaStyle::ALL,
                                                CommaStyle::label,
                                            );
                                        },
                                    );
                                });
                                settings_card(ui, tr("Clauses & expressions"), |ui| {
                                    setting_toggle(
                                        ui,
                                        tr("Line break before AND / OR"),
                                        tr("Put AND / OR conditions on indented lines (preserves BETWEEN ... AND)"),
                                        &mut draft.editor.format.break_and_or,
                                    );
                                    setting_toggle(
                                        ui,
                                        tr("Indent JOIN ON on a new line"),
                                        tr("Place JOIN ON conditions on an indented line beneath JOIN"),
                                        &mut draft.editor.format.indent_join_on,
                                    );
                                    setting_toggle(
                                        ui,
                                        tr("Wrap GROUP BY and ORDER BY columns"),
                                        tr("Place each GROUP BY / ORDER BY item on its own indented line"),
                                        &mut draft.editor.format.break_group_order,
                                    );
                                    setting_toggle(
                                        ui,
                                        tr("Format CASE WHEN expressions"),
                                        tr("Indent WHEN, ELSE, and END branches across multiple lines"),
                                        &mut draft.editor.format.format_case_expr,
                                    );
                                    setting_toggle(
                                        ui,
                                        tr("Indent CTEs and subqueries"),
                                        tr("Wrap and indent parenthesized SELECT subqueries and WITH clauses"),
                                        &mut draft.editor.format.indent_subqueries,
                                    );
                                    setting_toggle(
                                        ui,
                                        tr("Spaces around operators"),
                                        tr("Insert spaces around =, >=, !=, +, -, *, and /"),
                                        &mut draft.editor.format.space_around_operators,
                                    );
                                    setting_row(
                                        ui,
                                        tr("Blank lines between statements"),
                                        tr("Empty lines inserted after semicolons between queries"),
                                        |ui| {
                                            ui.horizontal(|ui| {
                                                for lines in [2u8, 1, 0] {
                                                    ui.selectable_value(
                                                        &mut draft.editor.format.blank_lines_between_statements,
                                                        lines,
                                                        format!("{lines}"),
                                                    );
                                                }
                                            });
                                        },
                                    );
                                });
                                settings_card(ui, tr("Live preview"), |ui| {
                                    const SAMPLE: &str = "select u.id, u.name, case when u.score>=90 then 'A' else 'B' end as grade from users u left join orders o on o.user_id=u.id and o.status='paid' where u.active=1 and u.created_at between '2026-01-01' and '2026-12-31' group by u.id, u.name order by u.id desc limit 20;";
                                    let preview = sql::format_range_with_config(
                                        SAMPLE,
                                        0..SAMPLE.len(),
                                        usize::from(draft.editor.tab_size),
                                        &draft.editor.format,
                                    )
                                    .unwrap_or_else(|_| SAMPLE.to_owned());
                                    let mut preview_ro = preview.as_str();
                                    frame(palette().canvas, 10, 8)
                                        .corner_radius(6)
                                        .stroke(Stroke::new(1.0_f32, palette().border))
                                        .show(ui, |ui| {
                                            ScrollArea::vertical()
                                                .id_salt("fmt_live_preview")
                                                .max_height(190.0)
                                                .show(ui, |ui| {
                                                    ui.add(
                                                        TextEdit::multiline(&mut preview_ro)
                                                            .font(FontId::monospace(12.5))
                                                            .frame(false)
                                                            .desired_width(ui.available_width()),
                                                    );
                                                });
                                        });
                                });
                            }
                            SettingsPage::Results => {
                                settings_card(ui, tr("Column header & display"), |ui| {
                                    setting_toggle(
                                        ui,
                                        tr("Show column data types"),
                                        tr("Display MySQL column types in result headers and sidebar"),
                                        &mut draft.results.show_column_types,
                                    );
                                    setting_toggle(
                                        ui,
                                        tr("Show column comments"),
                                        tr("Display table column comments in result headers and sidebar"),
                                        &mut draft.results.show_column_comments,
                                    );
                                    setting_row(
                                        ui,
                                        tr("NULL value display"),
                                        tr("How SQL NULL cells appear in result grids"),
                                        |ui| {
                                            choice_control(
                                                ui,
                                                "null_style",
                                                &mut draft.results.null_style,
                                                &NullStyle::ALL,
                                                NullStyle::label,
                                            );
                                        },
                                    );
                                    setting_toggle(
                                        ui,
                                        tr("Shade alternating rows"),
                                        tr("Apply subtle zebra striping to result rows"),
                                        &mut draft.results.stripes,
                                    );
                                    setting_toggle(
                                        ui,
                                        tr("Show vertical grid lines"),
                                        tr("Draw vertical dividers between columns"),
                                        &mut draft.results.column_lines,
                                    );
                                    setting_toggle(
                                        ui,
                                        tr("Include column names when copying cells"),
                                        tr("Prepend a header row on Ctrl+C in result grids"),
                                        &mut draft.results.copy_headers,
                                    );
                                });
                                settings_card(ui, tr("Sensitive data masking"), |ui| {
                                    setting_toggle(
                                        ui,
                                        tr("Mask sensitive columns in result grids"),
                                        tr("Automatically obscure matching column names (phone, email, password, token, id_card, etc.)"),
                                        &mut draft.masking.enabled,
                                    );
                                    setting_toggle(
                                        ui,
                                        tr("Apply on Production and read-only connections only"),
                                        tr("Leave Development / default connections unmasked while protecting Production and Read-only tabs"),
                                        &mut draft.masking.prod_and_readonly_only,
                                    );
                                    let mut csv = draft.masking.patterns.join(", ");
                                    setting_row_sized(
                                        ui,
                                        tr("Sensitive column keywords"),
                                        tr("Comma-separated case-insensitive substrings"),
                                        240.0,
                                        |ui| {
                                            if ui
                                                .add(
                                                    TextEdit::singleline(&mut csv)
                                                        .desired_width(236.0),
                                                )
                                                .changed()
                                            {
                                                draft.masking.patterns = csv
                                                    .split(',')
                                                    .map(|s| s.trim().to_owned())
                                                    .filter(|s| !s.is_empty())
                                                    .collect();
                                            }
                                        },
                                    );
                                });
                                settings_card(ui, tr("Pagination & limits"), |ui| {
                                    setting_row(
                                        ui,
                                        tr("Rows per page"),
                                        tr("Default page size for query results pagination"),
                                        |ui| {
                                            ui.add(
                                                DragValue::new(&mut draft.results.page_size)
                                                    .range(10..=5_000)
                                                    .speed(10),
                                            );
                                        },
                                    );
                                    setting_row(
                                        ui,
                                        tr("Data preview rows"),
                                        tr("Rows fetched per page in table Data preview"),
                                        |ui| {
                                            ui.add(
                                                DragValue::new(&mut draft.results.preview_rows)
                                                    .range(10..=5_000)
                                                    .speed(10),
                                            );
                                        },
                                    );
                                    setting_row(
                                        ui,
                                        tr("Maximum rows retained per result"),
                                        tr("Safety cap for unpaged scripts and SHOW outputs"),
                                        |ui| {
                                            ui.add(
                                                DragValue::new(&mut draft.results.query_rows)
                                                    .range(1..=50_000)
                                                    .speed(50),
                                            );
                                        },
                                    );
                                    setting_row(
                                        ui,
                                        tr("Query history entries (0 disables history)"),
                                        tr("Maximum recent SQL statements kept in history"),
                                        |ui| {
                                            ui.add(
                                                DragValue::new(&mut draft.history_limit)
                                                    .range(0..=500),
                                            );
                                        },
                                    );
                                    setting_toggle(
                                        ui,
                                        tr("Apply server-side row limit to SELECT queries"),
                                        tr("Paginate plain SELECT queries automatically to avoid OOM"),
                                        &mut draft.results.auto_limit,
                                    );
                                });
                                settings_card(ui, tr("Grid sizing"), |ui| {
                                    setting_slider(
                                        ui,
                                        tr("Default result pane height"),
                                        tr("Initial split ratio of the results pane"),
                                        Slider::new(&mut draft.results.default_height, 25..=75)
                                            .suffix("%"),
                                    );
                                    setting_slider(
                                        ui,
                                        tr("Result font size"),
                                        tr("Monospace font size inside result tables"),
                                        Slider::new(&mut draft.results.font_size, 10..=24)
                                            .suffix(" px"),
                                    );
                                    let minimum = 22.max(draft.results.font_size + 7);
                                    if draft.results.row_height < minimum {
                                        draft.results.row_height = minimum;
                                    }
                                    setting_slider(
                                        ui,
                                        tr("Result row height"),
                                        tr("Vertical height of each data row"),
                                        Slider::new(&mut draft.results.row_height, minimum..=48)
                                            .suffix(" px"),
                                    );
                                    setting_slider(
                                        ui,
                                        tr("Max auto-fit column width"),
                                        tr("Upper limit when automatically sizing result columns"),
                                        Slider::new(
                                            &mut draft.results.max_auto_column_width,
                                            140..=640,
                                        )
                                        .suffix(" px"),
                                    );
                                });
                            }
                            SettingsPage::Connections => {
                                settings_card(ui, tr("Connection defaults"), |ui| {
                                    setting_row(
                                        ui,
                                        tr("TLS for new connections"),
                                        tr("Default encryption verification mode"),
                                        |ui| {
                                            choice_control(
                                                ui,
                                                "default_tls",
                                                &mut draft.default_tls,
                                                &TlsMode::ALL,
                                                TlsMode::label,
                                            );
                                        },
                                    );
                                    setting_row(
                                        ui,
                                        tr("Query timeout"),
                                        tr("Maximum seconds to wait for MySQL query response"),
                                        |ui| {
                                            ui.add(
                                                DragValue::new(&mut draft.query_timeout_secs)
                                                    .range(5..=3600)
                                                    .suffix(" s"),
                                            );
                                        },
                                    );
                                    setting_row(
                                        ui,
                                        tr("Keepalive ping interval"),
                                        tr("Send periodic ping on idle connections (0 disables)"),
                                        |ui| {
                                            ui.add(
                                                DragValue::new(&mut draft.keepalive_secs)
                                                    .range(0..=600)
                                                    .suffix(" s"),
                                            );
                                        },
                                    );
                                    setting_toggle(
                                        ui,
                                        tr("Auto-reconnect idle connections"),
                                        tr("Automatically reconnect and notify if the server drops an idle session"),
                                        &mut draft.auto_reconnect,
                                    );
                                    setting_toggle(
                                        ui,
                                        tr("Show system schemas in the sidebar"),
                                        tr("Include information_schema, mysql, performance_schema, sys"),
                                        &mut draft.system_schemas,
                                    );
                                    if cfg!(windows) {
                                        setting_toggle(
                                            ui,
                                            tr("Remember passwords by default for new connections"),
                                            tr("Store credentials securely in Windows Credential Manager"),
                                            &mut draft.remember_password,
                                        );
                                    }
                                });
                                settings_card(ui, tr("Execution safety"), |ui| {
                                    setting_toggle(
                                        ui,
                                        tr("Confirm dangerous SQL statements"),
                                        tr("Prompt before DROP, TRUNCATE, or UPDATE/DELETE without WHERE"),
                                        &mut draft.confirm_dangerous_sql,
                                    );
                                    setting_toggle(
                                        ui,
                                        tr("Confirm all writes on Production connections"),
                                        tr("Require confirmation before any write on Production tagged servers"),
                                        &mut draft.confirm_production_writes,
                                    );
                                });
                            }
                            SettingsPage::Export => {
                                settings_card(ui, tr("Export preferences"), |ui| {
                                    setting_row(
                                        ui,
                                        tr("Default export format"),
                                        tr("Pre-selected format when opening Export results"),
                                        |ui| {
                                            choice_control(
                                                ui,
                                                "default_export",
                                                &mut draft.results.default_export,
                                                &db::ExportFormat::ALL,
                                                db::ExportFormat::label,
                                            );
                                        },
                                    );
                                    setting_toggle(
                                        ui,
                                        tr("Write a UTF-8 BOM for Excel"),
                                        tr("Helps Microsoft Excel detect Chinese characters in CSV"),
                                        &mut draft.results.csv_bom,
                                    );
                                    setting_toggle(
                                        ui,
                                        tr("Write SQL NULL as NULL text"),
                                        tr("Output literal NULL instead of empty cells in CSV / Excel"),
                                        &mut draft.results.csv_null_literal,
                                    );
                                });
                            }
                            SettingsPage::Ai => {
                                ai_draft.ensure_models(ctx, &draft.ai, false);
                                let fetched_catalog = ai_draft.current_catalog(&draft.ai).cloned();
                                let models_loading = ai_draft.models_rx.is_some();
                                let selected_model_id = match draft.ai.engine {
                                    AiEngine::DirectApi => draft.ai.model.clone(),
                                    AiEngine::LocalAgent => draft.ai.agent_model.clone(),
                                };
                                let selected_model_info = fetched_catalog
                                    .as_ref()
                                    .and_then(|c| c.find_model(&selected_model_id))
                                    .cloned();

                                settings_card(ui, tr("AI engine & connection"), |ui| {
                                    setting_row(
                                        ui,
                                        tr("Backend engine"),
                                        tr("Use direct LLM API or reuse a local CLI agent installed on this machine"),
                                        |ui| {
                                            choice_control(
                                                ui,
                                                "ai_engine_choice",
                                                &mut draft.ai.engine,
                                                &AiEngine::ALL,
                                                AiEngine::label,
                                            );
                                        },
                                    );
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(text(
                                            tr("Detected local agents:"),
                                            11.5,
                                            palette().muted,
                                        ));
                                        for agent in ai::detected_agents() {
                                            let found = agent.path.is_some();
                                            let badge = if found {
                                                msg!(
                                                    "{} · Ready",
                                                    "{} · 已检测到",
                                                    agent.kind.label()
                                                )
                                            } else {
                                                msg!(
                                                    "{} (not found)",
                                                    "{}（未检测到）",
                                                    agent.kind.label()
                                                )
                                            };
                                            let resp = pill(
                                                ui,
                                                &badge,
                                                if found {
                                                    palette().soft
                                                } else {
                                                    palette().surface
                                                },
                                                if found {
                                                    palette().accent
                                                } else {
                                                    palette().muted
                                                },
                                            );
                                            if let Some(p) = &agent.path {
                                                resp.on_hover_text(p.display().to_string());
                                            }
                                        }
                                        if button(
                                            ui,
                                            Some(Icon::Refresh),
                                            tr("Re-detect"),
                                            ButtonKind::Ghost,
                                        )
                                        .clicked()
                                        {
                                            ai::refresh_detected_agents_async(ctx.clone());
                                        }
                                    });
                                    ui.add_space(6.0);
                                    ui.horizontal_wrapped(|ui| {
                                        let testing = ai_draft.testing.is_some();
                                        if ui
                                            .add_enabled_ui(!testing, |ui| {
                                                button(
                                                    ui,
                                                    Some(Icon::Link),
                                                    tr("Test AI connection"),
                                                    ButtonKind::Outline,
                                                )
                                            })
                                            .inner
                                            .clicked()
                                        {
                                            ai_draft.test_feedback = None;
                                            ai_draft.testing = Some(ai::test_connection_async(
                                                ctx.clone(),
                                                draft.ai.clone(),
                                                ai_draft.api_key.clone(),
                                            ));
                                        }
                                        if testing {
                                            ui.spinner();
                                            ui.label(text(tr("Testing…"), 12.0, palette().muted));
                                        } else if let Some((msg_text, is_err)) =
                                            &ai_draft.test_feedback
                                        {
                                            ui.add(
                                                Label::new(text(
                                                    msg_text,
                                                    12.0,
                                                    if *is_err {
                                                        palette().error
                                                    } else {
                                                        palette().accent
                                                    },
                                                ))
                                                .wrap(),
                                            );
                                        }
                                    });
                                });

                                match draft.ai.engine {
                                    AiEngine::DirectApi => {
                                        settings_card(ui, tr("Direct LLM API"), |ui| {
                                            ui.label(text(
                                                tr("Quick provider presets"),
                                                12.0,
                                                palette().muted,
                                            ));
                                            ui.add_space(3.0);
                                            ui.horizontal_wrapped(|ui| {
                                                ui.spacing_mut().item_spacing = vec2(5.0, 5.0);
                                                for preset in ai::API_PRESETS {
                                                    let active = draft
                                                        .ai
                                                        .base_url
                                                        .trim_end_matches('/')
                                                        .eq_ignore_ascii_case(preset.base_url);
                                                    if pill(
                                                        ui,
                                                        preset.name,
                                                        if active {
                                                            palette().selection
                                                        } else {
                                                            palette().surface
                                                        },
                                                        if active {
                                                            palette().accent
                                                        } else {
                                                            palette().ink
                                                        },
                                                    )
                                                    .clicked()
                                                    {
                                                        draft.ai.protocol = preset.protocol;
                                                        draft.ai.base_url =
                                                            preset.base_url.to_owned();
                                                        draft.ai.model =
                                                            preset.default_model.to_owned();
                                                        ai_draft.clear_key_if_host_changed(
                                                            &draft.ai.base_url,
                                                        );
                                                    }
                                                }
                                            });
                                            ui.add_space(8.0);
                                            setting_row(
                                                ui,
                                                tr("API protocol"),
                                                tr("OpenAI Chat Completions or Anthropic Messages"),
                                                |ui| {
                                                    choice_control(
                                                        ui,
                                                        "ai_api_protocol",
                                                        &mut draft.ai.protocol,
                                                        &ApiProtocol::ALL,
                                                        ApiProtocol::label,
                                                    );
                                                },
                                            );
                                            setting_row_sized(
                                                ui,
                                                tr("Base URL"),
                                                tr("API endpoint root (e.g. https://api.deepseek.com/v1)"),
                                                240.0,
                                                |ui| {
                                                    if ui
                                                        .add(
                                                            TextEdit::singleline(
                                                                &mut draft.ai.base_url,
                                                            )
                                                            .desired_width(236.0)
                                                            .hint_text("https://api.openai.com/v1"),
                                                        )
                                                        .changed()
                                                    {
                                                        ai_draft.clear_key_if_host_changed(
                                                            &draft.ai.base_url,
                                                        );
                                                    }
                                                },
                                            );
                                            setting_row_sized(
                                                ui,
                                                tr("API Key"),
                                                tr("Stored encrypted in Windows Credential Manager (never plaintext)"),
                                                240.0,
                                                |ui| {
                                                    if button(
                                                        ui,
                                                        None,
                                                        if ai_draft.show_api_key {
                                                            tr("Hide")
                                                        } else {
                                                            tr("Show")
                                                        },
                                                        ButtonKind::Ghost,
                                                    )
                                                    .clicked()
                                                    {
                                                        ai_draft.show_api_key =
                                                            !ai_draft.show_api_key;
                                                    }
                                                    let edited = ui
                                                        .add(
                                                            TextEdit::singleline(
                                                                &mut ai_draft.api_key,
                                                            )
                                                            .password(!ai_draft.show_api_key)
                                                            .desired_width(184.0)
                                                            .hint_text(tr("Optional for local Ollama")),
                                                        )
                                                        .changed();
                                                    if edited {
                                                        ai_draft.api_key_dirty = true;
                                                    }
                                                },
                                            );
                                            render_settings_model_selector(
                                                ui,
                                                ctx,
                                                &mut draft.ai,
                                                ai_draft,
                                                fetched_catalog.as_ref(),
                                                selected_model_info.as_ref(),
                                                models_loading,
                                                false,
                                            );
                                            setting_slider(
                                                ui,
                                                tr("Temperature"),
                                                tr("Lower values produce more deterministic SQL (0.0 – 2.0)"),
                                                Slider::new(&mut draft.ai.temperature, 0.0..=2.0)
                                                    .step_by(0.05)
                                                    .fixed_decimals(2),
                                            );
                                        });
                                    }
                                    AiEngine::LocalAgent => {
                                        settings_card(ui, tr("Local CLI Agent"), |ui| {
                                            setting_row(
                                                ui,
                                                tr("CLI agent"),
                                                tr("Reuse your existing local agent login, quota, and tools"),
                                                |ui| {
                                                    choice_control(
                                                        ui,
                                                        "ai_local_agent_kind",
                                                        &mut draft.ai.agent_kind,
                                                        &LocalAgentKind::ALL,
                                                        LocalAgentKind::label,
                                                    );
                                                },
                                            );
                                            let resolved = ai::resolve_agent_binary_cached(
                                                draft.ai.agent_kind,
                                                &draft.ai.agent_custom_path,
                                                ctx,
                                            );
                                            setting_row_sized(
                                                ui,
                                                tr("Custom executable path"),
                                                &resolved.as_ref().map_or_else(
                                                    || tr("Leave blank for auto-detection").to_owned(),
                                                    |p| {
                                                        msg!(
                                                            "Resolved: {}",
                                                            "已解析：{}",
                                                            p.display()
                                                        )
                                                    },
                                                ),
                                                240.0,
                                                |ui| {
                                                    if button(
                                                        ui,
                                                        Some(Icon::Folder),
                                                        "",
                                                        ButtonKind::Outline,
                                                    )
                                                    .on_hover_text(tr("Browse executable"))
                                                    .clicked()
                                                        && let Some(path) = rfd::FileDialog::new()
                                                            .add_filter(
                                                                tr("Executables"),
                                                                &["exe", "cmd", "bat", "ps1"],
                                                            )
                                                            .pick_file()
                                                    {
                                                        draft.ai.agent_custom_path =
                                                            path.to_string_lossy().into_owned();
                                                    }
                                                    ui.add(
                                                        TextEdit::singleline(
                                                            &mut draft.ai.agent_custom_path,
                                                        )
                                                        .desired_width(198.0)
                                                        .hint_text(tr("Auto-detect")),
                                                    );
                                                },
                                            );
                                            render_settings_model_selector(
                                                ui,
                                                ctx,
                                                &mut draft.ai,
                                                ai_draft,
                                                fetched_catalog.as_ref(),
                                                selected_model_info.as_ref(),
                                                models_loading,
                                                true,
                                            );
                                            setting_row_sized(
                                                ui,
                                                tr("Extra CLI arguments"),
                                                tr("Optional whitespace-separated flags appended to the command"),
                                                240.0,
                                                |ui| {
                                                    ui.add(
                                                        TextEdit::singleline(
                                                            &mut draft.ai.agent_extra_args,
                                                        )
                                                        .desired_width(236.0)
                                                        .hint_text(tr("Optional")),
                                                    );
                                                },
                                            );
                                            setting_toggle(
                                                ui,
                                                tr("Allow agent to edit active .sql file"),
                                                tr("When enabled, edits written to the tab's backing .sql file hot-reload into the editor (Ctrl+Z supported)"),
                                                &mut draft.ai.agent_allow_file_edit,
                                            );
                                        });
                                    }
                                }

                                settings_card(ui, tr("Context & active file bridge"), |ui| {
                                    setting_toggle(
                                        ui,
                                        tr("Include current tab SQL & selection"),
                                        tr("Attach active editor SQL and selection automatically with each AI request"),
                                        &mut draft.ai.include_editor_sql,
                                    );
                                    setting_toggle(
                                        ui,
                                        tr("Include column comments in schema"),
                                        tr("Send MySQL column comments to improve business-term SQL generation"),
                                        &mut draft.ai.include_column_comments,
                                    );
                                    setting_slider(
                                        ui,
                                        tr("Max schema tables attached"),
                                        tr("Upper limit of tables included in prompt metadata (1 – 50)"),
                                        Slider::new(&mut draft.ai.max_schema_tables, 1..=50),
                                    );
                                    setting_toggle(
                                        ui,
                                        tr("Auto-save .sql file after applying AI SQL"),
                                        tr("Automatically save changes to disk when applying AI SQL on a saved file tab"),
                                        &mut draft.ai.auto_save_backing_file,
                                    );
                                    setting_toggle(
                                        ui,
                                        tr("Allow user-approved read-only SQL probes"),
                                        tr("Let AI propose read-only EXPLAIN / SHOW / sample SELECT queries (max 20 rows) that run only after your explicit click"),
                                        &mut draft.ai.allow_read_only_probe,
                                    );
                                    ui.add_space(4.0);
                                    ui.label(text(tr("Custom system prompt"), 13.0, palette().ink));
                                    ui.label(text(
                                        tr("Optional extra rules (e.g. naming conventions, MySQL 8 idioms, business prefixes)"),
                                        11.5,
                                        palette().muted,
                                    ));
                                    ui.add_space(4.0);
                                    ui.add(
                                        TextEdit::multiline(&mut draft.ai.system_prompt)
                                            .desired_rows(3)
                                            .desired_width(ui.available_width())
                                            .hint_text(tr("Optional")),
                                    );
                                    ui.add_space(6.0);
                                    let manifest = ai::active_context_path().display().to_string();
                                    ui.horizontal(|ui| {
                                        ui.label(text(
                                            tr("Active context manifest:"),
                                            11.5,
                                            palette().muted,
                                        ));
                                        ui.add(
                                            Label::new(
                                                text(&manifest, 11.5, palette().muted).monospace(),
                                            )
                                            .truncate(),
                                        )
                                        .on_hover_text(&manifest);
                                        if button(ui, Some(Icon::Copy), "", ButtonKind::Ghost)
                                            .on_hover_text(tr("Copy path"))
                                            .clicked()
                                        {
                                            ctx.copy_text(manifest);
                                        }
                                    });
                                });
                            }
                            SettingsPage::Updates => {
                                settings_card(ui, tr("Automatic updates"), |ui| {
                                    setting_toggle(
                                        ui,
                                        tr("Check for updates on startup"),
                                        tr("Quietly check GitHub Releases when Dockline SQL starts"),
                                        &mut draft.check_updates_on_startup,
                                    );
                                    setting_row_sized(
                                        ui,
                                        tr("Current version"),
                                        updater::REPO_URL,
                                        220.0,
                                        |ui| {
                                            if button(
                                                ui,
                                                Some(Icon::Download),
                                                tr("Check for updates…"),
                                                ButtonKind::Outline,
                                            )
                                            .clicked()
                                            {
                                                trigger_update_check = true;
                                            }
                                            ui.label(
                                                text(
                                                    format!("v{}", updater::CURRENT_VERSION),
                                                    12.5,
                                                    palette().ink,
                                                )
                                                .monospace(),
                                            );
                                        },
                                    );
                                });
                            }
                        });
                        });
                },
            );
        });

        if let Some(error) = error.as_ref() {
            ui.add_space(4.0);
            ui.label(text(error, 13.0, palette().error));
        }
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if button(ui, None, tr("Restore defaults"), ButtonKind::Ghost).clicked() {
                *draft = Preferences::default();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, None, tr("Save"), ButtonKind::Primary).clicked() {
                    Submit::Save
                } else if button(ui, None, tr("Cancel"), ButtonKind::Ghost).clicked() {
                    Submit::Dismiss
                } else {
                    Submit::None
                }
            })
            .inner
        })
        .inner
    });
    if trigger_update_check {
        app.start_update_check(ctx, true);
        return false;
    }
    if response.should_close() || matches!(response.inner, Submit::Dismiss) {
        return false;
    }
    if matches!(response.inner, Submit::Save) {
        if ai_draft.api_key_dirty
            && let Err(message) = ai::save_api_key(&mut draft.ai, &ai_draft.api_key)
        {
            *error = Some(msg!(
                "Could not save AI API key: {message}",
                "无法保存 AI API Key：{message}"
            ));
            return true;
        }
        match app.save_settings(ctx, draft.clone()) {
            Ok(()) => {
                if let Some(catalog) = ai_draft.current_catalog(&draft.ai).cloned() {
                    let key = ai::backend_cache_key(&draft.ai);
                    app.ai_panel.model_catalogs.insert(key, catalog);
                }
                app.notice(tr("Settings saved"), false);
                return false;
            }
            Err(message) => {
                *error = Some(msg!(
                    "Could not save settings: {message}",
                    "无法保存设置：{message}"
                ))
            }
        }
    }
    true
}

#[allow(clippy::too_many_arguments)]
fn render_settings_model_selector(
    ui: &mut Ui,
    ctx: &Context,
    ai_cfg: &mut AiSettings,
    ai_draft: &mut AiSettingsDraft,
    catalog: Option<&ai::ModelCatalog>,
    selected_info: Option<&ai::ModelInfo>,
    loading: bool,
    is_local_agent: bool,
) {
    let mut trigger_refresh = false;
    let subtitle = if let Some(c) = catalog {
        msg!(
            "Auto-fetched {} models from {}",
            "已自动获取 {} 个模型（来源：{}）",
            c.models.len(),
            c.source
        )
    } else if loading {
        tr("Fetching available models…").to_owned()
    } else if is_local_agent {
        tr("Auto-detect models from the local CLI agent, or type a custom model ID").to_owned()
    } else {
        tr("Auto-fetch models via GET /models, or type a custom model ID").to_owned()
    };

    let current_id = if is_local_agent {
        ai_cfg.agent_model.clone()
    } else {
        ai_cfg.model.clone()
    };
    let selected_label = if let Some(info) = selected_info {
        if current_id.trim().is_empty() {
            msg!("Default ({})", "默认 ({})", info.short_label())
        } else {
            info.short_label().to_owned()
        }
    } else if !current_id.trim().is_empty() {
        current_id.clone()
    } else if is_local_agent {
        catalog
            .and_then(|c| c.default_model.as_deref())
            .map_or_else(
                || tr("Use agent default").to_owned(),
                |d| msg!("Use agent default ({d})", "使用 Agent 默认 ({d})"),
            )
    } else {
        tr("Select model…").to_owned()
    };

    setting_row_sized(ui, tr("Model"), &subtitle, 240.0, |ui| {
        if loading {
            ui.spinner();
        } else if button(ui, Some(Icon::Refresh), "", ButtonKind::Outline)
            .on_hover_text(tr("Refresh model list"))
            .clicked()
        {
            trigger_refresh = true;
        }
        let target_field = if is_local_agent {
            &mut ai_cfg.agent_model
        } else {
            &mut ai_cfg.model
        };
        if let Some(c) = catalog
            && !c.models.is_empty()
        {
            let short_sel: String = if selected_label.chars().count() > 24 {
                format!("{}…", selected_label.chars().take(23).collect::<String>())
            } else {
                selected_label.clone()
            };
            ui.menu_button(text(short_sel, 12.5, palette().ink), |ui| {
                ui.set_min_width(290.0);
                ui.add(
                    TextEdit::singleline(&mut ai_draft.model_filter)
                        .desired_width(276.0)
                        .hint_text(tr("Filter models…")),
                );
                ui.separator();
                if is_local_agent {
                    let def_label = c.default_model.as_deref().map_or_else(
                        || tr("Use agent default").to_owned(),
                        |d| msg!("Use agent default ({d})", "使用 Agent 默认 ({d})"),
                    );
                    if ui
                        .selectable_label(target_field.trim().is_empty(), def_label)
                        .clicked()
                    {
                        target_field.clear();
                        ui.close();
                    }
                    ui.separator();
                }
                let needle = ai_draft.model_filter.trim().to_ascii_lowercase();
                ScrollArea::vertical()
                    .id_salt(("settings_model_list", is_local_agent))
                    .max_height(260.0)
                    .show(ui, |ui| {
                        for m in &c.models {
                            if !needle.is_empty()
                                && !m.id.to_ascii_lowercase().contains(&needle)
                                && !m.display_name.to_ascii_lowercase().contains(&needle)
                                && !m.provider.to_ascii_lowercase().contains(&needle)
                            {
                                continue;
                            }
                            let active = target_field.eq_ignore_ascii_case(&m.id);
                            let meta = m.metadata_line();
                            let title = if meta.is_empty() {
                                m.short_label().to_owned()
                            } else {
                                format!("{}  ·  {meta}", m.short_label())
                            };
                            let resp = ui.selectable_label(active, title);
                            let resp = if m.description.is_empty() {
                                resp.on_hover_text(&m.id)
                            } else {
                                resp.on_hover_text(format!("{}\n{}", m.id, m.description))
                            };
                            if resp.clicked() {
                                *target_field = m.id.clone();
                                ui.close();
                            }
                        }
                    });
            });
        } else {
            ui.add(
                TextEdit::singleline(target_field)
                    .desired_width(198.0)
                    .hint_text(if is_local_agent {
                        tr("Use agent default")
                    } else {
                        "gpt-4o-mini"
                    }),
            );
        }
    });

    if let Some(err) = &ai_draft.models_error {
        ui.horizontal_wrapped(|ui| {
            ui.label(text(
                msg!(
                    "Could not fetch models: {err}",
                    "未能自动获取模型列表：{err}"
                ),
                11.5,
                palette().warn,
            ));
        });
        ui.add_space(4.0);
    }

    if let Some(info) = selected_info {
        frame(palette().surface, 8, 6)
            .corner_radius(6)
            .stroke(Stroke::new(1.0_f32, palette().border))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(text(info.short_label(), 12.0, palette().ink).strong());
                    if info.id != info.display_name {
                        ui.label(text(&info.id, 11.0, palette().muted).monospace());
                    }
                });
                let meta = info.metadata_line();
                if !meta.is_empty() {
                    ui.label(text(meta, 11.5, palette().accent));
                }
                if !info.supported_efforts.is_empty() {
                    let tiers: Vec<&str> = info
                        .supported_efforts
                        .iter()
                        .map(|e| tr(e.short_label()))
                        .collect();
                    ui.label(text(
                        msg!(
                            "Supported thinking tiers: {}",
                            "支持的思考档位：{}",
                            tiers.join(" / ")
                        ),
                        11.0,
                        palette().muted,
                    ));
                }
                if !info.description.is_empty() && info.description != info.display_name {
                    ui.add(Label::new(text(&info.description, 11.0, palette().muted)).wrap());
                }
            });
        ui.add_space(6.0);
    }

    let effort_options = ai::effort_options_for(ai_cfg, selected_info);
    let default_hint = selected_info
        .and_then(|m| m.default_effort)
        .or_else(|| catalog.and_then(|c| c.default_effort));
    let effort_sub = if let Some(d) = default_hint {
        msg!(
            "Reasoning / thinking depth (model default: {})",
            "控制模型推理思考深度（当前默认：{}），也可在 AI 输入框下方快速切换",
            tr(d.short_label())
        )
    } else {
        tr("Control reasoning / thinking depth (also switchable below the AI input box)").to_owned()
    };
    setting_row(ui, tr("Thinking effort"), &effort_sub, |ui| {
        ComboBox::from_id_salt(("settings_ai_thinking_effort", is_local_agent))
            .width(160.0)
            .selected_text(tr(ai_cfg.thinking_effort.label()))
            .show_ui(ui, |ui| {
                for option in effort_options {
                    ui.selectable_value(&mut ai_cfg.thinking_effort, option, tr(option.label()));
                }
            });
    });

    if trigger_refresh {
        ai_draft.ensure_models(ctx, ai_cfg, true);
    }
}

fn about(ctx: &Context, app: &mut App) -> bool {
    let icon_tex = app.about_icon_texture(ctx);
    let mut open_update = false;
    let response = modal("about dockline sql").show(ctx, |ui| {
        ui.set_width(440.0);
        ui.vertical_centered(|ui| {
            ui.add(Image::new(&icon_tex).fit_to_exact_size(vec2(64.0, 64.0)));
            ui.add_space(8.0);
            ui.label(text("Dockline SQL", 22.0, palette().ink).strong());
            ui.add_space(2.0);
            pill(
                ui,
                &format!("v{}", updater::CURRENT_VERSION),
                palette().soft,
                palette().accent,
            );
            ui.add_space(8.0);
            ui.add(
                Label::new(text(
                    tr("Fast, native Windows desktop MySQL client built with Rust and egui. Designed for connection management, SQL authoring, object editing, paginated browsing, and streaming export."),
                    12.5,
                    palette().muted,
                ))
                .wrap(),
            );
        });
        ui.add_space(12.0);
        frame(palette().canvas, 14, 10)
            .corner_radius(8)
            .stroke(Stroke::new(1.0_f32, palette().border))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                Grid::new("about info grid")
                    .num_columns(2)
                    .spacing(vec2(18.0, 6.0))
                    .show(ui, |ui| {
                        ui.label(text(tr("Version"), 12.5, palette().muted));
                        ui.label(
                            text(updater::CURRENT_VERSION, 12.5, palette().ink).monospace(),
                        );
                        ui.end_row();
                        ui.label(text(tr("Technology"), 12.5, palette().muted));
                        ui.label(text("Rust · egui · MySQL", 12.5, palette().ink));
                        ui.end_row();
                        ui.label(text(tr("Repository"), 12.5, palette().muted));
                        ui.hyperlink_to(updater::REPO_URL, updater::REPO_URL);
                        ui.end_row();
                    });
            });
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            if button(ui, Some(Icon::Download), tr("Check for updates…"), ButtonKind::Outline)
                .clicked()
            {
                open_update = true;
            }
            if button(ui, Some(Icon::Copy), tr("Copy version info"), ButtonKind::Ghost).clicked() {
                ctx.copy_text(format!(
                    "Dockline SQL v{}\n{}",
                    updater::CURRENT_VERSION,
                    updater::REPO_URL
                ));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                button(ui, None, tr("Close"), ButtonKind::Primary).clicked()
            })
            .inner
        })
        .inner
    });
    if open_update {
        app.start_update_check(ctx, true);
        return false;
    }
    !(response.inner || response.should_close())
}

fn format_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.2} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

fn update_dialog(ctx: &Context, app: &mut App, state: &mut UpdateDialog) -> bool {
    match state {
        UpdateDialog::Checking(rx) => match rx.try_recv() {
            Ok(Ok(updater::CheckStatus::UpToDate { current })) => {
                app.available_update = None;
                *state = UpdateDialog::UpToDate { current };
            }
            Ok(Ok(updater::CheckStatus::Available(release))) => {
                app.available_update = Some(release.clone());
                *state = UpdateDialog::Available(release);
            }
            Ok(Err(err)) => {
                *state = UpdateDialog::Error(err);
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                *state = UpdateDialog::Error(tr("Update check stopped unexpectedly.").into());
            }
            Err(mpsc::TryRecvError::Empty) => {}
        },
        UpdateDialog::Downloading { release, job } => match job.done.try_recv() {
            Ok(Ok(path)) => {
                let rel = release.clone();
                *state = UpdateDialog::ReadyToInstall {
                    release: rel,
                    installer_path: path,
                };
            }
            Ok(Err(err)) => {
                *state = UpdateDialog::Error(err);
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                *state = UpdateDialog::Error(tr("Download ended unexpectedly.").into());
            }
            Err(mpsc::TryRecvError::Empty) => {}
        },
        _ => {}
    }

    enum ActionTaken {
        None,
        Close,
        Retry,
        StartDownload,
        CancelDownload,
        InstallNow(PathBuf),
    }

    let response = modal("check updates").show(ctx, |ui| {
        ui.set_width(480.0);
        ui.horizontal(|ui| {
            icon(ui, Icon::Download, 19.0, palette().accent);
            ui.label(text(tr("Software update"), 19.0, palette().ink).strong());
        });
        ui.add_space(8.0);

        let mut action = ActionTaken::None;
        match state {
            UpdateDialog::Checking(_) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(text(
                        tr("Checking GitHub Releases for the latest version…"),
                        13.0,
                        palette().muted,
                    ));
                });
                ui.add_space(12.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, None, tr("Cancel"), ButtonKind::Outline).clicked() {
                        action = ActionTaken::Close;
                    }
                });
            }
            UpdateDialog::UpToDate { current } => {
                frame(palette().soft, 14, 12)
                    .corner_radius(8)
                    .stroke(Stroke::new(1.0_f32, palette().border))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.label(
                            text(
                                msg!(
                                    "You are up to date (v{current})",
                                    "当前已是最新版本 (v{current})"
                                ),
                                14.0,
                                palette().accent,
                            )
                            .strong(),
                        );
                        ui.label(text(
                            tr("No newer release was found on GitHub."),
                            12.0,
                            palette().muted,
                        ));
                    });
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if button(ui, Some(Icon::Refresh), tr("Check again"), ButtonKind::Outline)
                        .clicked()
                    {
                        action = ActionTaken::Retry;
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if button(ui, None, tr("Close"), ButtonKind::Primary).clicked() {
                            action = ActionTaken::Close;
                        }
                    });
                });
            }
            UpdateDialog::Available(release) => {
                ui.horizontal(|ui| {
                    pill(
                        ui,
                        &format!("v{} -> {}", updater::CURRENT_VERSION, release.tag),
                        palette().soft,
                        palette().accent,
                    );
                    if let Some(sz) = release.installer_size {
                        ui.label(text(format_bytes(sz), 12.0, palette().muted));
                    }
                });
                ui.add_space(6.0);
                ui.label(text(&release.title, 14.0, palette().ink).strong());
                ui.add_space(4.0);
                let notes = if release.notes.trim().is_empty() {
                    tr("See the GitHub Release page for full changelog details.")
                } else {
                    release.notes.as_str()
                };
                frame(palette().canvas, 12, 10)
                    .corner_radius(6)
                    .stroke(Stroke::new(1.0_f32, palette().border))
                    .show(ui, |ui| {
                        ScrollArea::vertical().max_height(210.0).show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.add(Label::new(text(notes, 12.5, palette().ink)).wrap());
                        });
                    });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.hyperlink_to(tr("View on GitHub"), &release.html_url);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let has_installer = release.installer_url.is_some() && cfg!(windows);
                        if ui
                            .add_enabled_ui(has_installer, |ui| {
                                button(
                                    ui,
                                    Some(Icon::Download),
                                    tr("Download & update"),
                                    ButtonKind::Primary,
                                )
                            })
                            .inner
                            .clicked()
                        {
                            action = ActionTaken::StartDownload;
                        }
                        if button(ui, None, tr("Later"), ButtonKind::Ghost).clicked() {
                            action = ActionTaken::Close;
                        }
                    });
                });
            }
            UpdateDialog::Downloading { release, job } => {
                let dl = job.downloaded.load(Ordering::Relaxed);
                let tot = job.total.load(Ordering::Relaxed);
                let frac = if tot > 0 {
                    (dl as f32 / tot as f32).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                ui.label(text(
                    msg!(
                        "Downloading {}…",
                        "正在下载 {}…",
                        release
                            .installer_name
                            .as_deref()
                            .unwrap_or(&release.tag)
                    ),
                    13.5,
                    palette().ink,
                ));
                ui.add_space(6.0);
                ui.add(
                    ProgressBar::new(frac)
                        .show_percentage()
                        .animate(tot == 0),
                );
                ui.add_space(4.0);
                let progress_label = if tot > 0 {
                    format!("{} / {}", format_bytes(dl), format_bytes(tot))
                } else {
                    format_bytes(dl)
                };
                ui.label(text(progress_label, 12.0, palette().muted).monospace());
                ui.add_space(10.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, None, tr("Cancel download"), ButtonKind::Outline).clicked() {
                        action = ActionTaken::CancelDownload;
                    }
                });
            }
            UpdateDialog::ReadyToInstall {
                release,
                installer_path,
            } => {
                frame(palette().soft, 14, 12)
                    .corner_radius(8)
                    .stroke(Stroke::new(1.0_f32, palette().border))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.label(
                            text(
                                msg!(
                                    "{} is ready to install",
                                    "{} 已下载并校验完成",
                                    release.tag
                                ),
                                14.0,
                                palette().accent,
                            )
                            .strong(),
                        );
                        ui.label(text(
                            tr("Dockline SQL will save your workspace, apply the update silently, and relaunch automatically."),
                            12.0,
                            palette().muted,
                        ));
                    });
                ui.add_space(12.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(
                        ui,
                        Some(Icon::Download),
                        tr("Install & restart now"),
                        ButtonKind::Primary,
                    )
                    .clicked()
                    {
                        action = ActionTaken::InstallNow(installer_path.clone());
                    }
                    if button(ui, None, tr("Later"), ButtonKind::Ghost).clicked() {
                        action = ActionTaken::Close;
                    }
                });
            }
            UpdateDialog::Error(err) => {
                frame(palette().error_bg, 12, 10)
                    .corner_radius(6)
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.add(Label::new(text(err.as_str(), 12.5, palette().error)).wrap());
                    });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let releases_url = format!("{}/releases", updater::REPO_URL);
                    ui.hyperlink_to(tr("Open GitHub Releases"), releases_url);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if button(ui, None, tr("Close"), ButtonKind::Outline).clicked() {
                            action = ActionTaken::Close;
                        }
                        if button(ui, Some(Icon::Refresh), tr("Retry"), ButtonKind::Primary)
                            .clicked()
                        {
                            action = ActionTaken::Retry;
                        }
                    });
                });
            }
        }
        action
    });

    if response.should_close() {
        if let UpdateDialog::Downloading { job, .. } = state {
            job.cancel.store(true, Ordering::Relaxed);
        }
        return false;
    }

    match response.inner {
        ActionTaken::None => true,
        ActionTaken::Close => false,
        ActionTaken::Retry => {
            *state = UpdateDialog::Checking(updater::check_latest_async(ctx.clone()));
            true
        }
        ActionTaken::StartDownload => {
            if let UpdateDialog::Available(release) = state {
                let rel = release.clone();
                let job = updater::download_installer_async(ctx.clone(), rel.clone());
                *state = UpdateDialog::Downloading { release: rel, job };
            }
            true
        }
        ActionTaken::CancelDownload => {
            if let UpdateDialog::Downloading { job, .. } = state {
                job.cancel.store(true, Ordering::Relaxed);
            }
            false
        }
        ActionTaken::InstallNow(path) => {
            app.save_workspace_sync();
            match updater::launch_installer(&path) {
                Ok(()) => {
                    app.allow_exit = true;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                    false
                }
                Err(err) => {
                    *state = UpdateDialog::Error(err);
                    true
                }
            }
        }
    }
}

fn edit_schema(
    ctx: &Context,
    app: &mut App,
    state: &mut SchemaEditState,
    error: &mut Option<String>,
) -> bool {
    enum SchemaSubmit {
        None,
        Cancel,
        Apply,
        OpenInEditor,
    }
    let preview = state.generate_sql();
    let response = modal("edit schema").show(ctx, |ui| {
        ui.set_width(480.0);
        ui.horizontal(|ui| {
            icon(ui, Icon::Database, 19.0, palette().accent);
            ui.label(
                text(
                    msg!("Edit database · {}", "编辑数据库 · {}", state.schema),
                    18.0,
                    palette().ink,
                )
                .strong(),
            );
        });
        ui.add_space(8.0);
        Grid::new("edit schema grid")
            .num_columns(2)
            .spacing(vec2(16.0, 8.0))
            .show(ui, |ui| {
                ui.label(text(tr("Character set"), 13.0, palette().ink));
                ui.horizontal(|ui| {
                    ComboBox::from_id_salt("schema_charset_combo")
                        .width(140.0)
                        .selected_text(&state.charset)
                        .show_ui(ui, |ui| {
                            for cs in ["utf8mb4", "utf8mb3", "latin1", "gbk", "ascii"] {
                                if ui.selectable_label(state.charset == cs, cs).clicked() {
                                    state.charset = cs.into();
                                    state.collation = match cs {
                                        "utf8mb4" => "utf8mb4_0900_ai_ci".into(),
                                        "utf8mb3" => "utf8mb3_general_ci".into(),
                                        "latin1" => "latin1_swedish_ci".into(),
                                        "gbk" => "gbk_chinese_ci".into(),
                                        _ => "ascii_general_ci".into(),
                                    };
                                }
                            }
                        });
                    ui.add(TextEdit::singleline(&mut state.charset).desired_width(130.0));
                });
                ui.end_row();
                ui.label(text(tr("Collation"), 13.0, palette().ink));
                ui.horizontal(|ui| {
                    ComboBox::from_id_salt("schema_collation_combo")
                        .width(160.0)
                        .selected_text(&state.collation)
                        .show_ui(ui, |ui| {
                            for col in [
                                "utf8mb4_0900_ai_ci",
                                "utf8mb4_general_ci",
                                "utf8mb4_unicode_ci",
                                "utf8mb4_bin",
                                "utf8mb3_general_ci",
                                "latin1_swedish_ci",
                            ] {
                                ui.selectable_value(&mut state.collation, col.into(), col);
                            }
                        });
                    ui.add(TextEdit::singleline(&mut state.collation).desired_width(140.0));
                });
                ui.end_row();
            });
        ui.add_space(8.0);
        ui.label(text(tr("SQL preview"), 12.0, palette().muted));
        let mut preview_str = preview
            .as_deref()
            .unwrap_or(tr("-- No changes made yet"))
            .to_owned();
        ui.add(
            TextEdit::multiline(&mut preview_str)
                .font(TextStyle::Monospace)
                .desired_width(460.0)
                .desired_rows(3)
                .interactive(false),
        );
        if let Some(err) = error.as_ref() {
            ui.label(text(err, 12.5, palette().error));
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let mut action = SchemaSubmit::None;
            if ui
                .add_enabled_ui(preview.is_some(), |ui| {
                    button(
                        ui,
                        Some(Icon::Query),
                        tr("Open in SQL editor"),
                        ButtonKind::Outline,
                    )
                })
                .inner
                .clicked()
            {
                action = SchemaSubmit::OpenInEditor;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add_enabled_ui(preview.is_some(), |ui| {
                        button(ui, None, tr("Apply changes"), ButtonKind::Primary)
                    })
                    .inner
                    .clicked()
                {
                    action = SchemaSubmit::Apply;
                }
                if button(ui, None, tr("Cancel"), ButtonKind::Ghost).clicked() {
                    action = SchemaSubmit::Cancel;
                }
            });
            action
        })
        .inner
    });
    if response.should_close() || matches!(response.inner, SchemaSubmit::Cancel) {
        return false;
    }
    match response.inner {
        SchemaSubmit::None => true,
        SchemaSubmit::Cancel => false,
        SchemaSubmit::OpenInEditor => {
            if let Some(sql) = preview {
                app.new_query(sql, Some(state.profile_id.clone()), None);
            }
            false
        }
        SchemaSubmit::Apply => {
            if let Some(sql) = preview {
                let profile_id = state.profile_id.clone();
                let tab_id = app.active;
                app.run_sql(sql, profile_id, tab_id);
                false
            } else {
                *error = Some(tr("No changes to apply.").into());
                true
            }
        }
    }
}

fn edit_table(
    ctx: &Context,
    app: &mut App,
    state: &mut TableEditState,
    error: &mut Option<String>,
) -> bool {
    enum TableSubmit {
        None,
        Cancel,
        Apply,
        OpenInEditor,
    }
    let modal_w = (ctx.content_rect().width() - 64.0).clamp(640.0, 920.0);
    let body_h = (ctx.content_rect().height() - 220.0).clamp(240.0, 440.0);
    let generated = state.generate_sql();
    let has_sql = generated.as_ref().is_ok_and(|s| !s.is_empty());

    let response = modal("edit table structure").show(ctx, |ui| {
        ui.set_width(modal_w);
        ui.horizontal(|ui| {
            icon(ui, Icon::Table, 19.0, palette().accent);
            ui.label(
                text(
                    msg!(
                        "Edit table · {}.{}",
                        "编辑表结构 · {}.{}",
                        state.schema,
                        state.original.name
                    ),
                    18.0,
                    palette().ink,
                )
                .strong(),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                for (tab, label) in [
                    (TableEditTab::SqlPreview, tr("SQL preview")),
                    (TableEditTab::Options, tr("Table options")),
                    (TableEditTab::Indexes, tr("Indexes")),
                    (TableEditTab::Columns, tr("Columns")),
                ] {
                    ui.selectable_value(&mut state.active_tab, tab, label);
                }
            });
        });
        ui.add_space(4.0);
        ui.separator();
        ui.add_space(6.0);

        ScrollArea::vertical()
            .id_salt(("edit_table_body", state.active_tab as u8))
            .max_height(body_h)
            .auto_shrink([false, false])
            .show(ui, |ui| match state.active_tab {
                TableEditTab::Columns => {
                    ui.horizontal(|ui| {
                        if button(ui, Some(Icon::Plus), tr("Add column"), ButtonKind::Outline)
                            .clicked()
                        {
                            state.columns.push(ColumnDraft::new_empty());
                        }
                        ui.label(text(
                            tr("Edit columns inline, then preview or apply ALTER TABLE."),
                            12.0,
                            palette().muted,
                        ));
                    });
                    ui.add_space(6.0);
                    Grid::new("table_columns_editor")
                        .num_columns(7)
                        .striped(true)
                        .spacing(vec2(8.0, 5.0))
                        .show(ui, |ui| {
                            for heading in [
                                tr("Column"),
                                tr("Type"),
                                "NULL",
                                "DEFAULT",
                                "AI",
                                tr("Comment"),
                                "",
                            ] {
                                ui.label(text(heading, 11.5, palette().muted).strong());
                            }
                            ui.end_row();
                            let mut remove_idx = None;
                            for (idx, col) in state.columns.iter_mut().enumerate() {
                                ui.add_enabled_ui(!col.deleted, |ui| {
                                    ui.add(
                                        TextEdit::singleline(&mut col.name)
                                            .hint_text("column_name")
                                            .desired_width(135.0),
                                    );
                                    ui.add(
                                        TextEdit::singleline(&mut col.column_type)
                                            .hint_text("VARCHAR(255)")
                                            .desired_width(135.0),
                                    );
                                    ui.checkbox(&mut col.nullable, "");
                                    ui.horizontal(|ui| {
                                        ui.checkbox(&mut col.has_default, "");
                                        ui.add_enabled(
                                            col.has_default,
                                            TextEdit::singleline(&mut col.default_value)
                                                .hint_text("NULL / 0")
                                                .desired_width(92.0),
                                        );
                                    });
                                    ui.checkbox(&mut col.auto_increment, "");
                                    ui.add(
                                        TextEdit::singleline(&mut col.comment)
                                            .hint_text(tr("Optional"))
                                            .desired_width(160.0),
                                    );
                                });
                                if col.original_name.is_none() {
                                    if button(ui, Some(Icon::Close), "", ButtonKind::Ghost)
                                        .on_hover_text(tr("Remove"))
                                        .clicked()
                                    {
                                        remove_idx = Some(idx);
                                    }
                                } else {
                                    let label = if col.deleted {
                                        tr("Restore")
                                    } else {
                                        tr("Drop")
                                    };
                                    if button(ui, None, label, ButtonKind::Ghost).clicked() {
                                        col.deleted = !col.deleted;
                                    }
                                }
                                ui.end_row();
                            }
                            if let Some(i) = remove_idx {
                                state.columns.remove(i);
                            }
                        });
                }
                TableEditTab::Indexes => {
                    ui.horizontal(|ui| {
                        if button(ui, Some(Icon::Plus), tr("Add index"), ButtonKind::Outline)
                            .clicked()
                        {
                            state.indexes.push(IndexDraft::new_empty());
                        }
                        ui.label(text(
                            tr("Separate multi-column index fields with commas."),
                            12.0,
                            palette().muted,
                        ));
                    });
                    ui.add_space(6.0);
                    Grid::new("table_indexes_editor")
                        .num_columns(4)
                        .striped(true)
                        .spacing(vec2(10.0, 6.0))
                        .show(ui, |ui| {
                            for heading in [tr("Index name"), tr("Unique"), tr("Columns"), ""] {
                                ui.label(text(heading, 11.5, palette().muted).strong());
                            }
                            ui.end_row();
                            let mut remove_idx = None;
                            for (idx, item) in state.indexes.iter_mut().enumerate() {
                                let is_pk = item
                                    .original_name
                                    .as_deref()
                                    .is_some_and(|n| n.eq_ignore_ascii_case("PRIMARY"));
                                ui.add_enabled_ui(!item.deleted, |ui| {
                                    ui.add_enabled(
                                        !is_pk,
                                        TextEdit::singleline(&mut item.name)
                                            .hint_text("idx_name")
                                            .desired_width(180.0),
                                    );
                                    ui.add_enabled(
                                        !is_pk,
                                        Checkbox::without_text(&mut item.unique),
                                    );
                                    ui.add(
                                        TextEdit::singleline(&mut item.columns_csv)
                                            .hint_text("col_a, col_b")
                                            .desired_width(280.0),
                                    );
                                });
                                if item.original_name.is_none() {
                                    if button(ui, Some(Icon::Close), "", ButtonKind::Ghost)
                                        .clicked()
                                    {
                                        remove_idx = Some(idx);
                                    }
                                } else {
                                    let label = if item.deleted {
                                        tr("Restore")
                                    } else {
                                        tr("Drop")
                                    };
                                    if button(ui, None, label, ButtonKind::Ghost).clicked() {
                                        item.deleted = !item.deleted;
                                    }
                                }
                                ui.end_row();
                            }
                            if let Some(i) = remove_idx {
                                state.indexes.remove(i);
                            }
                        });
                }
                TableEditTab::Options => {
                    Grid::new("table_options_editor")
                        .num_columns(2)
                        .spacing(vec2(16.0, 8.0))
                        .show(ui, |ui| {
                            ui.label(text(tr("Table name"), 13.0, palette().ink));
                            ui.add(TextEdit::singleline(&mut state.name).desired_width(280.0));
                            ui.end_row();
                            ui.label(text(tr("Engine"), 13.0, palette().ink));
                            ui.horizontal(|ui| {
                                ComboBox::from_id_salt("table_engine_combo")
                                    .width(140.0)
                                    .selected_text(&state.engine)
                                    .show_ui(ui, |ui| {
                                        for eng in ["InnoDB", "MyISAM", "MEMORY", "ARCHIVE"] {
                                            ui.selectable_value(&mut state.engine, eng.into(), eng);
                                        }
                                    });
                                ui.add(
                                    TextEdit::singleline(&mut state.engine).desired_width(130.0),
                                );
                            });
                            ui.end_row();
                            ui.label(text(tr("Collation"), 13.0, palette().ink));
                            ui.add(TextEdit::singleline(&mut state.collation).desired_width(280.0));
                            ui.end_row();
                            ui.label(text(tr("Table comment"), 13.0, palette().ink));
                            ui.add(TextEdit::singleline(&mut state.comment).desired_width(360.0));
                            ui.end_row();
                        });
                }
                TableEditTab::SqlPreview => {
                    let mut preview = match &generated {
                        Ok(sql) if !sql.is_empty() => sql.clone(),
                        Ok(_) => tr("-- No changes made yet").to_owned(),
                        Err(e) => format!("-- {}", tr(e)),
                    };
                    ui.add(
                        TextEdit::multiline(&mut preview)
                            .font(TextStyle::Monospace)
                            .desired_width(modal_w - 20.0)
                            .desired_rows(12)
                            .interactive(false),
                    );
                }
            });

        if let Err(e) = &generated {
            ui.add_space(4.0);
            ui.label(text(tr(e), 12.5, palette().error));
        } else if let Some(err) = error.as_ref() {
            ui.add_space(4.0);
            ui.label(text(err, 12.5, palette().error));
        }
        ui.add_space(8.0);
        ui.separator();
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let mut action = TableSubmit::None;
            if ui
                .add_enabled_ui(has_sql, |ui| {
                    button(
                        ui,
                        Some(Icon::Query),
                        tr("Open in SQL editor"),
                        ButtonKind::Outline,
                    )
                })
                .inner
                .clicked()
            {
                action = TableSubmit::OpenInEditor;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add_enabled_ui(has_sql, |ui| {
                        button(ui, None, tr("Apply changes"), ButtonKind::Primary)
                    })
                    .inner
                    .clicked()
                {
                    action = TableSubmit::Apply;
                }
                if button(ui, None, tr("Cancel"), ButtonKind::Ghost).clicked() {
                    action = TableSubmit::Cancel;
                }
            });
            action
        })
        .inner
    });

    if response.should_close() || matches!(response.inner, TableSubmit::Cancel) {
        return false;
    }
    match response.inner {
        TableSubmit::None => true,
        TableSubmit::Cancel => false,
        TableSubmit::OpenInEditor => {
            if let Ok(sql) = generated
                && !sql.is_empty()
            {
                app.new_query(sql, Some(state.profile_id.clone()), None);
            }
            false
        }
        TableSubmit::Apply => match generated {
            Ok(sql) if !sql.is_empty() => {
                let profile_id = state.profile_id.clone();
                let schema = state.schema.clone();
                let table = state.original.name.clone();
                app.apply_table_ddl(profile_id, schema, table, sql);
                false
            }
            Ok(_) => {
                *error = Some(tr("No changes to apply.").into());
                true
            }
            Err(e) => {
                *error = Some(tr(e).into());
                true
            }
        },
    }
}

fn shortcuts(ctx: &Context) -> bool {
    let response = modal("keyboard shortcuts").show(ctx, |ui| {
        ui.set_width(430.0);
        ui.label(text(tr("Keyboard shortcuts"), 20.0, palette().ink).strong());
        Grid::new("shortcut list")
            .num_columns(2)
            .striped(true)
            .spacing(vec2(24.0, 5.0))
            .show(ui, |ui| {
                for (label, key) in [
                    (tr("New query"), "Ctrl+T"),
                    (tr("Switch tab"), "Ctrl+Tab / Ctrl+Shift+Tab"),
                    (tr("Quick open (tables, snippets, tabs)"), "Ctrl+P"),
                    (tr("Command palette"), "Ctrl+Shift+P"),
                    (tr("Open SQL"), "Ctrl+O"),
                    (tr("Save SQL"), "Ctrl+S"),
                    (tr("Run current statement"), "Ctrl+Enter"),
                    (tr("Run entire script"), "Ctrl+Shift+Enter"),
                    (tr("EXPLAIN statement"), "Ctrl+E"),
                    (tr("Format SQL"), "Ctrl+Shift+F"),
                    (tr("Convert to UPPERCASE"), "Ctrl+Shift+U"),
                    (tr("Convert to lowercase"), "Ctrl+Shift+L"),
                    (tr("Toggle line comment"), "Ctrl+/"),
                    (tr("Indent / outdent"), "Tab / Shift+Tab"),
                    (tr("Complete SQL"), "Ctrl+Space"),
                    (tr("AI generate SQL"), "Ctrl+K"),
                    (tr("Toggle AI assistant"), "Ctrl+Shift+A"),
                    (tr("Find / Replace"), "Ctrl+F / Ctrl+H"),
                    (tr("View object source"), tr("Ctrl+Click")),
                    (tr("Copy selection"), "Ctrl+C"),
                    (tr("Settings"), "Ctrl+,"),
                ] {
                    ui.label(label);
                    ui.label(text(key, 12.0, palette().muted).monospace());
                    ui.end_row();
                }
            });
        ui.add_space(6.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            button(ui, None, tr("Close"), ButtonKind::Outline).clicked()
        })
        .inner
    });
    !(response.inner || response.should_close())
}

fn connection(ctx: &Context, app: &mut App, form: &mut Connection) -> bool {
    form.poll();
    let existing = app.get_profile(&form.profile.id).is_some();
    let active = app.sessions.contains_key(&form.profile.id);
    let response = modal("connection form").show(ctx, |ui| {
        ui.set_width(460.0);
        ui.horizontal(|ui| {
            icon(ui, Icon::Database, 23.0, palette().accent);
            let title = if form.connect_only {
                tr("Connect to MySQL")
            } else if existing {
                tr("Edit connection")
            } else {
                tr("New MySQL connection")
            };
            ui.label(text(title, 23.0, palette().ink).strong());
        });
        ui.add_space(4.0);
        if active {
            ui.label(text(tr("Saved changes take effect on the next connection."), 13.0, palette().muted));
        }
        if form.connect_only {
            ui.label(text(
                format!(
                    "{} · {}@{}:{}",
                    form.profile.name, form.profile.user, form.profile.host, form.profile.port
                ),
                13.0,
                palette().muted,
            ));
            ui.add_space(7.0);
        }
        let changed = ui
            .add_enabled_ui(form.testing.is_none(), |ui| {
                let mut changed = false;
                Grid::new("connection fields")
                    .num_columns(2)
                    .spacing(vec2(18.0, 8.0))
                    .show(ui, |ui| {
                        if !form.connect_only {
                            changed |= field(
                                ui,
                                tr("Name"),
                                &mut form.profile.name,
                                tr("e.g. Local MySQL"),
                                false,
                            );
                            ui.end_row();
                            ui.label(text(tr("Group"), 13.0, palette().ink));
                            ui.horizontal(|ui| {
                                let existing_groups: Vec<String> = {
                                    let mut set = std::collections::BTreeSet::new();
                                    for p in &app.profiles {
                                        let g = p.group.trim();
                                        if !g.is_empty() {
                                            set.insert(g.to_owned());
                                        }
                                    }
                                    set.into_iter().collect()
                                };
                                let input_w = if existing_groups.is_empty() {
                                    316.0
                                } else {
                                    216.0
                                };
                                changed |= ui
                                    .add_sized(
                                        [input_w, 28.0],
                                        TextEdit::singleline(&mut form.profile.group)
                                            .hint_text(tr("Optional (e.g. Development, Production)")),
                                    )
                                    .changed();
                                if !existing_groups.is_empty() {
                                    ComboBox::from_id_salt("Connection group picker")
                                        .width(92.0)
                                        .selected_text(tr("Select…"))
                                        .show_ui(ui, |ui| {
                                            if ui.selectable_label(form.profile.group.trim().is_empty(), tr("Ungrouped")).clicked() {
                                                form.profile.group.clear();
                                                changed = true;
                                            }
                                            for g in &existing_groups {
                                                if ui
                                                    .selectable_label(form.profile.group == *g, g)
                                                    .clicked()
                                                {
                                                    form.profile.group = g.clone();
                                                    changed = true;
                                                }
                                            }
                                        });
                                }
                            });
                            ui.end_row();
                            changed |=
                                field(ui, tr("Host"), &mut form.profile.host, tr("Hostname or IP"), false);
                            ui.end_row();
                            changed |= field(ui, tr("Port"), &mut form.port, "3306", false);
                            ui.end_row();
                            changed |=
                                field(ui, tr("Username"), &mut form.profile.user, tr("MySQL user"), false);
                            ui.end_row();
                        }
                        let password_changed = field(ui, tr("Password"), &mut form.password, tr("Enter password"), true);
                        form.password_edited |= password_changed;
                        changed |= password_changed;
                        ui.end_row();
                        if cfg!(windows) {
                            ui.label("");
                            changed |= ui.checkbox(&mut form.remember, tr("Remember password"))
                                .on_hover_text(tr("Stored in Windows Credential Manager or encrypted for this Windows account.")).changed();
                            ui.end_row();
                        }
                        if !form.connect_only {
                            changed |= field(
                                ui,
                                tr("Default schema"),
                                &mut form.profile.database,
                                tr("Optional"),
                                false,
                            );
                            ui.end_row();
                            ui.label(text(tr("Note"), 13.0, palette().ink));
                            changed |= ui
                                .add_sized(
                                    [316.0, 48.0],
                                    TextEdit::multiline(&mut form.profile.note)
                                        .desired_rows(2)
                                        .hint_text(tr("Optional notes for this server (usage, owner, etc.)")),
                                )
                                .changed();
                            ui.end_row();
                            ui.label(text(tr("Environment"), 13.0, palette().ink));
                            ui.horizontal(|ui| {
                                ComboBox::from_id_salt("Connection environment")
                                    .width(145.0)
                                    .selected_text(tr(form.profile.environment.label()))
                                    .show_ui(ui, |ui| {
                                        for env in Environment::ALL {
                                            if ui
                                                .selectable_value(
                                                    &mut form.profile.environment,
                                                    env,
                                                    tr(env.label()),
                                                )
                                                .changed()
                                            {
                                                changed = true;
                                            }
                                        }
                                    });
                                changed |= ui
                                    .checkbox(&mut form.profile.read_only, tr("Read-only"))
                                    .on_hover_text(tr(
                                        "Block write statements (INSERT, UPDATE, DELETE, DDL) on this connection",
                                    ))
                                    .changed();
                            });
                            ui.end_row();
                            ui.label(text(tr("Encryption"), 13.0, palette().ink));
                            let mut tls_mode = form.profile.tls_mode();
                            ComboBox::from_id_salt("TLS mode")
                                .width(183.0)
                                .selected_text(tr(tls_mode.label()))
                                .show_ui(ui, |ui| {
                                    for mode in TlsMode::ALL {
                                        if ui
                                            .selectable_value(&mut tls_mode, mode, tr(mode.label()))
                                            .changed()
                                        {
                                            form.profile.set_tls_mode(mode);
                                            changed = true;
                                        }
                                    }
                                });
                            ui.end_row();
                            if tls_mode == TlsMode::Required {
                                ui.label("");
                                ui.label(text(
                                    tr("Encrypted connection with an unverified server certificate."),
                                    12.0,
                                    palette().muted,
                                ));
                                ui.end_row();
                            }
                            if tls_mode.verifies_certificate() {
                                ui.label(text(tr("CA certificate"), 13.0, palette().ink));
                                ui.horizontal(|ui| {
                                    if button(
                                        ui,
                                        Some(Icon::Open),
                                        tr("Choose PEM…"),
                                        ButtonKind::Outline,
                                    )
                                    .clicked()
                                        && let Some(path) = rfd::FileDialog::new()
                                            .add_filter(tr("Certificate"), &["pem", "crt", "cer"])
                                            .pick_file()
                                    {
                                        form.profile.ca_file = Some(path);
                                        changed = true;
                                    }
                                    if let Some(path) = &form.profile.ca_file {
                                        ui.add_sized(
                                            [130.0, 28.0],
                                            Label::new(text(
                                                path.file_name()
                                                    .unwrap_or_default()
                                                    .to_string_lossy(),
                                                12.0,
                                                palette().muted,
                                            ))
                                            .truncate(),
                                        )
                                        .on_hover_text(path.display().to_string());
                                        if button(ui, Some(Icon::Close), "", ButtonKind::Ghost)
                                            .on_hover_text(tr("Use built-in public CAs"))
                                            .clicked()
                                        {
                                            form.profile.ca_file = None;
                                            changed = true;
                                        }
                                    } else {
                                        ui.label(text(tr("Built-in public CAs"), 12.0, palette().muted));
                                    }
                                });
                                ui.end_row();
                            }
                            ui.label(text(tr("Timeout & keepalive"), 13.0, palette().ink));
                            ui.horizontal(|ui| {
                                changed |= ui
                                    .add_sized(
                                        [88.0, 26.0],
                                        TextEdit::singleline(&mut form.query_timeout)
                                            .hint_text(tr("Default (s)")),
                                    )
                                    .on_hover_text(tr(
                                        "Per-connection max_execution_time in seconds. Leave blank for global default, 0 for no limit.",
                                    ))
                                    .changed();
                                ui.label(text(tr("Ping"), 12.0, palette().muted));
                                changed |= ui
                                    .add(
                                        DragValue::new(&mut form.profile.keepalive_secs)
                                            .range(0..=600)
                                            .suffix("s"),
                                    )
                                    .on_hover_text(tr("Keepalive ping interval in seconds (0 disables)"))
                                    .changed();
                                changed |= ui
                                    .checkbox(&mut form.profile.auto_reconnect, tr("Auto-reconnect"))
                                    .changed();
                            });
                            ui.end_row();
                            ui.label(text(tr("SSH tunnel"), 13.0, palette().ink));
                            let mut ssh_enabled = form.profile.ssh.as_ref().is_some_and(|s| s.enabled);
                            if ui
                                .checkbox(&mut ssh_enabled, tr("Connect via SSH tunnel (OpenSSH)"))
                                .changed()
                            {
                                if ssh_enabled {
                                    let cfg = form.profile.ssh.get_or_insert_with(SshConfig::default);
                                    cfg.enabled = true;
                                } else if let Some(cfg) = &mut form.profile.ssh {
                                    cfg.enabled = false;
                                }
                                changed = true;
                            }
                            ui.end_row();
                            if ssh_enabled
                                && let Some(ssh) = &mut form.profile.ssh
                            {
                                changed |= field(
                                    ui,
                                    tr("SSH host"),
                                    &mut ssh.host,
                                    tr("Bastion hostname or IP"),
                                    false,
                                );
                                ui.end_row();
                                changed |= field(ui, tr("SSH port"), &mut form.ssh_port, "22", false);
                                ui.end_row();
                                changed |= field(
                                    ui,
                                    tr("SSH user"),
                                    &mut ssh.user,
                                    tr("SSH username"),
                                    false,
                                );
                                ui.end_row();
                                changed |= field(
                                    ui,
                                    tr("ProxyJump (-J)"),
                                    &mut ssh.proxy_jump,
                                    tr("Optional: user@bastion1,user@bastion2:2222"),
                                    false,
                                );
                                ui.end_row();
                                let ssh_pw_changed = field(
                                    ui,
                                    tr("SSH password / passphrase"),
                                    &mut form.ssh_password,
                                    tr("Optional (uses OpenSSH SSH_ASKPASS)"),
                                    true,
                                );
                                form.ssh_password_edited |= ssh_pw_changed;
                                changed |= ssh_pw_changed;
                                ui.end_row();
                                ui.label(text(tr("Private key"), 13.0, palette().ink));
                                ui.horizontal(|ui| {
                                    if button(
                                        ui,
                                        Some(Icon::Open),
                                        tr("Choose key…"),
                                        ButtonKind::Outline,
                                    )
                                    .clicked()
                                        && let Some(path) = rfd::FileDialog::new().pick_file()
                                    {
                                        ssh.identity_file = Some(path);
                                        changed = true;
                                    }
                                    if let Some(path) = &ssh.identity_file {
                                        ui.add_sized(
                                            [130.0, 24.0],
                                            Label::new(text(
                                                path.file_name()
                                                    .unwrap_or_default()
                                                    .to_string_lossy(),
                                                12.0,
                                                palette().muted,
                                            ))
                                            .truncate(),
                                        )
                                        .on_hover_text(path.display().to_string());
                                        if button(ui, Some(Icon::Close), "", ButtonKind::Ghost)
                                            .on_hover_text(tr("Use ssh-agent / default key"))
                                            .clicked()
                                        {
                                            ssh.identity_file = None;
                                            changed = true;
                                        }
                                    } else {
                                        ui.label(text(
                                            tr("ssh-agent / default key"),
                                            12.0,
                                            palette().muted,
                                        ));
                                    }
                                });
                                ui.end_row();
                            }
                        }
                    });
                changed
            })
            .inner;
        if changed {
            form.feedback = None;
        }
        if form.saved_password_unavailable && !form.password_edited {
            ui.label(text(tr("Windows could not read the saved password. Enter it again to reconnect."), 12.0, palette().error));
        }
        ui.add_space(6.0);
        if let Some((message, error)) = &form.feedback {
            frame(
                if *error {
                    palette().error_bg
                } else {
                    palette().soft
                },
                10,
                6,
            )
            .corner_radius(5)
            .show(ui, |ui| {
                ui.set_max_width(425.0);
                ui.add(
                    Label::new(text(
                        message.as_str(),
                        13.0,
                        if *error { palette().error } else { palette().accent },
                    ))
                    .wrap(),
                );
            });
            ui.add_space(6.0);
        }
        ui.horizontal(|ui| {
            let mut submit = Submit::None;
            if form.testing.is_some() {
                ui.spinner();
                ui.label(text(tr("Testing…"), 13.0, palette().muted));
            } else if button(ui, Some(Icon::Link), tr("Test connection"), ButtonKind::Outline).clicked()
            {
                submit = Submit::Test;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled_ui(form.testing.is_none(), |ui| {
                    if active {
                        if button(ui, None, tr("Save changes"), ButtonKind::Primary).clicked() {
                            submit = Submit::Save;
                        }
                    } else {
                        let label = if form.connect_only { tr("Connect") } else { tr("Save & connect") };
                        if button(ui, None, label, ButtonKind::Primary).clicked() {
                            submit = Submit::Connect;
                        }
                        if !form.connect_only && button(ui, None, tr("Save"), ButtonKind::Outline).clicked() {
                            submit = Submit::Save;
                        }
                    }
                });
                if button(ui, None, tr("Cancel"), ButtonKind::Ghost).clicked() {
                    submit = Submit::Dismiss;
                }
            });
            submit
        })
        .inner
    });
    if matches!(response.inner, Submit::Dismiss) || response.should_close() {
        app.pending_after_connect.remove(&form.profile.id);
        return false;
    }
    if matches!(response.inner, Submit::None) {
        return true;
    }
    match form.validated() {
        Err(error) => form.feedback = Some((error, true)),
        Ok(_)
            if form.saved_password_unavailable
                && !form.password_edited
                && !matches!(response.inner, Submit::Save) =>
        {
            form.feedback = Some((tr("Enter the password to continue.").into(), true));
        }
        Ok(profile) => match response.inner {
            Submit::Test => form.test(ctx, profile),
            Submit::Connect | Submit::Save => {
                let saved = if form.connect_only
                    && !form.remember
                    && profile.credential_id.is_none()
                {
                    Ok(profile)
                } else {
                    let password = (form.password_edited || profile.credential_id.is_none())
                        .then_some(form.password.as_str());
                    let ssh_secret = (form.ssh_password_edited
                        || profile
                            .ssh
                            .as_ref()
                            .is_some_and(|s| s.enabled && s.ssh_credential_id.is_none()))
                    .then_some(form.ssh_password.as_str());
                    app.save_profile_with_ssh_secret(profile, password, ssh_secret, form.remember)
                };
                match saved {
                    Ok(profile) => {
                        if matches!(response.inner, Submit::Connect) {
                            let ssh_sec = (!form.ssh_password.is_empty())
                                .then(|| std::mem::take(&mut form.ssh_password));
                            app.connect_with_ssh_secret(
                                ctx,
                                profile,
                                std::mem::take(&mut form.password),
                                ssh_sec,
                            );
                        } else {
                            let saved = if profile.credential_id.is_some() {
                                tr("Connection and password saved")
                            } else {
                                tr("Connection saved")
                            };
                            app.notice(format!("{saved} · {}", profile.name), false);
                        }
                        return false;
                    }
                    Err(error) => {
                        form.feedback = Some((
                            msg!(
                                "Could not save connection: {error}",
                                "无法保存连接：{error}"
                            ),
                            true,
                        ))
                    }
                }
            }
            _ => {}
        },
    }
    true
}

fn field(ui: &mut Ui, label: &str, value: &mut String, hint: &str, password: bool) -> bool {
    let label = ui.label(text(label, 13.0, palette().ink));
    ui.add(
        TextEdit::singleline(value)
            .hint_text(hint)
            .password(password)
            .desired_width(310.0),
    )
    .labelled_by(label.id)
    .changed()
}

enum Choice {
    Pending,
    Yes,
    No,
}

fn confirm(ctx: &Context, title: &str, description: &str, verb: &str) -> Choice {
    let response = modal("confirmation").show(ctx, |ui| {
        ui.set_width(400.0);
        ui.label(text(title, 22.0, palette().ink).strong());
        ui.label(text(description, 14.0, palette().muted));
        ui.add_space(8.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if button(ui, None, verb, ButtonKind::Primary).clicked() {
                Choice::Yes
            } else if button(ui, None, tr("Cancel"), ButtonKind::Outline).clicked() {
                Choice::No
            } else {
                Choice::Pending
            }
        })
        .inner
    });
    if response.should_close() {
        Choice::No
    } else {
        response.inner
    }
}

fn profile_transfer_dialog(
    ctx: &Context,
    app: &mut App,
    feedback: &mut Option<(String, bool)>,
) -> bool {
    let mut close = false;
    let resp = modal("connection import export").show(ctx, |ui| {
        ui.set_width(500.0);
        ui.horizontal(|ui| {
            icon(ui, Icon::Import, 19.0, palette().accent);
            ui.label(
                text(tr("Import / Export Saved Connections"), 18.0, palette().ink).strong(),
            );
        });
        ui.add_space(6.0);
        ui.add(
            Label::new(text(
                tr("Import connections from Dockline JSON, DBeaver (data-sources.json), MySQL Workbench (connections.xml), or Navicat (.ncx). Exported JSON never includes passwords or credential IDs."),
                12.5,
                palette().muted,
            ))
            .wrap(),
        );
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            if button(
                ui,
                Some(Icon::Import),
                tr("Import connections…"),
                ButtonKind::Primary,
            )
            .clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter(
                        tr("Connection files"),
                        &["json", "xml", "ncx"],
                    )
                    .pick_file()
            {
                match profiles::import_profiles_from_file(&path) {
                    Ok(imported) => {
                        let count = imported.len();
                        let mut merged = app.profiles.clone();
                        for mut p in imported {
                            if merged.iter().any(|e| e.id == p.id) {
                                p.id = profiles::new_id();
                            }
                            merged.push(p);
                        }
                        match app.persist(merged) {
                            Ok(()) => {
                                *feedback = Some((
                                    msg!(
                                        "Imported {count} connections (re-enter passwords on first connect).",
                                        "已导入 {count} 个连接（首次连接时需输入密码）。"
                                    ),
                                    false,
                                ));
                            }
                            Err(err) => *feedback = Some((err, true)),
                        }
                    }
                    Err(err) => *feedback = Some((err, true)),
                }
            }

            if ui
                .add_enabled_ui(!app.profiles.is_empty(), |ui| {
                    button(
                        ui,
                        Some(Icon::Export),
                        tr("Export redacted JSON…"),
                        ButtonKind::Outline,
                    )
                })
                .inner
                .clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("JSON", &["json"])
                    .set_file_name("dockline-connections.json")
                    .save_file()
            {
                match profiles::export_profiles_redacted(&app.profiles)
                    .and_then(|json| std::fs::write(&path, json).map_err(|e| e.to_string()))
                {
                    Ok(()) => {
                        *feedback = Some((
                            msg!(
                                "Exported {} connections (without passwords) to {}",
                                "已导出 {} 个脱敏连接至 {}",
                                app.profiles.len(),
                                path.display()
                            ),
                            false,
                        ));
                    }
                    Err(err) => *feedback = Some((err, true)),
                }
            }
        });
        if let Some((msg_text, is_err)) = feedback {
            ui.add_space(8.0);
            frame(
                if *is_err {
                    palette().error_bg
                } else {
                    palette().soft
                },
                10,
                6,
            )
            .corner_radius(6)
            .show(ui, |ui| {
                ui.add(
                    Label::new(text(
                        msg_text.as_str(),
                        12.0,
                        if *is_err {
                            palette().error
                        } else {
                            palette().accent
                        },
                    ))
                    .wrap(),
                );
            });
        }
        ui.add_space(10.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if button(ui, None, tr("Close"), ButtonKind::Outline).clicked() {
                close = true;
            }
        });
    });
    !(close || resp.should_close())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::Action;

    fn collect_text_positions(shape: &Shape, out: &mut Vec<(String, Pos2)>) {
        match shape {
            Shape::Text(t) => out.push((t.galley.text().to_owned(), t.pos)),
            Shape::Vec(list) => {
                for item in list {
                    collect_text_positions(item, out);
                }
            }
            _ => {}
        }
    }

    fn collect_filled_rects(shape: &Shape, out: &mut Vec<(Rect, Color32)>) {
        match shape {
            Shape::Rect(r) if r.fill != Color32::TRANSPARENT => out.push((r.rect, r.fill)),
            Shape::Vec(list) => {
                for item in list {
                    collect_filled_rects(item, out);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn settings_dialog_stacks_navigation_vertically_and_paints_visible_slider() {
        let ctx = Context::default();
        let mut app = App::new(&ctx);
        super::super::locale::set(Language::English);
        super::super::style::apply(&ctx, ThemeSetting::Light, Accent::Teal);
        app.action(&ctx, Action::Settings);

        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 800.0));
        let mut run = |time: f64| {
            ctx.run(
                RawInput {
                    screen_rect: Some(screen),
                    time: Some(time),
                    ..Default::default()
                },
                |ctx| {
                    super::super::locale::set(Language::English);
                    show(ctx, &mut app);
                },
            )
        };
        let _ = run(0.0);
        let output = run(1.0);

        let mut texts = Vec::new();
        let mut rects = Vec::new();
        for clipped in &output.shapes {
            collect_text_positions(&clipped.shape, &mut texts);
            collect_filled_rects(&clipped.shape, &mut rects);
        }

        // Find each nav label in the left column (the leftmost occurrence of "Appearance" is the nav item).
        let mut nav_positions = Vec::new();
        for option in SettingsPage::ALL {
            let label = option.label();
            let pos = texts
                .iter()
                .filter(|(t, _)| t == label)
                .map(|(_, p)| *p)
                .min_by(|a, b| a.x.total_cmp(&b.x))
                .unwrap_or_else(|| panic!("missing nav item {label}"));
            nav_positions.push((label, pos));
        }
        let base_x = nav_positions[0].1.x;
        for (i, (label, pos)) in nav_positions.iter().enumerate() {
            assert!(
                (pos.x - base_x).abs() < 2.0,
                "nav item {label} shifted horizontally: x={} vs {base_x}",
                pos.x
            );
            if i > 0 {
                let prev = nav_positions[i - 1].1.y;
                assert!(
                    pos.y > prev + 28.0,
                    "nav item {label} overlaps previous row: y={} vs {prev}",
                    pos.y
                );
            }
        }

        // Verify slider rail is wide and visible against the canvas card fill.
        let has_slider_rail = rects.iter().any(|(r, fill)| {
            *fill == palette().nav_line && r.width() >= 120.0 && r.height() <= 10.0
        });
        assert!(has_slider_rail, "expected visible horizontal slider rail");

        // Verify modal container did not blow past its configured 760px inner width (+52px margins).
        let modal_rect = rects
            .iter()
            .filter(|(r, fill)| {
                *fill == palette().surface && r.width() > 600.0 && r.height() > 300.0
            })
            .map(|(r, _)| *r)
            .max_by(|a, b| a.width().total_cmp(&b.width()))
            .expect("expected settings modal surface rect");
        assert!(
            modal_rect.width() <= 830.0,
            "settings modal overflowed expected width: {}",
            modal_rect.width()
        );
    }
}
