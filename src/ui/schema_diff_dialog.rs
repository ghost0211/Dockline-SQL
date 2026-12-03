use super::locale::{msg, tr};
use super::{Action, Load, Session, style::*};
use crate::{
    db,
    profiles::Profile,
    schema_diff::{self, DiffKind, DiffOptions, SchemaDiffReport, SchemaSnapshot},
};
use eframe::egui::*;
use std::{
    collections::HashMap,
    sync::mpsc::{Receiver, TryRecvError},
};

pub(super) struct SchemaDiffView {
    pub source_profile: String,
    pub source_schema: String,
    pub target_profile: String,
    pub target_schema: String,
    pub options: DiffOptions,
    pub filter: String,
    pub selected_idx: Option<usize>,
    pub report: Option<SchemaDiffReport>,
    pub error: Option<String>,
    pub loading: bool,
    pub source_rx: Option<Receiver<Result<SchemaSnapshot, db::Failure>>>,
    pub target_rx: Option<Receiver<Result<SchemaSnapshot, db::Failure>>>,
    pub source_snap: Option<SchemaSnapshot>,
    pub target_snap: Option<SchemaSnapshot>,
    pub source_label: String,
    pub target_label: String,
}

impl SchemaDiffView {
    pub fn new(default_profile: String, default_schema: String) -> Self {
        Self {
            source_profile: default_profile.clone(),
            source_schema: default_schema.clone(),
            target_profile: default_profile,
            target_schema: default_schema,
            options: DiffOptions::default(),
            filter: String::new(),
            selected_idx: None,
            report: None,
            error: None,
            loading: false,
            source_rx: None,
            target_rx: None,
            source_snap: None,
            target_snap: None,
            source_label: String::new(),
            target_label: String::new(),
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
                        "Source schema load failed: {}",
                        "源库结构加载失败：{}",
                        err.display_text()
                    ));
                }
                Err(TryRecvError::Disconnected) => {
                    self.source_rx = None;
                    self.loading = false;
                    self.error = Some(tr("Source snapshot channel closed.").into());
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
                        "Target schema load failed: {}",
                        "目标库结构加载失败：{}",
                        err.display_text()
                    ));
                }
                Err(TryRecvError::Disconnected) => {
                    self.target_rx = None;
                    self.loading = false;
                    self.error = Some(tr("Target snapshot channel closed.").into());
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
            let report = schema_diff::diff_schemas(
                src,
                tgt,
                self.source_label.clone(),
                self.target_label.clone(),
                &self.options,
            );
            self.selected_idx = (!report.items.is_empty()).then_some(0);
            self.report = Some(report);
        }
    }

    fn recompute_if_loaded(&mut self) {
        if let (Some(src), Some(tgt)) = (&self.source_snap, &self.target_snap) {
            let report = schema_diff::diff_schemas(
                src,
                tgt,
                self.source_label.clone(),
                self.target_label.clone(),
                &self.options,
            );
            self.selected_idx = (!report.items.is_empty()).then_some(0);
            self.report = Some(report);
        }
    }
}

pub(super) fn show(
    ui: &mut Ui,
    tab_id: u64,
    profiles: &[Profile],
    sessions: &HashMap<String, Session>,
    view: &mut SchemaDiffView,
    actions: &mut Vec<Action>,
) {
    view.poll();

    let online_profiles: Vec<(String, String, Vec<String>)> = profiles
        .iter()
        .filter_map(|p| {
            let s = sessions.get(&p.id)?;
            s.info.as_ref()?;
            let schemas = match &s.schemas {
                Load::Ready(list) => list.clone(),
                _ => Vec::new(),
            };
            Some((p.id.clone(), p.name.clone(), schemas))
        })
        .collect();

    frame(palette().surface, 12, 8).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            ui.label(text(tr("Source"), 12.5, palette().accent).strong());
            let src_name = online_profiles
                .iter()
                .find(|(id, _, _)| id == &view.source_profile)
                .map_or("", |(_, n, _)| n.as_str());
            ComboBox::from_id_salt(("diff_src_prof", tab_id))
                .width(150.0)
                .selected_text(src_name)
                .show_ui(ui, |ui| {
                    for (id, name, _) in &online_profiles {
                        ui.selectable_value(&mut view.source_profile, id.clone(), name);
                    }
                });
            let src_schemas = online_profiles
                .iter()
                .find(|(id, _, _)| id == &view.source_profile)
                .map(|(_, _, s)| s.as_slice())
                .unwrap_or(&[]);
            ComboBox::from_id_salt(("diff_src_schema", tab_id))
                .width(140.0)
                .selected_text(&view.source_schema)
                .show_ui(ui, |ui| {
                    for s in src_schemas {
                        ui.selectable_value(&mut view.source_schema, s.clone(), s);
                    }
                });

            ui.label(text("→", 14.0, palette().muted));
            ui.label(text(tr("Target"), 12.5, palette().warn).strong());
            let tgt_name = online_profiles
                .iter()
                .find(|(id, _, _)| id == &view.target_profile)
                .map_or("", |(_, n, _)| n.as_str());
            ComboBox::from_id_salt(("diff_tgt_prof", tab_id))
                .width(150.0)
                .selected_text(tgt_name)
                .show_ui(ui, |ui| {
                    for (id, name, _) in &online_profiles {
                        ui.selectable_value(&mut view.target_profile, id.clone(), name);
                    }
                });
            let tgt_schemas = online_profiles
                .iter()
                .find(|(id, _, _)| id == &view.target_profile)
                .map(|(_, _, s)| s.as_slice())
                .unwrap_or(&[]);
            ComboBox::from_id_salt(("diff_tgt_schema", tab_id))
                .width(140.0)
                .selected_text(&view.target_schema)
                .show_ui(ui, |ui| {
                    for s in tgt_schemas {
                        ui.selectable_value(&mut view.target_schema, s.clone(), s);
                    }
                });

            let can_compare = !view.loading
                && !view.source_profile.is_empty()
                && !view.source_schema.is_empty()
                && !view.target_profile.is_empty()
                && !view.target_schema.is_empty();
            if ui
                .add_enabled_ui(can_compare, |ui| {
                    button(
                        ui,
                        Some(Icon::Refresh),
                        tr("Compare schemas"),
                        ButtonKind::Primary,
                    )
                })
                .inner
                .clicked()
            {
                view.error = None;
                view.report = None;
                view.source_snap = None;
                view.target_snap = None;
                if let (Some(src_sess), Some(tgt_sess)) = (
                    sessions.get(&view.source_profile),
                    sessions.get(&view.target_profile),
                ) {
                    match (
                        src_sess
                            .workers
                            .load_schema_snapshot_async(view.source_schema.clone()),
                        tgt_sess
                            .workers
                            .load_schema_snapshot_async(view.target_schema.clone()),
                    ) {
                        (Ok(srx), Ok(trx)) => {
                            view.source_label = format!("{src_name}.{}", view.source_schema);
                            view.target_label = format!("{tgt_name}.{}", view.target_schema);
                            view.source_rx = Some(srx);
                            view.target_rx = Some(trx);
                            view.loading = true;
                        }
                        (Err(e), _) | (_, Err(e)) => view.error = Some(e),
                    }
                }
            }
        });

        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            let mut opt_changed = false;
            opt_changed |= ui
                .checkbox(&mut view.options.ignore_definer, tr("Ignore DEFINER"))
                .changed();
            opt_changed |= ui
                .checkbox(
                    &mut view.options.ignore_auto_increment,
                    tr("Ignore AUTO_INCREMENT"),
                )
                .changed();
            opt_changed |= ui
                .checkbox(
                    &mut view.options.ignore_table_comments,
                    tr("Ignore comments"),
                )
                .changed();
            opt_changed |= ui
                .checkbox(
                    &mut view.options.include_drops,
                    tr("Include DROP statements"),
                )
                .changed();
            if opt_changed {
                view.recompute_if_loaded();
            }
            if let Some(report) = &view.report
                && !report.items.is_empty()
            {
                let migration = report.combined_sql();
                ui.separator();
                if ui
                    .add_enabled_ui(!migration.is_empty(), |ui| {
                        button(
                            ui,
                            Some(Icon::Query),
                            tr("Open migration SQL in tab"),
                            ButtonKind::Outline,
                        )
                    })
                    .inner
                    .clicked()
                {
                    actions.push(Action::OpenMigrationSql {
                        profile_id: view.target_profile.clone(),
                        schema: view.target_schema.clone(),
                        sql: migration.clone(),
                    });
                }
                if ui
                    .add_enabled_ui(!migration.is_empty(), |ui| {
                        button(ui, Some(Icon::Copy), tr("Copy SQL"), ButtonKind::Ghost)
                    })
                    .inner
                    .clicked()
                {
                    ui.ctx().copy_text(migration);
                }
            }
        });
    });

    if let Some(err) = &view.error {
        frame(palette().error_bg, 12, 8).show(ui, |ui| {
            ui.label(text(err, 12.5, palette().error));
        });
    }
    if view.loading {
        ui.centered_and_justified(|ui| {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(text(
                    tr("Loading source and target schema snapshots…"),
                    13.0,
                    palette().muted,
                ));
            });
        });
        return;
    }

    let Some(report) = &mut view.report else {
        empty(
            ui,
            Icon::Table,
            tr("Schema Diff & Migration"),
            tr(
                "Pick two connected schemas above and click Compare schemas to generate ALTER / CREATE migration SQL.",
            ),
        );
        return;
    };

    if report.items.is_empty() {
        empty(
            ui,
            Icon::Shield,
            tr("Schemas are identical"),
            tr("No structural differences were found under the active diff options."),
        );
        return;
    }

    let avail = ui.available_size();
    let left_w = (avail.x * 0.34).clamp(240.0, 380.0);
    ui.horizontal_top(|ui| {
        ui.allocate_ui(vec2(left_w, avail.y), |ui| {
            ui.add(
                TextEdit::singleline(&mut view.filter)
                    .hint_text(tr("Filter differences…"))
                    .desired_width(left_w - 8.0),
            );
            ui.add_space(4.0);
            let q = view.filter.trim().to_ascii_lowercase();
            ScrollArea::vertical()
                .id_salt(("diff_list", tab_id))
                .show(ui, |ui| {
                    for (idx, item) in report.items.iter_mut().enumerate() {
                        if !q.is_empty() && !item.name.to_ascii_lowercase().contains(&q) {
                            continue;
                        }
                        let selected = view.selected_idx == Some(idx);
                        let (tag, bg, fg) = match item.change {
                            DiffKind::Added => ("+", palette().soft, palette().accent),
                            DiffKind::Modified => ("~", palette().warn_bg, palette().warn),
                            DiffKind::Dropped => ("-", palette().error_bg, palette().error),
                        };
                        Frame::new()
                            .fill(if selected {
                                palette().selection
                            } else {
                                palette().surface
                            })
                            .stroke(Stroke::new(1.0_f32, palette().border))
                            .corner_radius(5)
                            .inner_margin(Margin::symmetric(8, 5))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.checkbox(&mut item.selected, "");
                                    pill(ui, tag, bg, fg);
                                    if ui
                                        .add(
                                            Label::new(text(&item.name, 12.5, palette().ink))
                                                .sense(Sense::click()),
                                        )
                                        .clicked()
                                    {
                                        view.selected_idx = Some(idx);
                                    }
                                });
                                ui.label(text(
                                    format!("{} · {}", item.kind.keyword(), item.summary),
                                    11.0,
                                    palette().muted,
                                ));
                            });
                        ui.add_space(3.0);
                    }
                });
        });

        ui.separator();

        let right_w = (avail.x - left_w - 24.0).max(260.0);
        ui.allocate_ui(vec2(right_w, avail.y), |ui| {
            if let Some(idx) = view.selected_idx
                && let Some(item) = report.items.get(idx)
            {
                ui.label(
                    text(
                        format!("{} `{}` · {}", item.kind.keyword(), item.name, item.summary),
                        13.5,
                        palette().ink,
                    )
                    .strong(),
                );
                ui.add_space(4.0);
                ui.label(text(tr("Generated migration SQL"), 12.0, palette().accent).strong());
                let mut mig = item.migration_sql.as_str();
                ScrollArea::vertical()
                    .id_salt(("diff_mig", tab_id, idx))
                    .max_height((avail.y * 0.35).max(110.0))
                    .show(ui, |ui| {
                        ui.add(
                            TextEdit::multiline(&mut mig)
                                .font(TextStyle::Monospace)
                                .desired_width(right_w - 14.0),
                        );
                    });
                ui.add_space(6.0);
                let half_w = ((right_w - 16.0) * 0.5).max(140.0);
                let ddl_h = (avail.y * 0.48).max(120.0);
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(half_w);
                        ui.label(text(
                            msg!("Source DDL ({})", "源库定义（{}）", report.source_label),
                            11.5,
                            palette().muted,
                        ));
                        let mut s = item.source_ddl.as_str();
                        ScrollArea::vertical()
                            .id_salt(("diff_src_ddl", tab_id, idx))
                            .max_height(ddl_h)
                            .show(ui, |ui| {
                                ui.add(
                                    TextEdit::multiline(&mut s)
                                        .font(TextStyle::Monospace)
                                        .desired_width(half_w - 10.0),
                                );
                            });
                    });
                    ui.vertical(|ui| {
                        ui.set_width(half_w);
                        ui.label(text(
                            msg!("Target DDL ({})", "目标库定义（{}）", report.target_label),
                            11.5,
                            palette().muted,
                        ));
                        let mut t = item.target_ddl.as_str();
                        ScrollArea::vertical()
                            .id_salt(("diff_tgt_ddl", tab_id, idx))
                            .max_height(ddl_h)
                            .show(ui, |ui| {
                                ui.add(
                                    TextEdit::multiline(&mut t)
                                        .font(TextStyle::Monospace)
                                        .desired_width(half_w - 10.0),
                                );
                            });
                    });
                });
            }
        });
    });
}
