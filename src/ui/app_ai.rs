use super::locale::{msg, tr};
use super::{App, Content, Dialog, Load, Tab, ai_panel, editor, encode_sql_file};
use crate::{ai, db, preferences::AiEngine, profiles};
use eframe::egui::*;
use std::{
    collections::{HashMap, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    path::PathBuf,
    sync::{atomic::Ordering, mpsc},
    time::{Duration, Instant},
};

impl App {
    pub(super) fn build_tab_snapshot(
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
            let active_schema = query
                .schema
                .clone()
                .or_else(|| session.and_then(|s| s.default_schema.clone()));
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

    pub(super) fn sync_active_tab_context(&mut self, ctx: &Context) {
        if cfg!(test) || !self.settings.ai_panel {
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
        let active_schema = query
            .schema
            .as_deref()
            .or_else(|| session.and_then(|s| s.default_schema.as_deref()));
        let (cursor_line, cursor_col) = editor::cursor(ctx, tab.id, &query.sql);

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
            self.ai_panel.pending_sync_sig = None;
            return;
        }
        let now = Instant::now();
        let debounce = Duration::from_millis(500);
        match self.ai_panel.pending_sync_sig {
            Some((pending, since)) if pending == sig => {
                if now.saturating_duration_since(since) < debounce {
                    ctx.request_repaint_after(
                        debounce.saturating_sub(now.saturating_duration_since(since)),
                    );
                    return;
                }
            }
            _ => {
                self.ai_panel.pending_sync_sig = Some((sig, now));
                ctx.request_repaint_after(debounce);
                return;
            }
        }
        self.ai_panel.pending_sync_sig = None;
        self.ai_panel.last_sync_sig = sig;

        let (backing_file, is_draft) = match &query.path {
            Some(p) => (p.clone(), false),
            None => (ai::draft_path(tab.id), true),
        };
        let connection_name = tab
            .profile
            .as_deref()
            .and_then(|pid| self.get_profile(pid))
            .map(|p| p.name.clone());
        let mysql_version = session
            .and_then(|s| s.info.as_ref())
            .map(|info| info.version.clone());
        let snapshot = ai::TabContextSnapshot {
            tab_id: tab.id,
            tab_title: tab.name.clone(),
            backing_file,
            is_draft,
            connection_name,
            mysql_version,
            active_schema: active_schema.map(str::to_owned),
            cursor_line,
            cursor_col,
            full_sql: query.sql.clone(),
            selection: String::new(),
            last_error: None,
            schema_summary: String::new(),
        };
        ai::sync_tab_backing_file_async(snapshot);
    }

    pub(super) fn cancel_ai_request(&mut self) {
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

    pub(super) fn accept_ai_remote_consent(
        &mut self,
        ctx: &Context,
        tab_id: Option<u64>,
        prompt: String,
        inline_mode: bool,
    ) {
        let mut draft = self.settings.clone();
        draft.ai.remote_consent_accepted = true;
        if let Err(err) = self.save_settings(ctx, draft) {
            self.notice(
                msg!("Could not save settings: {err}", "无法保存设置：{err}"),
                true,
            );
            self.settings.ai.remote_consent_accepted = true;
        }
        self.start_ai_request(ctx, tab_id, prompt, inline_mode);
    }

    pub(super) fn start_ai_request(
        &mut self,
        ctx: &Context,
        tab_id: Option<u64>,
        prompt: String,
        inline_mode: bool,
    ) {
        if self.settings.ai.engine == AiEngine::DirectApi
            && ai::is_remote_api_url(&self.settings.ai.base_url)
            && !self.settings.ai.remote_consent_accepted
        {
            let endpoint_host = ai::url_host(&self.settings.ai.base_url)
                .unwrap_or_else(|| self.settings.ai.base_url.clone());
            self.dialog = Some(Dialog::AiRemoteConsent {
                endpoint_host,
                pending_tab: tab_id,
                pending_prompt: prompt,
                pending_inline: inline_mode,
            });
            return;
        }
        self.cancel_ai_request();
        let snapshot = self.build_tab_snapshot(ctx, tab_id, &prompt);
        let before_sql = snapshot.full_sql.clone();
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
                trace: Vec::new(),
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
            before_sql,
            inline_mode,
            started_at: Instant::now(),
            status: tr("Connecting…").to_owned(),
            trace: Vec::new(),
            streaming_text: String::new(),
            rx,
            cancel,
        });
    }

    pub(super) fn ensure_ai_models(&mut self, ctx: &Context, force: bool) {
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
            let is_local = !ai::is_remote_api_url(base);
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

    pub(super) fn poll_ai(&mut self, ctx: &Context) {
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

        // Poll active read-only database probe if one was approved by the user
        let mut probe_done: Option<(String, Option<u64>, Result<String, db::Failure>)> = None;
        if let Some(rx) = &self.ai_panel.probe_rx {
            match rx.try_recv() {
                Ok(res) => {
                    let sql = self.ai_panel.probe_sql.take().unwrap_or_default();
                    let tab = self.ai_panel.probe_tab.take();
                    self.ai_panel.probe_rx = None;
                    probe_done = Some((sql, tab, res));
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.ai_panel.probe_rx = None;
                    self.ai_panel.probe_sql = None;
                    self.ai_panel.probe_tab = None;
                    self.ai_panel.error =
                        Some(tr("Read-only database probe ended unexpectedly.").into());
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some((sql, tab, res)) = probe_done {
            match res {
                Ok(output) => {
                    let follow_up = format!(
                        "[Read-only probe executed]\n```sql\n{sql}\n```\n[Result]\n```\n{output}\n```\nPlease continue based on this live MySQL output."
                    );
                    self.start_ai_request(ctx, tab, follow_up, false);
                }
                Err(err) => {
                    let msg_err = err.display_text();
                    self.ai_panel.error = Some(msg!(
                        "Read-only probe failed: {msg_err}",
                        "只读探测执行失败：{msg_err}"
                    ));
                }
            }
        }

        let mut finished: Option<ai::AiEvent> = None;
        let mut inline_delta: Option<(u64, String)> = None;
        if let Some(job) = &mut self.ai_panel.active_job {
            loop {
                match job.rx.try_recv() {
                    Ok(ai::AiEvent::Status(status)) => {
                        job.status = status;
                    }
                    Ok(ai::AiEvent::ThinkingDelta(delta)) => {
                        job.status = tr("Thinking…").to_owned();
                        if let Some(ai::TraceItem::Thinking {
                            text,
                            summary: None,
                        }) = job.trace.last_mut()
                        {
                            text.push_str(&delta);
                        } else {
                            job.trace.push(ai::TraceItem::Thinking {
                                text: delta,
                                summary: None,
                            });
                        }
                    }
                    Ok(ai::AiEvent::ThinkingSummary(summary)) => {
                        job.status = tr("Thinking…").to_owned();
                        job.trace.push(ai::TraceItem::Thinking {
                            text: String::new(),
                            summary: Some(summary),
                        });
                    }
                    Ok(ai::AiEvent::ToolStart { id, name, input }) => {
                        job.status = msg!("Running {name}…", "正在调用 {name}…");
                        if !job.streaming_text.trim().is_empty() {
                            let note = std::mem::take(&mut job.streaming_text);
                            job.trace.push(ai::TraceItem::Note(note));
                        }
                        if let Some(ai::TraceItem::ToolCall {
                            name: existing_name,
                            input: existing_input,
                            status,
                            ..
                        }) = job.trace.iter_mut().rev().find(|item| {
                            matches!(item, ai::TraceItem::ToolCall { id: tid, .. } if tid == &id)
                        }) {
                            if !name.is_empty() {
                                *existing_name = name;
                            }
                            if !input.is_empty() {
                                *existing_input = input;
                            }
                            *status = ai::ToolStatus::Running;
                        } else {
                            job.trace.push(ai::TraceItem::ToolCall {
                                id,
                                name,
                                input,
                                output: String::new(),
                                status: ai::ToolStatus::Running,
                                duration_ms: None,
                            });
                        }
                    }
                    Ok(ai::AiEvent::ToolEnd {
                        id,
                        name,
                        output,
                        failed,
                        duration_ms,
                    }) => {
                        job.status = tr("Thinking…").to_owned();
                        let new_status = if failed {
                            ai::ToolStatus::Failed
                        } else {
                            ai::ToolStatus::Done
                        };
                        if let Some(ai::TraceItem::ToolCall {
                            output: existing_out,
                            status,
                            duration_ms: existing_dur,
                            ..
                        }) = job.trace.iter_mut().rev().find(|item| {
                            matches!(item, ai::TraceItem::ToolCall { id: tid, .. } if tid == &id)
                        }) {
                            if !output.is_empty() {
                                *existing_out = output;
                            }
                            *status = new_status;
                            if duration_ms.is_some() {
                                *existing_dur = duration_ms;
                            }
                        } else {
                            job.trace.push(ai::TraceItem::ToolCall {
                                id,
                                name,
                                input: String::new(),
                                output,
                                status: new_status,
                                duration_ms,
                            });
                        }
                    }
                    Ok(ai::AiEvent::Delta(chunk)) => {
                        job.status = tr("Generating…").to_owned();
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
                mut full_text,
                updated_file_content,
            } => {
                let mut applied_file: Option<PathBuf> = None;
                let auto_save = self.settings.ai.auto_save_backing_file;
                if let Some(new_sql) = &updated_file_content {
                    let mut conflict = false;
                    let mut save_err: Option<String> = None;
                    let mut saved_to_disk = false;
                    if let Some(Tab {
                        content: Content::Query(query),
                        ..
                    }) = self.tabs.iter_mut().find(|t| t.id == job.tab_id)
                    {
                        if query.sql == job.before_sql {
                            editor::apply_ai_sql(
                                ctx,
                                job.tab_id,
                                query,
                                new_sql,
                                editor::AiApplyMode::ReplaceAll,
                            );
                            if auto_save && let Some(path) = query.path.clone() {
                                let encoded =
                                    encode_sql_file(&query.sql, query.crlf, query.has_bom);
                                match profiles::write_atomic(&path, &encoded) {
                                    Ok(()) => {
                                        query.dirty = false;
                                        saved_to_disk = true;
                                    }
                                    Err(err) => save_err = Some(err.to_string()),
                                }
                            }
                            applied_file = Some(job.backing_file.clone());
                        } else {
                            conflict = true;
                        }
                    }
                    if conflict {
                        if !full_text.is_empty() {
                            full_text.push_str("\n\n");
                        }
                        full_text.push_str(&format!(
                            "{}\n```sql\n{}\n```",
                            tr("Tab was edited while AI was running; agent changes were not auto-applied to avoid overwriting your edits:"),
                            new_sql.trim()
                        ));
                        self.notice(
                            tr("Tab changed while AI was running; review the proposed SQL in the AI panel."),
                            true,
                        );
                    } else if let Some(err) = save_err {
                        self.notice(
                            msg!(
                                "Applied AI edits to tab, but auto-save failed: {err}",
                                "已将 AI 修改应用到标签页，但自动保存失败：{err}"
                            ),
                            true,
                        );
                    } else if applied_file.is_some() {
                        self.workspace_dirty = true;
                        if saved_to_disk {
                            self.notice(tr("AI updated and saved the SQL file."), false);
                        } else {
                            self.notice(
                                tr("AI updated the tab buffer (save with Ctrl+S to write to disk)."),
                                false,
                            );
                        }
                    }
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
                    let mut trace = job.trace;
                    for item in &mut trace {
                        if let ai::TraceItem::ToolCall { status, .. } = item
                            && *status == ai::ToolStatus::Running
                        {
                            *status = ai::ToolStatus::Done;
                        }
                    }
                    let has_probe = !ai::extract_probe_blocks(&full_text).is_empty();
                    self.ai_panel.messages.push(ai::ChatMessage {
                        role: ai::ChatRole::Assistant,
                        text: full_text,
                        trace,
                        updated_file: applied_file,
                    });
                    if has_probe {
                        self.notice(
                            tr("AI proposed a read-only database probe. Review and click Approve in the AI panel."),
                            false,
                        );
                    }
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
            _ => {}
        }
    }

    pub(super) fn apply_ai_sql(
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
                let encoded = encode_sql_file(&query.sql, query.crlf, query.has_bom);
                match profiles::write_atomic(&path, &encoded) {
                    Ok(()) => {
                        query.dirty = false;
                        saved_notice = Some(path);
                    }
                    Err(e) => save_err = Some(e.to_string()),
                }
            }
            self.active = tab_id;
            self.workspace_dirty = true;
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

    pub(super) fn run_ai_sql(&mut self, tab_id: u64, sql: String) {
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

    pub(super) fn approve_ai_probe(&mut self, sql: String) {
        let target_tab = self.ai_panel.target_tab_id(self);
        let (profile_id, schema) = target_tab
            .and_then(|id| self.tabs.iter().find(|t| t.id == id))
            .map(|t| {
                let s = match &t.content {
                    Content::Query(q) => q.schema.clone(),
                    _ => None,
                };
                (t.profile.clone(), s)
            })
            .unwrap_or_else(|| (self.preferred.clone(), None));
        let Some(profile_id) = profile_id else {
            self.ai_panel.error =
                Some(tr("Select an online MySQL connection to run this probe.").into());
            return;
        };
        let Some(session) = self.sessions.get(&profile_id).filter(|s| s.info.is_some()) else {
            self.ai_panel.error =
                Some(tr("Connect to MySQL before running a read-only probe.").into());
            return;
        };
        let effective_schema = schema.or_else(|| session.default_schema.clone());
        match session
            .workers
            .run_read_only_probe_async(sql.clone(), effective_schema)
        {
            Ok(rx) => {
                self.ai_panel.error = None;
                self.ai_panel.probe_sql = Some(sql);
                self.ai_panel.probe_tab = target_tab;
                self.ai_panel.probe_rx = Some(rx);
            }
            Err(err) => {
                self.ai_panel.error = Some(err);
            }
        }
    }

    pub(super) fn start_nl_where_filter(&mut self, ctx: &Context, tab_id: u64, prompt: String) {
        let (profile_id, object) = match self.tabs.iter().find(|t| t.id == tab_id) {
            Some(Tab {
                profile: Some(pid),
                content: Content::Object(insp),
                ..
            }) => (pid.clone(), insp.object.clone()),
            _ => return,
        };
        let cols_summary = self
            .sessions
            .get(&profile_id)
            .and_then(|s| s.columns.get(&(object.schema.clone(), object.name.clone())))
            .and_then(|load| match load {
                Load::Ready(cols) => Some(
                    cols.iter()
                        .map(|c| {
                            if c.comment.is_empty() {
                                format!("`{}` {}", c.name, c.column_type)
                            } else {
                                format!("`{}` {} -- {}", c.name, c.column_type, c.comment)
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(", "),
                ),
                _ => None,
            })
            .unwrap_or_default();
        let snapshot = ai::TabContextSnapshot {
            tab_id,
            tab_title: object.name.clone(),
            backing_file: ai::draft_path(tab_id),
            is_draft: true,
            connection_name: self.get_profile(&profile_id).map(|p| p.name.clone()),
            mysql_version: self
                .sessions
                .get(&profile_id)
                .and_then(|s| s.info.as_ref())
                .map(|i| i.version.clone()),
            active_schema: Some(object.schema.clone()),
            cursor_line: 1,
            cursor_col: 1,
            full_sql: String::new(),
            selection: String::new(),
            last_error: None,
            schema_summary: format!(
                "Table `{}`.`{}` columns: {cols_summary}",
                object.schema, object.name
            ),
        };
        let full_prompt = format!(
            "Convert this filter description into a MySQL WHERE condition ONLY (do NOT include the word WHERE, SELECT, or semicolon) for table `{}`.`{}`:\n{}",
            object.schema, object.name, prompt
        );
        let api_key = ai::load_api_key(&self.settings.ai);
        let (rx, _cancel) = ai::start_request(
            ctx.clone(),
            self.settings.ai.clone(),
            api_key,
            snapshot,
            Vec::new(),
            full_prompt,
            true,
        );
        if let Some(Tab {
            content: Content::Object(insp),
            ..
        }) = self.tabs.iter_mut().find(|t| t.id == tab_id)
        {
            insp.nl_filter_rx = Some(rx);
            insp.nl_filter_error = None;
        }
    }
}
