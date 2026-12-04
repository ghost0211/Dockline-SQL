use super::locale::{msg, tr};
use super::{
    App, Content, Dialog, Load, PendingExecution, Tab, request_objects, suggestions, table_editor,
    workspace,
};
use crate::{db, updater};
use std::sync::mpsc;

impl App {
    pub(super) fn process_events(&mut self) {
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
        if let Some(rx) = &self.offline_export_rx {
            match rx.try_recv() {
                Ok(Ok((rows, path))) => {
                    self.offline_export_rx = None;
                    self.notice(
                        msg!(
                            "Exported {rows} rows to {}",
                            "已导出 {rows} 行到 {}",
                            path.display()
                        ),
                        false,
                    );
                }
                Ok(Err(error)) => {
                    self.offline_export_rx = None;
                    self.notice(
                        msg!("Could not export results: {error}", "无法导出结果：{error}"),
                        true,
                    );
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.offline_export_rx = None;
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
        let mut ready_pending: Vec<(String, PendingExecution)> = Vec::new();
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
                        self.new_query_titled(
                            Some(title),
                            ddl,
                            Some(id.clone()),
                            Some(object.schema.clone()),
                            None,
                        );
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
                    let notice_text = if info.tls_tunnel_downgraded {
                        msg!(
                            "Connected to {name} · MySQL {version} (SSH tunnel: TLS verified CA only; hostname check skipped for 127.0.0.1)",
                            "已连接 {name} · MySQL {version}（SSH 隧道下仅校验 TLS CA 证书链，已跳过 127.0.0.1 主机名校验）"
                        )
                    } else {
                        msg!(
                            "Connected to {name} · MySQL {version}",
                            "已连接 {name} · MySQL {version}"
                        )
                    };
                    self.notice = Some((notice_text, false));
                    session.info = Some(info);
                    session.search.query.clear();
                    if let Some(tab) = self.tabs.iter_mut().find(|t| {
                        t.id == self.active
                            && t.profile.is_none()
                            && matches!(t.content, Content::Query(_))
                    }) {
                        tab.profile = Some(id.clone());
                    }
                    if let Some(pending) = self.pending_after_connect.remove(&id) {
                        ready_pending.push((id.clone(), pending));
                    }
                }
                db::Event::Connected(Err(error)) => {
                    self.sessions.remove(&id);
                    self.pending_after_connect.remove(&id);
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
                    session.in_transaction = false;
                    self.notice(
                        msg!(
                            "Reconnected to {name} · session variables and temporary tables were reset",
                            "已自动重连 {name} · 会话变量与临时表已重置"
                        ),
                        false,
                    );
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
                db::Event::SearchObjects { query, result } => {
                    if session.search.query == query {
                        session.search.loading = false;
                        match result {
                            Ok(objects) => {
                                session.search.results = objects;
                                session.search.error = None;
                            }
                            Err(error) => {
                                session.search.error = Some(error.display_text());
                            }
                        }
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
                        if kind == db::Inspection::Data {
                            inspector.edits.clear();
                        }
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
                db::Event::TableMaintenance {
                    schema,
                    table,
                    op,
                    result,
                } => match result {
                    Ok(grid) => {
                        let sql = op.build_sql(&schema, &table);
                        let title = format!("{} · {schema}.{table}", tr(op.label()));
                        self.notice(
                            msg!(
                                "{} completed for `{schema}`.`{table}`",
                                "已完成 `{schema}`.`{table}` 的 {}",
                                op.keyword()
                            ),
                            false,
                        );
                        self.dialog = Some(Dialog::MaintenanceResult { title, sql, grid });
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
                db::Event::SchemaChanged {
                    schema,
                    notify,
                    result: Ok(()),
                } => {
                    session.default_schema = Some(schema.clone());
                    if notify {
                        self.notice(
                            msg!("Active schema · {schema}", "当前数据库 · {schema}"),
                            false,
                        );
                    }
                }
                db::Event::SchemaChanged {
                    schema,
                    result: Err(error),
                    ..
                } => {
                    let disconnect = error.disconnected;
                    let fallback = session.default_schema.clone();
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
                    } else {
                        for tab in &mut self.tabs {
                            if tab.profile.as_deref() == Some(id.as_str())
                                && let Content::Query(query) = &mut tab.content
                                && query.schema.as_deref() == Some(schema.as_str())
                            {
                                query.schema = fallback.clone();
                            }
                        }
                    }
                }
                db::Event::Executed { tab, mut report } => {
                    session.running = None;
                    session.no_backslash_escapes = report.no_backslash_escapes;
                    if let Some(tx) = report.in_transaction {
                        session.in_transaction = tx;
                    }
                    let error = report.failure.is_some();
                    let disconnect = report
                        .failure
                        .as_ref()
                        .is_some_and(|error| error.disconnected);
                    if let Some(sql) = self.last_sql.remove(&id) {
                        if !error {
                            if let Some(schema) = crate::sql::completion::last_use(&sql) {
                                session.default_schema = Some(schema.clone());
                                if let Some(Tab {
                                    content: Content::Query(query),
                                    ..
                                }) = self.tabs.iter_mut().find(|t| t.id == tab)
                                {
                                    query.schema = Some(schema);
                                }
                            }
                            if report.in_transaction.is_none()
                                && let Some(tx) = crate::sql::transaction_change(&sql)
                            {
                                session.in_transaction = tx;
                            }
                        }
                        let schema = self
                            .tabs
                            .iter()
                            .find_map(|entry| match &entry.content {
                                Content::Query(q) if entry.id == tab => q.schema.clone(),
                                _ => None,
                            })
                            .or_else(|| {
                                self.sessions
                                    .get(&id)
                                    .and_then(|s| s.default_schema.clone())
                            });
                        self.record_history(id.clone(), name.clone(), schema, sql, &report);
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
        for (pid, pending) in ready_pending {
            self.execute_pending_after_connect(pid, pending);
        }

        // Poll dedicated per-tab MySQL sessions independently so long queries never block shared tabs
        let mut dedicated_events: Vec<(u64, String, db::Event)> = Vec::new();
        for tab in &mut self.tabs {
            if let Content::Query(q) = &mut tab.content
                && let Some(ded) = &q.dedicated
            {
                let pid = tab.profile.clone().unwrap_or_default();
                while let Ok(ev) = ded.events.try_recv() {
                    dedicated_events.push((tab.id, pid.clone(), ev));
                }
            }
        }
        for (tab_id, profile_id, ev) in dedicated_events {
            let conn_name = self
                .get_profile(&profile_id)
                .map_or_else(|| profile_id.clone(), |p| p.name.clone());
            match ev {
                db::Event::Connected(Ok(info)) => {
                    if let Some(Tab {
                        content: Content::Query(q),
                        ..
                    }) = self.tabs.iter_mut().find(|t| t.id == tab_id)
                        && let Some(ded) = &mut q.dedicated
                    {
                        ded.info = Some(info.clone());
                    }
                    self.notice(
                        msg!(
                            "Dedicated session ready · #{} · {conn_name}",
                            "独立会话已就绪 · #{} · {conn_name}",
                            info.id
                        ),
                        false,
                    );
                }
                db::Event::Connected(Err(err)) => {
                    if let Some(Tab {
                        content: Content::Query(q),
                        ..
                    }) = self.tabs.iter_mut().find(|t| t.id == tab_id)
                    {
                        q.dedicated = None;
                    }
                    self.notice(
                        msg!(
                            "Dedicated session failed: {}",
                            "独立会话连接失败：{}",
                            err.message
                        ),
                        true,
                    );
                }
                db::Event::Reconnected(info) => {
                    if let Some(Tab {
                        content: Content::Query(q),
                        ..
                    }) = self.tabs.iter_mut().find(|t| t.id == tab_id)
                        && let Some(ded) = &mut q.dedicated
                    {
                        ded.info = Some(info.clone());
                        ded.in_transaction = false;
                    }
                    self.notice(
                        msg!(
                            "Dedicated session reconnected · #{} · {conn_name}",
                            "独立会话已自动重连 · #{} · {conn_name}",
                            info.id
                        ),
                        false,
                    );
                }
                db::Event::Executed { mut report, .. } => {
                    let error = report.failure.is_some();
                    let disconnected = report.failure.as_ref().is_some_and(|e| e.disconnected);
                    for output in &mut report.outputs {
                        if let db::Output::Grid(grid) = output {
                            self.enrich_grid_and_fetch_missing(&profile_id, grid);
                        }
                    }
                    let mut history_payload: Option<(Option<String>, String)> = None;
                    if let Some(Tab {
                        content: Content::Query(q),
                        ..
                    }) = self.tabs.iter_mut().find(|t| t.id == tab_id)
                        && let Some(sql) = q.last_executed_sql.clone()
                    {
                        history_payload = Some((q.schema.clone(), sql));
                    }
                    if let Some((schema, sql)) = history_payload {
                        self.record_history(
                            profile_id.clone(),
                            conn_name.clone(),
                            schema,
                            sql,
                            &report,
                        );
                    }
                    if let Some(Tab {
                        content: Content::Query(q),
                        ..
                    }) = self.tabs.iter_mut().find(|t| t.id == tab_id)
                    {
                        if let Some(ded) = &mut q.dedicated {
                            ded.running = false;
                            ded.no_backslash_escapes = report.no_backslash_escapes;
                            if let Some(tx) = report.in_transaction {
                                ded.in_transaction = tx;
                            }
                        }
                        if disconnected {
                            q.dedicated = None;
                        }
                        q.selected_output = report
                            .outputs
                            .iter()
                            .position(|out| matches!(out, db::Output::Grid(_)))
                            .unwrap_or_default();
                        if let Some((p, sz)) = report.server_page {
                            q.server_page = p;
                            q.server_page_size = Some(sz);
                        }
                        q.report = Some(report);
                        q.selections.clear();
                        q.history = false;
                    }
                    self.notice(
                        if error {
                            msg!(
                                "Dedicated query returned an error · {conn_name}",
                                "独立会话查询失败 · {conn_name}"
                            )
                        } else {
                            msg!(
                                "Dedicated query completed · {conn_name}",
                                "独立会话查询完成 · {conn_name}"
                            )
                        },
                        error,
                    );
                }
                db::Event::RowCounted { result, .. } => {
                    if let Some(Tab {
                        content: Content::Query(q),
                        ..
                    }) = self.tabs.iter_mut().find(|t| t.id == tab_id)
                    {
                        q.counting_rows = false;
                        match result {
                            Ok(total) => q.total_row_count = Some(total),
                            Err(err) => {
                                self.notice(
                                    msg!(
                                        "Could not count rows: {}",
                                        "统计总行数失败：{}",
                                        err.message
                                    ),
                                    true,
                                );
                            }
                        }
                    }
                }
                db::Event::SchemaChanged {
                    schema,
                    result: Ok(()),
                    ..
                } => {
                    if let Some(Tab {
                        content: Content::Query(q),
                        ..
                    }) = self.tabs.iter_mut().find(|t| t.id == tab_id)
                    {
                        q.schema = Some(schema);
                    }
                }
                _ => {}
            }
        }

        // Poll async foreign-key metadata & natural-language WHERE filter on Inspector tabs
        let mut trigger_inspect_data: Option<u64> = None;
        for tab in &mut self.tabs {
            if let Content::Object(insp) = &mut tab.content {
                if let Some(rx) = &insp.fk_rx {
                    match rx.try_recv() {
                        Ok(Ok(fks)) => {
                            insp.foreign_keys = fks;
                            insp.fk_rx = None;
                            insp.fk_loaded = true;
                        }
                        Ok(Err(_)) | Err(mpsc::TryRecvError::Disconnected) => {
                            insp.fk_rx = None;
                            insp.fk_loaded = true;
                        }
                        Err(mpsc::TryRecvError::Empty) => {}
                    }
                }
                if let Some(rx) = &insp.nl_filter_rx {
                    let mut done: Option<Result<String, String>> = None;
                    loop {
                        match rx.try_recv() {
                            Ok(crate::ai::AiEvent::Done { full_text, .. }) => {
                                done = Some(Ok(full_text));
                                break;
                            }
                            Ok(crate::ai::AiEvent::Error(e)) => {
                                done = Some(Err(e));
                                break;
                            }
                            Ok(_) => {}
                            Err(mpsc::TryRecvError::Empty) => break,
                            Err(mpsc::TryRecvError::Disconnected) => {
                                done = Some(Err(tr("AI filter request stopped.").into()));
                                break;
                            }
                        }
                    }
                    if let Some(res) = done {
                        insp.nl_filter_rx = None;
                        match res {
                            Ok(raw) => {
                                let extracted = crate::ai::extract_sql_blocks(&raw)
                                    .into_iter()
                                    .next()
                                    .unwrap_or(raw);
                                let cleaned = extracted.trim().trim_end_matches(';').trim();
                                let cleaned = cleaned
                                    .strip_prefix("WHERE ")
                                    .or_else(|| cleaned.strip_prefix("where "))
                                    .unwrap_or(cleaned)
                                    .trim()
                                    .to_owned();
                                insp.data_filter = cleaned;
                                insp.data_page = 0;
                                insp.nl_filter_open = false;
                                trigger_inspect_data = Some(tab.id);
                            }
                            Err(e) => insp.nl_filter_error = Some(e),
                        }
                    }
                }
            }
        }
        if let Some(tid) = trigger_inspect_data
            && self.active == tid
        {
            self.inspect(db::Inspection::Data, true);
        }
    }

    pub(super) fn disconnect(&mut self, id: &str) {
        self.sessions.remove(id);
        self.pending_after_connect.remove(id);
        if self.lookup.as_ref().is_some_and(|job| job.profile == id) {
            self.lookup = None;
        }
        for tab in &mut self.tabs {
            if tab.profile.as_deref() == Some(id) {
                match &mut tab.content {
                    Content::Object(inspector) => {
                        inspector
                            .results
                            .retain(|_, value| !matches!(value, Load::Loading));
                    }
                    Content::Query(query) => {
                        query.dedicated = None;
                    }
                    _ => {}
                }
            }
        }
    }

    pub(super) fn apply_column_info_to_grid(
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

    pub(super) fn patch_open_grids_with_columns(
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
                | Content::Scheduler(_) => {}
            }
        }
    }

    pub(super) fn enrich_grid_and_fetch_missing(&mut self, profile_id: &str, grid: &mut db::Grid) {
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
}
