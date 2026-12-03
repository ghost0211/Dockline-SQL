use super::locale::{msg, tr};
use super::style::*;
use crate::db;
use eframe::egui::*;

#[derive(Clone, Debug)]
pub(super) enum ResultDiffState {
    Rows {
        left_label: String,
        right_label: String,
        columns: Vec<String>,
        left: Vec<String>,
        right: Vec<String>,
        changed_only: bool,
    },
    Grids {
        left_label: String,
        right_label: String,
        left: db::Grid,
        right: db::Grid,
        changed_only: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RowDiffStatus {
    Same,
    Modified,
    Added,
    Removed,
}

pub(super) fn compare_grid_rows(left: &db::Grid, right: &db::Grid) -> Vec<(usize, RowDiffStatus)> {
    let max_rows = left.rows.len().max(right.rows.len());
    let mut out = Vec::with_capacity(max_rows);
    for i in 0..max_rows {
        let status = match (left.rows.get(i), right.rows.get(i)) {
            (Some(l), Some(r)) => {
                let same = l.len() == r.len()
                    && l.iter().zip(r).all(|(a, b)| match (a, b) {
                        (db::Cell::Null, db::Cell::Null) => true,
                        (db::Cell::Null, _) | (_, db::Cell::Null) => false,
                        (x, y) => x.text() == y.text(),
                    });
                if same {
                    RowDiffStatus::Same
                } else {
                    RowDiffStatus::Modified
                }
            }
            (None, Some(_)) => RowDiffStatus::Added,
            (Some(_), None) => RowDiffStatus::Removed,
            (None, None) => RowDiffStatus::Same,
        };
        out.push((i, status));
    }
    out
}

pub(super) fn show(ctx: &Context, state: &mut ResultDiffState) -> bool {
    let modal_w = (ctx.content_rect().width() - 80.0).clamp(560.0, 960.0);
    let modal_h = (ctx.content_rect().height() - 100.0).clamp(360.0, 680.0);
    let mut close = false;
    let resp = modal("result diff dialog").show(ctx, |ui| {
        ui.set_width(modal_w);
        ui.set_max_height(modal_h);
        match state {
            ResultDiffState::Rows {
                left_label,
                right_label,
                columns,
                left,
                right,
                changed_only,
            } => {
                let changed_cnt = columns
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| left.get(*i) != right.get(*i))
                    .count();
                ui.horizontal(|ui| {
                    ui.label(text(tr("Row comparison"), 17.5, palette().ink).strong());
                    pill(
                        ui,
                        &msg!(
                            "{changed_cnt} / {} fields differ",
                            "{changed_cnt} / {} 个字段不同",
                            columns.len()
                        ),
                        if changed_cnt > 0 {
                            palette().warn_bg
                        } else {
                            palette().soft
                        },
                        if changed_cnt > 0 {
                            palette().warn
                        } else {
                            palette().accent
                        },
                    );
                    ui.checkbox(changed_only, tr("Changed only"));
                });
                ui.add_space(6.0);
                ScrollArea::both()
                    .max_height(modal_h - 90.0)
                    .show(ui, |ui| {
                        Grid::new("row_diff_grid")
                            .striped(true)
                            .spacing(vec2(12.0, 6.0))
                            .show(ui, |ui| {
                                ui.label(text(tr("Column"), 12.0, palette().muted).strong());
                                ui.label(text(left_label.as_str(), 12.0, palette().muted).strong());
                                ui.label(
                                    text(right_label.as_str(), 12.0, palette().muted).strong(),
                                );
                                ui.end_row();
                                for (i, col) in columns.iter().enumerate() {
                                    let lv = left.get(i).map_or("NULL", String::as_str);
                                    let rv = right.get(i).map_or("NULL", String::as_str);
                                    let diff = lv != rv;
                                    if *changed_only && !diff {
                                        continue;
                                    }
                                    ui.label(text(col, 12.0, palette().ink).monospace());
                                    ui.label(
                                        text(
                                            lv,
                                            12.0,
                                            if diff { palette().error } else { palette().ink },
                                        )
                                        .monospace(),
                                    );
                                    ui.label(
                                        text(
                                            rv,
                                            12.0,
                                            if diff {
                                                palette().accent
                                            } else {
                                                palette().ink
                                            },
                                        )
                                        .monospace(),
                                    );
                                    ui.end_row();
                                }
                            });
                    });
            }
            ResultDiffState::Grids {
                left_label,
                right_label,
                left,
                right,
                changed_only,
            } => {
                let row_statuses = compare_grid_rows(left, right);
                let diffs = row_statuses
                    .iter()
                    .filter(|(_, s)| *s != RowDiffStatus::Same)
                    .count();
                ui.horizontal_wrapped(|ui| {
                    ui.label(text(tr("Result set comparison"), 17.5, palette().ink).strong());
                    pill(
                        ui,
                        &format!("{left_label} vs {right_label}"),
                        palette().canvas,
                        palette().muted,
                    );
                    pill(
                        ui,
                        &msg!(
                            "{diffs} / {} rows differ",
                            "{diffs} / {} 行存在差异",
                            row_statuses.len()
                        ),
                        if diffs > 0 {
                            palette().warn_bg
                        } else {
                            palette().soft
                        },
                        if diffs > 0 {
                            palette().warn
                        } else {
                            palette().accent
                        },
                    );
                    ui.checkbox(changed_only, tr("Changed only"));
                });
                ui.add_space(6.0);
                let cols: Vec<&str> = if right.columns.len() >= left.columns.len() {
                    right.columns.iter().map(String::as_str).collect()
                } else {
                    left.columns.iter().map(String::as_str).collect()
                };
                ScrollArea::both()
                    .max_height(modal_h - 94.0)
                    .show(ui, |ui| {
                        Grid::new("grid_diff_table")
                            .striped(true)
                            .spacing(vec2(10.0, 5.0))
                            .show(ui, |ui| {
                                ui.label(text("#", 12.0, palette().muted).strong());
                                ui.label(text(tr("State"), 12.0, palette().muted).strong());
                                for c in &cols {
                                    ui.label(text(*c, 12.0, palette().muted).strong());
                                }
                                ui.end_row();
                                for (row_idx, status) in row_statuses.into_iter().take(500) {
                                    if *changed_only && status == RowDiffStatus::Same {
                                        continue;
                                    }
                                    ui.label(text(
                                        (row_idx + 1).to_string(),
                                        11.5,
                                        palette().muted,
                                    ));
                                    let (tag, bg, fg) = match status {
                                        RowDiffStatus::Same => {
                                            ("=", palette().canvas, palette().muted)
                                        }
                                        RowDiffStatus::Modified => {
                                            ("~", palette().warn_bg, palette().warn)
                                        }
                                        RowDiffStatus::Added => {
                                            ("+", palette().soft, palette().accent)
                                        }
                                        RowDiffStatus::Removed => {
                                            ("-", palette().error_bg, palette().error)
                                        }
                                    };
                                    pill(ui, tag, bg, fg);
                                    for c_idx in 0..cols.len() {
                                        let lcell = left
                                            .rows
                                            .get(row_idx)
                                            .and_then(|r| r.get(c_idx))
                                            .map(db::Cell::text);
                                        let rcell = right
                                            .rows
                                            .get(row_idx)
                                            .and_then(|r| r.get(c_idx))
                                            .map(db::Cell::text);
                                        if lcell == rcell {
                                            ui.label(
                                                text(rcell.unwrap_or("NULL"), 11.5, palette().ink)
                                                    .monospace(),
                                            );
                                        } else {
                                            let display = format!(
                                                "{} -> {}",
                                                lcell.unwrap_or("∅"),
                                                rcell.unwrap_or("∅")
                                            );
                                            ui.label(
                                                text(display, 11.5, palette().warn).monospace(),
                                            );
                                        }
                                    }
                                    ui.end_row();
                                }
                            });
                    });
            }
        }
        ui.add_space(8.0);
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

    #[test]
    fn compares_two_grids_identifying_same_modified_and_added_rows() {
        let g1 = db::Grid {
            columns: vec!["id".into(), "name".into()],
            column_meta: vec![],
            rows: vec![
                vec![db::Cell::Text("1".into()), db::Cell::Text("Alice".into())],
                vec![db::Cell::Text("2".into()), db::Cell::Text("Bob".into())],
            ],
            total_rows: 2,
            truncated_cells: false,
            more_rows: false,
        };
        let g2 = db::Grid {
            columns: vec!["id".into(), "name".into()],
            column_meta: vec![],
            rows: vec![
                vec![db::Cell::Text("1".into()), db::Cell::Text("Alice".into())],
                vec![db::Cell::Text("2".into()), db::Cell::Text("Robert".into())],
                vec![db::Cell::Text("3".into()), db::Cell::Text("Carol".into())],
            ],
            total_rows: 3,
            truncated_cells: false,
            more_rows: false,
        };
        let diff = compare_grid_rows(&g1, &g2);
        assert_eq!(diff[0].1, RowDiffStatus::Same);
        assert_eq!(diff[1].1, RowDiffStatus::Modified);
        assert_eq!(diff[2].1, RowDiffStatus::Added);
    }
}
