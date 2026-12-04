use super::locale::{msg, tr};
use super::{Action, Load, Session, style::*};
use crate::{
    data_tools::{
        self, DataCompareReport, DataDiffKind, SearchHit, SearchHitKind, SearchProgress,
        SearchRequest, SearchScope, TableDataSnapshot, TransferJob, TransferMode, TransferProgress,
        TransferWriteStrategy,
    },
    db,
    profiles::{Environment, Profile},
};
use eframe::egui::*;
use std::{
    collections::{BTreeSet, HashMap},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, TryRecvError},
    },
};

fn collect_online_profiles(
    profiles: &[Profile],
    sessions: &HashMap<String, Session>,
) -> Vec<(String, String, Vec<String>, bool, Environment)> {
    profiles
        .iter()
        .filter_map(|p| {
            let s = sessions.get(&p.id)?;
            s.info.as_ref()?;
            let schemas = match &s.schemas {
                Load::Ready(list) => list.clone(),
                _ => Vec::new(),
            };
            Some((
                p.id.clone(),
                p.name.clone(),
                schemas,
                p.read_only,
                p.environment,
            ))
        })
        .collect()
}

// ============================================================================
// #4 Global Search Tab View
// ============================================================================

pub(super) struct GlobalSearchView {
    pub profile_id: String,
    pub schema_filter: String,
    pub keyword: String,
    pub scope: SearchScope,
    pub case_sensitive: bool,
    pub max_per_table: usize,
    pub max_total: usize,
    pub kind_filter: Option<SearchHitKind>,
    pub hits: Vec<SearchHit>,
    pub running: bool,
    pub status_text: String,
    pub error: Option<String>,
    pub rx: Option<Receiver<SearchProgress>>,
    pub cancel: Option<Arc<AtomicBool>>,
}

impl GlobalSearchView {
    pub fn new(default_profile: String, default_schema: String) -> Self {
        Self {
            profile_id: default_profile,
            schema_filter: default_schema,
            keyword: String::new(),
            scope: SearchScope::Both,
            case_sensitive: false,
            max_per_table: 20,
            max_total: 500,
            kind_filter: None,
            hits: Vec::new(),
            running: false,
            status_text: String::new(),
            error: None,
            rx: None,
            cancel: None,
        }
    }

    pub fn poll(&mut self) {
        let Some(rx) = &self.rx else {
            return;
        };
        let mut finished = false;
        loop {
            match rx.try_recv() {
                Ok(SearchProgress::Scanning {
                    target,
                    completed,
                    total,
                }) => {
                    self.status_text = msg!(
                        "Scanning {target} ({}/{})…",
                        "正在扫描 {target} ({}/{})…",
                        completed + 1,
                        total.max(1)
                    );
                }
                Ok(SearchProgress::Hit(hit)) => {
                    self.hits.push(hit);
                }
                Ok(SearchProgress::Done {
                    scanned,
                    total_hits,
                    cancelled,
                }) => {
                    finished = true;
                    self.status_text = if cancelled {
                        msg!(
                            "Cancelled · {total_hits} hits across {scanned} sources",
                            "已取消 · 在 {scanned} 个对象/表中找到 {total_hits} 条匹配"
                        )
                    } else {
                        msg!(
                            "Done · {total_hits} hits across {scanned} sources",
                            "搜索完成 · 在 {scanned} 个对象/表中找到 {total_hits} 条匹配"
                        )
                    };
                    break;
                }
                Ok(SearchProgress::Error(err)) => {
                    finished = true;
                    self.error = Some(err);
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    finished = true;
                    break;
                }
            }
        }
        if finished {
            self.running = false;
            self.rx = None;
            self.cancel = None;
        }
    }
}

pub(super) fn show_global_search(
    ui: &mut Ui,
    tab_id: u64,
    profiles: &[Profile],
    sessions: &HashMap<String, Session>,
    view: &mut GlobalSearchView,
    actions: &mut Vec<Action>,
) {
    view.poll();
    let online = collect_online_profiles(profiles, sessions);
    if !online.iter().any(|(id, ..)| id == &view.profile_id)
        && let Some((first_id, ..)) = online.first()
    {
        view.profile_id = first_id.clone();
    }
    let current_schemas: Vec<String> = online
        .iter()
        .find(|(id, ..)| id == &view.profile_id)
        .map(|(_, _, sc, ..)| sc.clone())
        .unwrap_or_default();

    let bar = frame(palette().canvas, 12, 8).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(text(tr("Global search"), 14.0, palette().ink).strong());
            ui.separator();
            ComboBox::from_id_salt(("gs_conn", tab_id))
                .width(150.0)
                .selected_text(
                    online
                        .iter()
                        .find(|(id, ..)| id == &view.profile_id)
                        .map_or(tr("Select connection"), |(_, n, ..)| n.as_str()),
                )
                .show_ui(ui, |ui| {
                    for (id, name, ..) in &online {
                        if ui.selectable_label(&view.profile_id == id, name).clicked() {
                            view.profile_id = id.clone();
                            view.schema_filter.clear();
                        }
                    }
                });
            ComboBox::from_id_salt(("gs_schema", tab_id))
                .width(140.0)
                .selected_text(if view.schema_filter.is_empty() {
                    tr("All user schemas").to_owned()
                } else {
                    view.schema_filter.clone()
                })
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(view.schema_filter.is_empty(), tr("All user schemas"))
                        .clicked()
                    {
                        view.schema_filter.clear();
                    }
                    for sc in &current_schemas {
                        if matches!(
                            sc.as_str(),
                            "information_schema" | "mysql" | "performance_schema" | "sys"
                        ) {
                            continue;
                        }
                        if ui.selectable_label(&view.schema_filter == sc, sc).clicked() {
                            view.schema_filter = sc.clone();
                        }
                    }
                });
            ComboBox::from_id_salt(("gs_scope", tab_id))
                .width(145.0)
                .selected_text(tr(view.scope.label()))
                .show_ui(ui, |ui| {
                    for sc in SearchScope::ALL {
                        ui.selectable_value(&mut view.scope, sc, tr(sc.label()));
                    }
                });
            ui.checkbox(&mut view.case_sensitive, tr("Case sensitive"));
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            icon(ui, Icon::Search, 14.0, palette().muted);
            let resp = ui.add_enabled(
                !view.running,
                TextEdit::singleline(&mut view.keyword)
                    .hint_text(tr("Search table/view/routine definitions or data values…"))
                    .desired_width((ui.available_width() - 200.0).max(200.0)),
            );
            let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            let can_search = !view.running
                && !view.keyword.trim().is_empty()
                && sessions
                    .get(&view.profile_id)
                    .is_some_and(|s| s.info.is_some());
            if view.running {
                if button(ui, Some(Icon::Stop), tr("Cancel"), ButtonKind::Danger).clicked()
                    && let Some(c) = &view.cancel
                {
                    c.store(true, Ordering::Relaxed);
                }
                ui.spinner();
            } else if (ui
                .add_enabled_ui(can_search, |ui| {
                    button(ui, Some(Icon::Search), tr("Search"), ButtonKind::Primary)
                })
                .inner
                .clicked()
                || (enter && can_search))
                && let Some(session) = sessions.get(&view.profile_id)
            {
                let req = SearchRequest {
                    keyword: view.keyword.trim().to_owned(),
                    schema_filter: (!view.schema_filter.is_empty())
                        .then(|| view.schema_filter.clone()),
                    scope: view.scope,
                    case_sensitive: view.case_sensitive,
                    max_hits_per_table: view.max_per_table,
                    max_total_hits: view.max_total,
                };
                let cancel = Arc::new(AtomicBool::new(false));
                match session
                    .workers
                    .start_global_search(req, Arc::clone(&cancel))
                {
                    Ok(rx) => {
                        view.hits.clear();
                        view.error = None;
                        view.running = true;
                        view.status_text = tr("Searching…").into();
                        view.rx = Some(rx);
                        view.cancel = Some(cancel);
                    }
                    Err(e) => view.error = Some(e),
                }
            }
        });
        if !view.status_text.is_empty() || view.error.is_some() {
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                if let Some(err) = &view.error {
                    ui.label(text(err, 12.0, palette().error));
                } else {
                    ui.label(text(&view.status_text, 12.0, palette().muted));
                }
                if !view.hits.is_empty() {
                    ui.separator();
                    if ui
                        .selectable_label(
                            view.kind_filter.is_none(),
                            msg!("All ({})", "全部 ({})", view.hits.len()),
                        )
                        .clicked()
                    {
                        view.kind_filter = None;
                    }
                    for k in [
                        SearchHitKind::Table,
                        SearchHitKind::Column,
                        SearchHitKind::View,
                        SearchHitKind::Procedure,
                        SearchHitKind::Function,
                        SearchHitKind::Trigger,
                        SearchHitKind::Event,
                        SearchHitKind::DataRow,
                    ] {
                        let cnt = view.hits.iter().filter(|h| h.kind == k).count();
                        if cnt > 0
                            && ui
                                .selectable_label(
                                    view.kind_filter == Some(k),
                                    format!("{} ({cnt})", tr(k.label())),
                                )
                                .clicked()
                        {
                            view.kind_filter = Some(k);
                        }
                    }
                }
            });
        }
    });
    ui.painter().hline(
        bar.response.rect.x_range(),
        bar.response.rect.bottom() - 0.5,
        Stroke::new(1.0_f32, palette().border),
    );

    let filtered: Vec<usize> = view
        .hits
        .iter()
        .enumerate()
        .filter(|(_, h)| view.kind_filter.is_none_or(|k| h.kind == k))
        .map(|(i, _)| i)
        .collect();

    if filtered.is_empty() {
        empty(
            ui,
            Icon::Search,
            if view.running {
                tr("Searching database…")
            } else {
                tr("Search across schemas, definitions, and table data")
            },
            tr(
                "Enter a keyword above to locate matching tables, columns, views, routines, triggers, events, or text column values.",
            ),
        );
        return;
    }

    ScrollArea::vertical()
        .id_salt(("gs_results", tab_id))
        .auto_shrink([false, false])
        .show_rows(ui, 30.0, filtered.len(), |ui, range| {
            for pos in range {
                let hit = &view.hits[filtered[pos]];
                let bg = if pos.is_multiple_of(2) {
                    palette().surface
                } else {
                    palette().stripe
                };
                frame(bg, 12, 4).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let (badge_bg, badge_fg) = if hit.kind == SearchHitKind::DataRow {
                            (palette().warn_bg, palette().warn)
                        } else {
                            (palette().soft, palette().accent)
                        };
                        pill(ui, tr(hit.kind.label()), badge_bg, badge_fg);
                        let loc = match &hit.column_name {
                            Some(c) => format!("{}.{}.{}", hit.schema, hit.object_name, c),
                            None => format!("{}.{}", hit.schema, hit.object_name),
                        };
                        ui.add_sized(
                            [220.0, 20.0],
                            Label::new(text(&loc, 12.0, palette().ink).monospace()).truncate(),
                        )
                        .on_hover_text(&loc);
                        let preview_w = (ui.available_width() - 120.0).max(120.0);
                        ui.add_sized(
                            [preview_w, 20.0],
                            Label::new(text(&hit.match_preview, 12.0, palette().muted).monospace())
                                .truncate(),
                        )
                        .on_hover_text(&hit.match_preview);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if button(ui, Some(Icon::Open), tr("Open"), ButtonKind::Ghost).clicked()
                            {
                                if let Some(filter) = &hit.row_filter_sql {
                                    actions.push(Action::OpenTableWithFilter {
                                        profile: view.profile_id.clone(),
                                        schema: hit.schema.clone(),
                                        table: hit.object_name.clone(),
                                        where_clause: filter.clone(),
                                    });
                                } else if let Some(okind) = hit.kind.to_object_kind() {
                                    let obj = db::SchemaObject {
                                        schema: hit.schema.clone(),
                                        name: hit.object_name.clone(),
                                        kind: okind,
                                    };
                                    if matches!(
                                        hit.kind,
                                        SearchHitKind::View
                                            | SearchHitKind::Procedure
                                            | SearchHitKind::Function
                                            | SearchHitKind::Trigger
                                            | SearchHitKind::Event
                                    ) {
                                        actions.push(Action::OpenDefinition(
                                            view.profile_id.clone(),
                                            obj,
                                        ));
                                    } else {
                                        actions
                                            .push(Action::OpenObject(view.profile_id.clone(), obj));
                                    }
                                }
                            }
                        });
                    });
                });
            }
        });
}

// ============================================================================
// #1 Cross-Connection Data Transfer Tab View
// ============================================================================

pub(super) struct DataTransferView {
    pub source_profile: String,
    pub source_schema: String,
    pub target_profile: String,
    pub target_schema: String,
    pub tables: Vec<String>,
    pub selected_tables: BTreeSet<String>,
    pub table_filter: String,
    pub tables_loading: bool,
    pub tables_rx: Option<Receiver<Result<Vec<String>, db::Failure>>>,
    pub mode: TransferMode,
    pub strategy: TransferWriteStrategy,
    pub batch_rows: usize,
    pub disable_fk_checks: bool,
    pub continue_on_error: bool,
    pub running: bool,
    pub progress_text: String,
    pub progress_frac: f32,
    pub errors: Vec<String>,
    pub rx: Option<Receiver<TransferProgress>>,
    pub cancel: Option<Arc<AtomicBool>>,
}

impl DataTransferView {
    pub fn new(default_profile: String, default_schema: String) -> Self {
        Self {
            source_profile: default_profile.clone(),
            source_schema: default_schema.clone(),
            target_profile: default_profile,
            target_schema: default_schema,
            tables: Vec::new(),
            selected_tables: BTreeSet::new(),
            table_filter: String::new(),
            tables_loading: false,
            tables_rx: None,
            mode: TransferMode::StructureAndData,
            strategy: TransferWriteStrategy::Append,
            batch_rows: 500,
            disable_fk_checks: true,
            continue_on_error: false,
            running: false,
            progress_text: String::new(),
            progress_frac: 0.0,
            errors: Vec::new(),
            rx: None,
            cancel: None,
        }
    }

    pub fn poll(&mut self) {
        if let Some(rx) = &self.tables_rx {
            match rx.try_recv() {
                Ok(Ok(list)) => {
                    self.selected_tables = list.iter().cloned().collect();
                    self.tables = list;
                    self.tables_loading = false;
                    self.tables_rx = None;
                }
                Ok(Err(err)) => {
                    self.errors = vec![err.display_text()];
                    self.tables_loading = false;
                    self.tables_rx = None;
                }
                Err(TryRecvError::Disconnected) => {
                    self.tables_loading = false;
                    self.tables_rx = None;
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        let Some(rx) = &self.rx else {
            return;
        };
        let mut finished = false;
        loop {
            match rx.try_recv() {
                Ok(TransferProgress::Running {
                    current_table,
                    completed_tables,
                    total_tables,
                    rows_copied,
                }) => {
                    self.progress_frac =
                        (completed_tables as f32 / total_tables.max(1) as f32).clamp(0.0, 1.0);
                    self.progress_text = msg!(
                        "Transferring `{current_table}` ({completed_tables}/{total_tables} tables · {rows_copied} rows)…",
                        "正在传输 `{current_table}`（{completed_tables}/{total_tables} 表 · 已写入 {rows_copied} 行）…"
                    );
                }
                Ok(TransferProgress::Done {
                    tables_ok,
                    tables_failed,
                    rows_copied,
                    cancelled,
                    errors,
                }) => {
                    finished = true;
                    self.progress_frac = 1.0;
                    self.errors = errors;
                    self.progress_text = if cancelled {
                        msg!(
                            "Transfer cancelled · {tables_ok} ok, {tables_failed} failed · {rows_copied} rows",
                            "传输已取消 · 成功 {tables_ok} 表，失败 {tables_failed} 表 · 共 {rows_copied} 行"
                        )
                    } else {
                        msg!(
                            "Transfer complete · {tables_ok} ok, {tables_failed} failed · {rows_copied} rows",
                            "传输完成 · 成功 {tables_ok} 表，失败 {tables_failed} 表 · 共 {rows_copied} 行"
                        )
                    };
                    break;
                }
                Ok(TransferProgress::Error(err)) => {
                    finished = true;
                    self.errors = vec![err];
                    self.progress_text = tr("Transfer failed").into();
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    finished = true;
                    break;
                }
            }
        }
        if finished {
            self.running = false;
            self.rx = None;
            self.cancel = None;
        }
    }
}

pub(super) fn show_data_transfer(
    ui: &mut Ui,
    tab_id: u64,
    profiles: &[Profile],
    sessions: &HashMap<String, Session>,
    view: &mut DataTransferView,
) {
    view.poll();
    let online = collect_online_profiles(profiles, sessions);
    if !online.iter().any(|(id, ..)| id == &view.source_profile)
        && let Some((id, _, sc, ..)) = online.first()
    {
        view.source_profile = id.clone();
        if view.source_schema.is_empty() {
            view.source_schema = sc
                .iter()
                .find(|s| {
                    !matches!(
                        s.as_str(),
                        "information_schema" | "mysql" | "performance_schema" | "sys"
                    )
                })
                .cloned()
                .unwrap_or_default();
        }
    }
    if !online.iter().any(|(id, ..)| id == &view.target_profile)
        && let Some((id, ..)) = online.first()
    {
        view.target_profile = id.clone();
    }

    let src_schemas = online
        .iter()
        .find(|(id, ..)| id == &view.source_profile)
        .map(|(_, _, sc, ..)| sc.clone())
        .unwrap_or_default();
    let tgt_info = online
        .iter()
        .find(|(id, ..)| id == &view.target_profile)
        .cloned();
    let tgt_schemas = tgt_info
        .as_ref()
        .map(|(_, _, sc, ..)| sc.clone())
        .unwrap_or_default();
    let tgt_read_only = tgt_info.as_ref().is_some_and(|(_, _, _, ro, _)| *ro);
    let tgt_prod = tgt_info
        .as_ref()
        .is_some_and(|(_, _, _, _, env)| *env == Environment::Production);

    let bar = frame(palette().canvas, 12, 10).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(text(tr("Data transfer"), 14.5, palette().ink).strong());
            if tgt_prod {
                pill(
                    ui,
                    tr("TARGET IS PRODUCTION"),
                    palette().error_bg,
                    palette().error,
                );
            }
            if tgt_read_only {
                pill(
                    ui,
                    tr("Target is read-only"),
                    palette().warn_bg,
                    palette().warn,
                );
            }
        });
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(text(tr("Source"), 12.0, palette().muted));
            ComboBox::from_id_salt(("dt_src_conn", tab_id))
                .width(145.0)
                .selected_text(
                    online
                        .iter()
                        .find(|(id, ..)| id == &view.source_profile)
                        .map_or(tr("Select…"), |(_, n, ..)| n.as_str()),
                )
                .show_ui(ui, |ui| {
                    for (id, name, ..) in &online {
                        if ui
                            .selectable_label(&view.source_profile == id, name)
                            .clicked()
                        {
                            view.source_profile = id.clone();
                            view.tables.clear();
                            view.selected_tables.clear();
                        }
                    }
                });
            ComboBox::from_id_salt(("dt_src_schema", tab_id))
                .width(135.0)
                .selected_text(if view.source_schema.is_empty() {
                    tr("Schema…")
                } else {
                    view.source_schema.as_str()
                })
                .show_ui(ui, |ui| {
                    for sc in &src_schemas {
                        if ui.selectable_label(&view.source_schema == sc, sc).clicked() {
                            view.source_schema = sc.clone();
                            view.tables.clear();
                            view.selected_tables.clear();
                        }
                    }
                });
            if ui
                .add_enabled_ui(
                    !view.tables_loading
                        && !view.source_schema.is_empty()
                        && sessions.contains_key(&view.source_profile),
                    |ui| {
                        button(
                            ui,
                            Some(Icon::Refresh),
                            tr("Load tables"),
                            ButtonKind::Outline,
                        )
                    },
                )
                .inner
                .clicked()
                && let Some(session) = sessions.get(&view.source_profile)
            {
                match session
                    .workers
                    .list_schema_tables_async(view.source_schema.clone())
                {
                    Ok(rx) => {
                        view.tables_loading = true;
                        view.tables_rx = Some(rx);
                        view.errors.clear();
                    }
                    Err(e) => view.errors = vec![e],
                }
            }
            if view.tables_loading {
                ui.spinner();
            }

            ui.label(text("→", 14.0, palette().accent).strong());
            ui.label(text(tr("Target"), 12.0, palette().muted));
            ComboBox::from_id_salt(("dt_tgt_conn", tab_id))
                .width(145.0)
                .selected_text(
                    online
                        .iter()
                        .find(|(id, ..)| id == &view.target_profile)
                        .map_or(tr("Select…"), |(_, n, ..)| n.as_str()),
                )
                .show_ui(ui, |ui| {
                    for (id, name, ..) in &online {
                        if ui
                            .selectable_label(&view.target_profile == id, name)
                            .clicked()
                        {
                            view.target_profile = id.clone();
                        }
                    }
                });
            ui.add(
                TextEdit::singleline(&mut view.target_schema)
                    .hint_text(tr("Target schema"))
                    .desired_width(135.0),
            );
            if !tgt_schemas.is_empty() {
                ComboBox::from_id_salt(("dt_tgt_schema_pick", tab_id))
                    .width(24.0)
                    .selected_text("")
                    .show_ui(ui, |ui| {
                        for sc in &tgt_schemas {
                            if ui.selectable_label(&view.target_schema == sc, sc).clicked() {
                                view.target_schema = sc.clone();
                            }
                        }
                    });
            }
        });
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ComboBox::from_id_salt(("dt_mode", tab_id))
                .width(145.0)
                .selected_text(tr(view.mode.label()))
                .show_ui(ui, |ui| {
                    for m in TransferMode::ALL {
                        ui.selectable_value(&mut view.mode, m, tr(m.label()));
                    }
                });
            ComboBox::from_id_salt(("dt_strategy", tab_id))
                .width(220.0)
                .selected_text(tr(view.strategy.label()))
                .show_ui(ui, |ui| {
                    for st in TransferWriteStrategy::ALL {
                        ui.selectable_value(&mut view.strategy, st, tr(st.label()));
                    }
                });
            ui.label(text(tr("Batch"), 12.0, palette().muted));
            ui.add(
                DragValue::new(&mut view.batch_rows)
                    .range(10..=5000)
                    .speed(10),
            );
            ui.checkbox(&mut view.disable_fk_checks, tr("FOREIGN_KEY_CHECKS=0"));
            ui.checkbox(&mut view.continue_on_error, tr("Continue on error"));

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let can_start = !view.running
                    && !tgt_read_only
                    && !view.selected_tables.is_empty()
                    && !view.source_schema.is_empty()
                    && !view.target_schema.trim().is_empty()
                    && !(view.source_profile == view.target_profile
                        && view
                            .source_schema
                            .eq_ignore_ascii_case(view.target_schema.trim()));
                if view.running {
                    if button(ui, Some(Icon::Stop), tr("Cancel"), ButtonKind::Danger).clicked()
                        && let Some(c) = &view.cancel
                    {
                        c.store(true, Ordering::Relaxed);
                    }
                } else if ui
                    .add_enabled_ui(can_start, |ui| {
                        button(
                            ui,
                            Some(Icon::Play),
                            tr("Start transfer"),
                            if tgt_prod {
                                ButtonKind::Danger
                            } else {
                                ButtonKind::Primary
                            },
                        )
                    })
                    .inner
                    .clicked()
                    && let (Some(src_sess), Some(tgt_sess)) = (
                        sessions.get(&view.source_profile),
                        sessions.get(&view.target_profile),
                    )
                {
                    let chosen: Vec<String> = view
                        .tables
                        .iter()
                        .filter(|t| view.selected_tables.contains(*t))
                        .cloned()
                        .collect();
                    let job = TransferJob {
                        source_schema: view.source_schema.clone(),
                        target_schema: view.target_schema.trim().to_owned(),
                        tables: chosen,
                        mode: view.mode,
                        strategy: view.strategy,
                        batch_rows: view.batch_rows,
                        disable_fk_checks: view.disable_fk_checks,
                        continue_on_error: view.continue_on_error,
                    };
                    let cancel = Arc::new(AtomicBool::new(false));
                    match db::Workers::start_data_transfer(
                        &src_sess.workers,
                        &tgt_sess.workers,
                        job,
                        Arc::clone(&cancel),
                    ) {
                        Ok(rx) => {
                            view.running = true;
                            view.errors.clear();
                            view.progress_frac = 0.0;
                            view.progress_text = tr("Starting transfer…").into();
                            view.rx = Some(rx);
                            view.cancel = Some(cancel);
                        }
                        Err(e) => view.errors = vec![e],
                    }
                }
            });
        });
        if view.running || !view.progress_text.is_empty() {
            ui.add_space(6.0);
            if view.running {
                ui.add(ProgressBar::new(view.progress_frac).text(&view.progress_text));
            } else {
                ui.label(text(&view.progress_text, 12.0, palette().accent));
            }
        }
        if !view.errors.is_empty() {
            ui.add_space(4.0);
            for err in view.errors.iter().take(6) {
                ui.label(text(err, 11.5, palette().error));
            }
        }
    });
    ui.painter().hline(
        bar.response.rect.x_range(),
        bar.response.rect.bottom() - 0.5,
        Stroke::new(1.0_f32, palette().border),
    );

    if view.tables.is_empty() {
        empty(
            ui,
            Icon::Database,
            tr("Load tables to start transfer"),
            tr(
                "Pick source connection and schema, click Load tables, then select tables to copy into target.",
            ),
        );
        return;
    }

    frame(palette().surface, 12, 6).show(ui, |ui| {
        ui.horizontal(|ui| {
            icon(ui, Icon::Search, 13.0, palette().muted);
            ui.add(
                TextEdit::singleline(&mut view.table_filter)
                    .hint_text(tr("Filter tables…"))
                    .desired_width(200.0),
            );
            if button(ui, None, tr("Select all"), ButtonKind::Ghost).clicked() {
                view.selected_tables = view.tables.iter().cloned().collect();
            }
            if button(ui, None, tr("Clear"), ButtonKind::Ghost).clicked() {
                view.selected_tables.clear();
            }
            ui.label(text(
                msg!(
                    "{} / {} selected",
                    "已选 {} / {} 张表",
                    view.selected_tables.len(),
                    view.tables.len()
                ),
                12.0,
                palette().muted,
            ));
        });
    });

    let needle = view.table_filter.trim().to_ascii_lowercase();
    let visible: Vec<String> = view
        .tables
        .iter()
        .filter(|t| needle.is_empty() || t.to_ascii_lowercase().contains(&needle))
        .cloned()
        .collect();
    ScrollArea::vertical()
        .id_salt(("dt_tables", tab_id))
        .auto_shrink([false, false])
        .show_rows(ui, 26.0, visible.len(), |ui, range| {
            for pos in range {
                let tbl = &visible[pos];
                let mut checked = view.selected_tables.contains(tbl);
                frame(
                    if pos.is_multiple_of(2) {
                        palette().surface
                    } else {
                        palette().stripe
                    },
                    14,
                    3,
                )
                .show(ui, |ui| {
                    if ui
                        .checkbox(&mut checked, text(tbl, 12.5, palette().ink).monospace())
                        .changed()
                    {
                        if checked {
                            view.selected_tables.insert(tbl.clone());
                        } else {
                            view.selected_tables.remove(tbl);
                        }
                    }
                });
            }
        });
}

// ============================================================================
// #2 Table Data Compare & Sync SQL Tab View
// ============================================================================

pub(super) struct DataCompareView {
    pub source_profile: String,
    pub source_schema: String,
    pub source_table: String,
    pub target_profile: String,
    pub target_schema: String,
    pub target_table: String,
    pub custom_keys: String,
    pub row_limit: usize,
    pub include_inserts: bool,
    pub include_updates: bool,
    pub include_deletes: bool,
    pub wrap_transaction: bool,
    pub disable_fk: bool,
    pub kind_filter: Option<DataDiffKind>,
    pub filter: String,
    pub selected_idx: Option<usize>,
    pub loading: bool,
    pub error: Option<String>,
    pub source_rx: Option<Receiver<Result<TableDataSnapshot, db::Failure>>>,
    pub target_rx: Option<Receiver<Result<TableDataSnapshot, db::Failure>>>,
    pub source_snap: Option<TableDataSnapshot>,
    pub target_snap: Option<TableDataSnapshot>,
    pub source_label: String,
    pub target_label: String,
    pub report: Option<DataCompareReport>,
    pub show_sql_preview: bool,
}

impl DataCompareView {
    pub fn new(default_profile: String, default_schema: String, default_table: String) -> Self {
        Self {
            source_profile: default_profile.clone(),
            source_schema: default_schema.clone(),
            source_table: default_table.clone(),
            target_profile: default_profile,
            target_schema: default_schema,
            target_table: default_table,
            custom_keys: String::new(),
            row_limit: 10_000,
            include_inserts: true,
            include_updates: true,
            include_deletes: false,
            wrap_transaction: true,
            disable_fk: false,
            kind_filter: None,
            filter: String::new(),
            selected_idx: None,
            loading: false,
            error: None,
            source_rx: None,
            target_rx: None,
            source_snap: None,
            target_snap: None,
            source_label: String::new(),
            target_label: String::new(),
            report: None,
            show_sql_preview: false,
        }
    }

    pub fn poll(&mut self) {
        if let Some(rx) = &self.source_rx {
            match rx.try_recv() {
                Ok(Ok(snap)) => {
                    self.source_rx = None;
                    self.source_snap = Some(snap);
                }
                Ok(Err(err)) => {
                    self.source_rx = None;
                    self.target_rx = None;
                    self.loading = false;
                    self.error = Some(msg!(
                        "Source table load failed: {}",
                        "源表数据加载失败：{}",
                        err.display_text()
                    ));
                }
                Err(TryRecvError::Disconnected) => {
                    self.source_rx = None;
                    self.loading = false;
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        if let Some(rx) = &self.target_rx {
            match rx.try_recv() {
                Ok(Ok(snap)) => {
                    self.target_rx = None;
                    self.target_snap = Some(snap);
                }
                Ok(Err(err)) => {
                    self.source_rx = None;
                    self.target_rx = None;
                    self.loading = false;
                    self.error = Some(msg!(
                        "Target table load failed: {}",
                        "目标表数据加载失败：{}",
                        err.display_text()
                    ));
                }
                Err(TryRecvError::Disconnected) => {
                    self.target_rx = None;
                    self.loading = false;
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        if self.loading
            && self.source_rx.is_none()
            && self.target_rx.is_none()
            && let (Some(src), Some(tgt)) = (&self.source_snap, &self.target_snap)
        {
            self.loading = false;
            let keys: Vec<String> = self
                .custom_keys
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect();
            match data_tools::compare_table_data(
                src,
                tgt,
                self.source_label.clone(),
                self.target_label.clone(),
                &keys,
            ) {
                Ok(rep) => {
                    self.selected_idx = (!rep.rows.is_empty()).then_some(0);
                    self.report = Some(rep);
                    self.error = None;
                }
                Err(e) => {
                    self.error = Some(e);
                    self.report = None;
                }
            }
        }
    }
}

pub(super) fn show_data_compare(
    ui: &mut Ui,
    tab_id: u64,
    profiles: &[Profile],
    sessions: &HashMap<String, Session>,
    view: &mut DataCompareView,
    actions: &mut Vec<Action>,
) {
    view.poll();
    let online = collect_online_profiles(profiles, sessions);
    if !online.iter().any(|(id, ..)| id == &view.source_profile)
        && let Some((id, ..)) = online.first()
    {
        view.source_profile = id.clone();
    }
    if !online.iter().any(|(id, ..)| id == &view.target_profile)
        && let Some((id, ..)) = online.first()
    {
        view.target_profile = id.clone();
    }

    let src_schemas = online
        .iter()
        .find(|(id, ..)| id == &view.source_profile)
        .map(|(_, _, sc, ..)| sc.clone())
        .unwrap_or_default();
    let tgt_schemas = online
        .iter()
        .find(|(id, ..)| id == &view.target_profile)
        .map(|(_, _, sc, ..)| sc.clone())
        .unwrap_or_default();

    let loaded_tables = |pid: &str, schema: &str| -> Vec<String> {
        sessions
            .get(pid)
            .and_then(|s| s.groups.get(schema))
            .and_then(|g| g.get(&db::ObjectKind::Table))
            .and_then(|og| match &og.objects {
                Some(Load::Ready(objs)) => Some(objs.iter().map(|o| o.name.clone()).collect()),
                _ => None,
            })
            .unwrap_or_default()
    };

    let bar = frame(palette().canvas, 12, 10).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(text(tr("Table data compare"), 14.5, palette().ink).strong());
            ui.separator();
            ui.label(text(tr("Source"), 12.0, palette().muted));
            ComboBox::from_id_salt(("dc_src_conn", tab_id))
                .width(125.0)
                .selected_text(
                    online
                        .iter()
                        .find(|(id, ..)| id == &view.source_profile)
                        .map_or(tr("Select…"), |(_, n, ..)| n.as_str()),
                )
                .show_ui(ui, |ui| {
                    for (id, name, ..) in &online {
                        if ui
                            .selectable_label(&view.source_profile == id, name)
                            .clicked()
                        {
                            view.source_profile = id.clone();
                        }
                    }
                });
            ComboBox::from_id_salt(("dc_src_schema", tab_id))
                .width(115.0)
                .selected_text(if view.source_schema.is_empty() {
                    tr("Schema")
                } else {
                    view.source_schema.as_str()
                })
                .show_ui(ui, |ui| {
                    for sc in &src_schemas {
                        ui.selectable_value(&mut view.source_schema, sc.clone(), sc);
                    }
                });
            ui.add(
                TextEdit::singleline(&mut view.source_table)
                    .hint_text(tr("Table name"))
                    .desired_width(125.0),
            );
            let src_tbls = loaded_tables(&view.source_profile, &view.source_schema);
            if !src_tbls.is_empty() {
                ComboBox::from_id_salt(("dc_src_tbl_pick", tab_id))
                    .width(22.0)
                    .selected_text("")
                    .show_ui(ui, |ui| {
                        for t in &src_tbls {
                            if ui.selectable_label(&view.source_table == t, t).clicked() {
                                view.source_table = t.clone();
                                if view.target_table.is_empty() {
                                    view.target_table = t.clone();
                                }
                            }
                        }
                    });
            }

            ui.label(text("vs", 12.5, palette().accent).strong());
            ui.label(text(tr("Target"), 12.0, palette().muted));
            ComboBox::from_id_salt(("dc_tgt_conn", tab_id))
                .width(125.0)
                .selected_text(
                    online
                        .iter()
                        .find(|(id, ..)| id == &view.target_profile)
                        .map_or(tr("Select…"), |(_, n, ..)| n.as_str()),
                )
                .show_ui(ui, |ui| {
                    for (id, name, ..) in &online {
                        if ui
                            .selectable_label(&view.target_profile == id, name)
                            .clicked()
                        {
                            view.target_profile = id.clone();
                        }
                    }
                });
            ComboBox::from_id_salt(("dc_tgt_schema", tab_id))
                .width(115.0)
                .selected_text(if view.target_schema.is_empty() {
                    tr("Schema")
                } else {
                    view.target_schema.as_str()
                })
                .show_ui(ui, |ui| {
                    for sc in &tgt_schemas {
                        ui.selectable_value(&mut view.target_schema, sc.clone(), sc);
                    }
                });
            ui.add(
                TextEdit::singleline(&mut view.target_table)
                    .hint_text(tr("Table name"))
                    .desired_width(125.0),
            );
            let tgt_tbls = loaded_tables(&view.target_profile, &view.target_schema);
            if !tgt_tbls.is_empty() {
                ComboBox::from_id_salt(("dc_tgt_tbl_pick", tab_id))
                    .width(22.0)
                    .selected_text("")
                    .show_ui(ui, |ui| {
                        for t in &tgt_tbls {
                            ui.selectable_value(&mut view.target_table, t.clone(), t);
                        }
                    });
            }
        });
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(text(tr("Key columns"), 12.0, palette().muted));
            ui.add(
                TextEdit::singleline(&mut view.custom_keys)
                    .hint_text(tr("Auto (PRIMARY KEY) or col1, col2"))
                    .desired_width(185.0),
            );
            ui.label(text(tr("Max rows"), 12.0, palette().muted));
            ui.add(
                DragValue::new(&mut view.row_limit)
                    .range(100..=100_000)
                    .speed(500),
            );
            let can_cmp = !view.loading
                && !view.source_schema.is_empty()
                && !view.source_table.trim().is_empty()
                && !view.target_schema.is_empty()
                && !view.target_table.trim().is_empty()
                && sessions.contains_key(&view.source_profile)
                && sessions.contains_key(&view.target_profile);
            if ui
                .add_enabled_ui(can_cmp, |ui| {
                    button(
                        ui,
                        Some(Icon::Play),
                        tr("Compare data"),
                        ButtonKind::Primary,
                    )
                })
                .inner
                .clicked()
                && let (Some(src_s), Some(tgt_s)) = (
                    sessions.get(&view.source_profile),
                    sessions.get(&view.target_profile),
                )
            {
                let src_name = online
                    .iter()
                    .find(|(id, ..)| id == &view.source_profile)
                    .map_or("", |(_, n, ..)| n.as_str());
                let tgt_name = online
                    .iter()
                    .find(|(id, ..)| id == &view.target_profile)
                    .map_or("", |(_, n, ..)| n.as_str());
                view.source_label = format!(
                    "{src_name}.{}.{}",
                    view.source_schema,
                    view.source_table.trim()
                );
                view.target_label = format!(
                    "{tgt_name}.{}.{}",
                    view.target_schema,
                    view.target_table.trim()
                );
                let r1 = src_s.workers.load_table_data_snapshot_async(
                    view.source_schema.clone(),
                    view.source_table.trim().to_owned(),
                    view.row_limit,
                );
                let r2 = tgt_s.workers.load_table_data_snapshot_async(
                    view.target_schema.clone(),
                    view.target_table.trim().to_owned(),
                    view.row_limit,
                );
                match (r1, r2) {
                    (Ok(rx1), Ok(rx2)) => {
                        view.source_rx = Some(rx1);
                        view.target_rx = Some(rx2);
                        view.source_snap = None;
                        view.target_snap = None;
                        view.report = None;
                        view.error = None;
                        view.loading = true;
                    }
                    (Err(e), _) | (_, Err(e)) => view.error = Some(e),
                }
            }
            if view.loading {
                ui.spinner();
                ui.label(text(
                    tr("Loading rows from both tables…"),
                    12.0,
                    palette().muted,
                ));
            }
            if let Some(err) = &view.error {
                ui.label(text(err, 12.0, palette().error));
            }
        });
    });
    ui.painter().hline(
        bar.response.rect.x_range(),
        bar.response.rect.bottom() - 0.5,
        Stroke::new(1.0_f32, palette().border),
    );

    let Some(report) = &mut view.report else {
        empty(
            ui,
            Icon::Table,
            tr("Compare row-level data across two tables"),
            tr(
                "Select source and target tables above and click Compare data to inspect inserts, updates, deletes, and generate sync SQL.",
            ),
        );
        return;
    };

    // Summary & sync SQL controls
    frame(palette().surface, 12, 6).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            pill(
                ui,
                &msg!("Identical: {}", "相同: {}", report.identical_count),
                palette().canvas,
                palette().muted,
            );
            pill(
                ui,
                &msg!("+ Insert: {}", "+ 新增: {}", report.only_source_count),
                palette().soft,
                palette().accent,
            );
            pill(
                ui,
                &msg!("~ Update: {}", "~ 修改: {}", report.modified_count),
                palette().warn_bg,
                palette().warn,
            );
            pill(
                ui,
                &msg!("- Delete: {}", "- 删除: {}", report.only_target_count),
                palette().error_bg,
                palette().error,
            );
            if report.source_truncated || report.target_truncated {
                pill(
                    ui,
                    tr("Row limit reached (partial comparison)"),
                    palette().warn_bg,
                    palette().warn,
                );
            }
            ui.separator();
            ui.checkbox(&mut view.include_inserts, "INSERT");
            ui.checkbox(&mut view.include_updates, "UPDATE");
            ui.checkbox(&mut view.include_deletes, "DELETE");
            ui.checkbox(&mut view.wrap_transaction, tr("Transaction"));
            ui.checkbox(&mut view.disable_fk, "FK=0");

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let sync_sql = report.generate_sync_sql(
                    view.include_inserts,
                    view.include_updates,
                    view.include_deletes,
                    view.wrap_transaction,
                    view.disable_fk,
                );
                if button(
                    ui,
                    Some(Icon::Open),
                    tr("Open sync SQL"),
                    ButtonKind::Primary,
                )
                .clicked()
                {
                    actions.push(Action::OpenMigrationSql {
                        profile_id: view.target_profile.clone(),
                        schema: report.target_schema.clone(),
                        sql: sync_sql.clone(),
                    });
                }
                if button(ui, Some(Icon::Copy), tr("Copy SQL"), ButtonKind::Outline).clicked() {
                    ui.ctx().copy_text(sync_sql);
                }
                if button(
                    ui,
                    None,
                    if view.show_sql_preview {
                        tr("Hide SQL")
                    } else {
                        tr("Preview SQL")
                    },
                    ButtonKind::Ghost,
                )
                .clicked()
                {
                    view.show_sql_preview = !view.show_sql_preview;
                }
            });
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui
                .selectable_label(view.kind_filter.is_none(), tr("All diffs"))
                .clicked()
            {
                view.kind_filter = None;
            }
            for k in [
                DataDiffKind::OnlyInSource,
                DataDiffKind::Modified,
                DataDiffKind::OnlyInTarget,
            ] {
                if ui
                    .selectable_label(view.kind_filter == Some(k), tr(k.label()))
                    .clicked()
                {
                    view.kind_filter = Some(k);
                }
            }
            ui.separator();
            ui.add(
                TextEdit::singleline(&mut view.filter)
                    .hint_text(tr("Filter by key or value…"))
                    .desired_width(180.0),
            );
        });
    });

    if view.show_sql_preview {
        let sync_sql = report.generate_sync_sql(
            view.include_inserts,
            view.include_updates,
            view.include_deletes,
            view.wrap_transaction,
            view.disable_fk,
        );
        TopBottomPanel::bottom(Id::new(("dc_sql_preview", tab_id)))
            .exact_height(170.0)
            .frame(frame(palette().canvas, 12, 6))
            .show_inside(ui, |ui| {
                ScrollArea::vertical()
                    .id_salt(("dc_sql_scroll", tab_id))
                    .show(ui, |ui| {
                        let mut ro = sync_sql.as_str();
                        ui.add(
                            TextEdit::multiline(&mut ro)
                                .font(TextStyle::Monospace)
                                .desired_width(ui.available_width()),
                        );
                    });
            });
    }

    if report.rows.is_empty() {
        empty(
            ui,
            Icon::Table,
            tr("Tables are identical"),
            tr("No row differences found within the loaded row limit."),
        );
        return;
    }

    let needle = view.filter.trim().to_ascii_lowercase();
    let visible: Vec<usize> = report
        .rows
        .iter()
        .enumerate()
        .filter(|(_, r)| {
            if let Some(kf) = view.kind_filter
                && r.kind != kf
            {
                return false;
            }
            if needle.is_empty() {
                return true;
            }
            r.key_display.to_ascii_lowercase().contains(&needle)
                || r.source_row.as_ref().is_some_and(|sr| {
                    sr.iter()
                        .flatten()
                        .any(|v| v.to_ascii_lowercase().contains(&needle))
                })
                || r.target_row.as_ref().is_some_and(|tr_row| {
                    tr_row
                        .iter()
                        .flatten()
                        .any(|v| v.to_ascii_lowercase().contains(&needle))
                })
        })
        .map(|(i, _)| i)
        .collect();

    // Detail field-by-field diff for selected row at bottom
    if let Some(sel) = view.selected_idx.filter(|&i| i < report.rows.len()) {
        let diff_row = &report.rows[sel];
        TopBottomPanel::bottom(Id::new(("dc_row_detail", tab_id)))
            .exact_height(155.0)
            .frame(frame(palette().canvas, 12, 6))
            .show_inside(ui, |ui| {
                ui.label(
                    text(
                        msg!(
                            "Row detail · Key: {} ({})",
                            "行差异明细 · 主键：{}（{}）",
                            diff_row.key_display,
                            tr(diff_row.kind.label())
                        ),
                        12.0,
                        palette().ink,
                    )
                    .strong(),
                );
                ui.add_space(4.0);
                ScrollArea::vertical()
                    .id_salt(("dc_row_fields", tab_id))
                    .show(ui, |ui| {
                        Grid::new(("dc_field_grid", tab_id))
                            .striped(true)
                            .spacing(vec2(14.0, 4.0))
                            .show(ui, |ui| {
                                ui.label(text(tr("Column"), 11.5, palette().muted).strong());
                                ui.label(text(tr("Source value"), 11.5, palette().muted).strong());
                                ui.label(text(tr("Target value"), 11.5, palette().muted).strong());
                                ui.end_row();
                                for (ci, col) in report.columns.iter().enumerate() {
                                    let changed = diff_row.changed_cols.contains(&ci);
                                    let sv = diff_row
                                        .source_row
                                        .as_ref()
                                        .and_then(|r| r.get(ci))
                                        .and_then(|v| v.as_deref())
                                        .unwrap_or("NULL");
                                    let tv = diff_row
                                        .target_row
                                        .as_ref()
                                        .and_then(|r| r.get(ci))
                                        .and_then(|v| v.as_deref())
                                        .unwrap_or("NULL");
                                    ui.label(
                                        text(
                                            col,
                                            12.0,
                                            if changed {
                                                palette().warn
                                            } else {
                                                palette().ink
                                            },
                                        )
                                        .monospace(),
                                    );
                                    ui.label(
                                        text(
                                            sv,
                                            12.0,
                                            if changed {
                                                palette().accent
                                            } else {
                                                palette().muted
                                            },
                                        )
                                        .monospace(),
                                    );
                                    ui.label(
                                        text(
                                            tv,
                                            12.0,
                                            if changed {
                                                palette().error
                                            } else {
                                                palette().muted
                                            },
                                        )
                                        .monospace(),
                                    );
                                    ui.end_row();
                                }
                            });
                    });
            });
    }

    ScrollArea::vertical()
        .id_salt(("dc_diff_rows", tab_id))
        .auto_shrink([false, false])
        .show_rows(ui, 28.0, visible.len(), |ui, range| {
            for pos in range {
                let idx = visible[pos];
                let row = &mut report.rows[idx];
                let selected = view.selected_idx == Some(idx);
                let bg = if selected {
                    palette().selection
                } else if pos.is_multiple_of(2) {
                    palette().surface
                } else {
                    palette().stripe
                };
                frame(bg, 12, 3).show(ui, |ui| {
                    let resp = ui
                        .horizontal(|ui| {
                            ui.checkbox(&mut row.selected, "");
                            let (tag, tbg, tfg) = match row.kind {
                                DataDiffKind::OnlyInSource => {
                                    ("+ INSERT", palette().soft, palette().accent)
                                }
                                DataDiffKind::Modified => {
                                    ("~ UPDATE", palette().warn_bg, palette().warn)
                                }
                                DataDiffKind::OnlyInTarget => {
                                    ("- DELETE", palette().error_bg, palette().error)
                                }
                            };
                            pill(ui, tag, tbg, tfg);
                            ui.add_sized(
                                [160.0, 20.0],
                                Label::new(text(&row.key_display, 12.0, palette().ink).monospace())
                                    .truncate(),
                            );
                            let summary = match row.kind {
                                DataDiffKind::Modified => {
                                    let cols: Vec<&str> = row
                                        .changed_cols
                                        .iter()
                                        .filter_map(|&ci| {
                                            report.columns.get(ci).map(String::as_str)
                                        })
                                        .collect();
                                    msg!("Changed: {}", "变更列：{}", cols.join(", "))
                                }
                                DataDiffKind::OnlyInSource => tr("Missing in target").into(),
                                DataDiffKind::OnlyInTarget => tr("Extra row in target").into(),
                            };
                            ui.label(text(summary, 11.5, palette().muted));
                        })
                        .response;
                    if resp.interact(Sense::click()).clicked() {
                        view.selected_idx = Some(idx);
                    }
                });
            }
        });
}
