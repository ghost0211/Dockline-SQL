use super::locale::{msg, tr};
use super::{Action, style::*};
use crate::explain::{ExplainNode, ExplainPlan, PlanSeverity};
use eframe::egui::*;

#[derive(Default)]
pub(super) struct ExplainTabState {
    pub sql: String,
    pub plan: Option<Result<ExplainPlan, String>>,
    pub loading: bool,
    pub show_raw: bool,
    pub rx: Option<std::sync::mpsc::Receiver<Result<ExplainPlan, crate::db::Failure>>>,
}

impl ExplainTabState {
    pub fn poll(&mut self) {
        let Some(rx) = &self.rx else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(plan)) => {
                self.rx = None;
                self.loading = false;
                self.plan = Some(Ok(plan));
            }
            Ok(Err(err)) => {
                self.rx = None;
                self.loading = false;
                self.plan = Some(Err(err.display_text()));
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.rx = None;
                self.loading = false;
                self.plan = Some(Err(tr("EXPLAIN request ended unexpectedly.").into()));
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
    }
}

pub(super) fn show(
    ui: &mut Ui,
    tab_id: u64,
    state: &mut ExplainTabState,
    online: bool,
    actions: &mut Vec<Action>,
) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
        if ui
            .add_enabled(online && !state.loading, Button::new(tr("EXPLAIN JSON")))
            .clicked()
        {
            actions.push(Action::VisualExplain {
                tab: tab_id,
                analyze: false,
            });
        }
        if ui
            .add_enabled(online && !state.loading, Button::new(tr("EXPLAIN ANALYZE")))
            .on_hover_text(tr(
                "Executes the SELECT query on MySQL to measure actual runtime and row counts",
            ))
            .clicked()
        {
            actions.push(Action::VisualExplain {
                tab: tab_id,
                analyze: true,
            });
        }
        if let Some(Ok(plan)) = &state.plan {
            if let Some(cost) = plan.total_cost {
                pill(
                    ui,
                    &msg!("Total cost: {cost:.2}", "预估总代价：{cost:.2}"),
                    palette().soft,
                    palette().accent,
                );
            }
            ui.checkbox(&mut state.show_raw, tr("Raw output"));
            if button(
                ui,
                Some(Icon::Sparkles),
                tr("Optimize with AI"),
                ButtonKind::Primary,
            )
            .clicked()
            {
                let prompt = plan.summary_for_ai(&state.sql);
                actions.push(Action::AiOptimizeExplain {
                    tab: tab_id,
                    prompt,
                });
            }
        }
    });
    ui.add_space(4.0);

    if state.loading {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(text(tr("Analyzing execution plan…"), 12.5, palette().muted));
        });
        return;
    }
    let Some(res) = &state.plan else {
        ui.label(text(
            tr("Click 'EXPLAIN JSON' or 'EXPLAIN ANALYZE' (or press Ctrl+E) to inspect the visual execution plan."),
            12.5,
            palette().muted,
        ));
        return;
    };
    let plan = match res {
        Ok(p) => p,
        Err(err) => {
            frame(palette().error_bg, 10, 8)
                .corner_radius(6)
                .show(ui, |ui| {
                    ui.label(text(err, 12.5, palette().error));
                });
            return;
        }
    };

    if !plan.warnings.is_empty() {
        frame(palette().warn_bg, 10, 6)
            .corner_radius(6)
            .show(ui, |ui| {
                ui.label(text(tr("Detected performance hotspots"), 12.0, palette().warn).strong());
                for w in &plan.warnings {
                    ui.label(text(format!("• {w}"), 11.5, palette().ink));
                }
            });
        ui.add_space(6.0);
    }

    ScrollArea::both()
        .id_salt(("explain_tree_scroll", tab_id))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if state.show_raw {
                let mut raw = plan.raw_text.as_str();
                ui.add(
                    TextEdit::multiline(&mut raw)
                        .font(TextStyle::Monospace)
                        .desired_width(ui.available_width()),
                );
            } else {
                paint_node(ui, &plan.root, 0);
            }
        });
}

fn severity_colors(sev: PlanSeverity) -> (Color32, Color32) {
    match sev {
        PlanSeverity::Bad => (palette().error_bg, palette().error),
        PlanSeverity::Warn => (palette().warn_bg, palette().warn),
        PlanSeverity::Good => (palette().soft, palette().accent),
        PlanSeverity::Info => (palette().canvas, palette().muted),
    }
}

fn paint_node(ui: &mut Ui, node: &ExplainNode, depth: usize) {
    let indent = (depth as f32) * 20.0;
    let (badge_bg, badge_fg) = severity_colors(node.severity);
    let border_col = match node.severity {
        PlanSeverity::Bad => palette().error,
        PlanSeverity::Warn => palette().warn,
        PlanSeverity::Good => palette().accent,
        PlanSeverity::Info => palette().border,
    };

    ui.horizontal(|ui| {
        if indent > 0.0 {
            ui.add_space(indent);
        }
        Frame::new()
            .fill(palette().surface)
            .stroke(Stroke::new(1.0_f32, border_col))
            .corner_radius(6)
            .inner_margin(Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.set_min_width((ui.available_width() - 12.0).clamp(240.0, 760.0));
                ui.horizontal_wrapped(|ui| {
                    ui.label(text(&node.title, 13.0, palette().ink).strong());
                    if let Some(acc) = &node.access_type {
                        pill(ui, acc, badge_bg, badge_fg);
                    }
                    if let Some(key) = &node.key {
                        pill(ui, &format!("KEY: {key}"), palette().soft, palette().accent);
                    }
                    if let Some(rows) = node.rows_examined {
                        pill(
                            ui,
                            &msg!("rows: {rows}", "扫描行：{rows}"),
                            palette().canvas,
                            palette().muted,
                        );
                    }
                    if let Some(f) = node.filtered {
                        pill(
                            ui,
                            &format!("filtered: {f:.1}%"),
                            palette().canvas,
                            palette().muted,
                        );
                    }
                    if let Some(cost) = node.cost {
                        pill(
                            ui,
                            &format!("cost: {cost:.2}"),
                            palette().canvas,
                            palette().muted,
                        );
                    }
                    if let Some(ms) = node.actual_time_ms {
                        pill(
                            ui,
                            &format!("actual: {ms:.2} ms"),
                            palette().soft,
                            palette().ink,
                        );
                    }
                    if let Some(arows) = node.actual_rows {
                        pill(
                            ui,
                            &format!("actual rows: {arows}"),
                            palette().canvas,
                            palette().ink,
                        );
                    }
                    if let Some(loops) = node.loops
                        && loops > 1
                    {
                        pill(
                            ui,
                            &format!("loops: {loops}"),
                            palette().warn_bg,
                            palette().warn,
                        );
                    }
                });
                if !node.extra_flags.is_empty() || !node.used_key_parts.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        for flag in &node.extra_flags {
                            let is_bad = flag.contains("filesort") || flag.contains("temporary");
                            pill(
                                ui,
                                flag,
                                if is_bad {
                                    palette().warn_bg
                                } else {
                                    palette().canvas
                                },
                                if is_bad {
                                    palette().warn
                                } else {
                                    palette().muted
                                },
                            );
                        }
                        if !node.used_key_parts.is_empty() {
                            ui.label(text(
                                format!("key_parts: {}", node.used_key_parts.join(", ")),
                                11.5,
                                palette().muted,
                            ));
                        }
                    });
                }
                if !node.possible_keys.is_empty() && node.key.is_none() {
                    ui.label(text(
                        format!("possible_keys: {}", node.possible_keys.join(", ")),
                        11.5,
                        palette().warn,
                    ));
                }
                if let Some(cond) = &node.attached_condition {
                    ui.label(text(format!("WHERE: {cond}"), 11.5, palette().muted).monospace());
                } else if !node.subtitle.is_empty() && node.key.is_none() {
                    ui.label(text(&node.subtitle, 11.5, palette().muted));
                }
            });
    });
    ui.add_space(4.0);
    for child in &node.children {
        paint_node(ui, child, depth + 1);
    }
}
