use super::locale::{msg, tr};
use super::style::*;
use crate::db;
use eframe::egui::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum ChartKind {
    #[default]
    Bar,
    Line,
    Pie,
}

impl ChartKind {
    pub const ALL: [Self; 3] = [Self::Bar, Self::Line, Self::Pie];

    pub fn label(self) -> &'static str {
        match self {
            Self::Bar => "Bar chart",
            Self::Line => "Line chart",
            Self::Pie => "Pie chart",
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct ChartState {
    pub kind: ChartKind,
    pub label_col: usize,
    pub value_col: usize,
    pub max_points: usize,
    pub initialized_for_cols: usize,
}

impl Default for ChartState {
    fn default() -> Self {
        Self {
            kind: ChartKind::Bar,
            label_col: 0,
            value_col: 1,
            max_points: 40,
            initialized_for_cols: 0,
        }
    }
}

impl ChartState {
    fn sync_columns(&mut self, grid: &db::Grid) {
        if grid.columns.is_empty() {
            return;
        }
        if self.initialized_for_cols != grid.columns.len() {
            self.initialized_for_cols = grid.columns.len();
            self.label_col = grid
                .column_meta
                .iter()
                .position(|m| !m.is_numeric)
                .unwrap_or(0);
            self.value_col = grid
                .column_meta
                .iter()
                .enumerate()
                .find(|(i, m)| *i != self.label_col && m.is_numeric)
                .map(|(i, _)| i)
                .or_else(|| {
                    (0..grid.columns.len()).find(|&c| {
                        c != self.label_col
                            && grid
                                .rows
                                .first()
                                .and_then(|r| r.get(c))
                                .is_some_and(|cell| cell.text().trim().parse::<f64>().is_ok())
                    })
                })
                .unwrap_or(0);
        }
        self.label_col = self.label_col.min(grid.columns.len().saturating_sub(1));
        self.value_col = self.value_col.min(grid.columns.len().saturating_sub(1));
    }
}

const CHART_PALETTE: [u32; 8] = [
    0x14B8A6, 0x3B82F6, 0x8B5CF6, 0xF59E0B, 0xEF4444, 0x10B981, 0xEC4899, 0x06B6D4,
];

pub(super) fn extract_series(
    grid: &db::Grid,
    label_col: usize,
    value_col: usize,
    max_points: usize,
) -> Vec<(String, f64)> {
    let mut out = Vec::new();
    for (idx, row) in grid.rows.iter().take(max_points).enumerate() {
        let Some(val_cell) = row.get(value_col) else {
            continue;
        };
        if matches!(val_cell, db::Cell::Null) {
            continue;
        }
        let Ok(v) = val_cell.text().trim().parse::<f64>() else {
            continue;
        };
        if !v.is_finite() {
            continue;
        }
        let label = row
            .get(label_col)
            .map(|c| {
                let t = c.text();
                if t.chars().count() > 22 {
                    format!("{}…", t.chars().take(21).collect::<String>())
                } else {
                    t.to_owned()
                }
            })
            .unwrap_or_else(|| format!("#{}", idx + 1));
        out.push((label, v));
    }
    out
}

pub(super) fn show(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    grid: &db::Grid,
    state: &mut ChartState,
) {
    state.sync_columns(grid);
    if grid.columns.is_empty() || grid.rows.is_empty() {
        ui.label(text(tr("No data to visualize."), 12.5, palette().muted));
        return;
    }

    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 4.0);
        for kind in ChartKind::ALL {
            ui.selectable_value(&mut state.kind, kind, tr(kind.label()));
        }
        ui.separator();
        ui.label(text(tr("X / Label"), 12.0, palette().muted));
        ComboBox::from_id_salt((&id_salt, "chart_x"))
            .width(130.0)
            .selected_text(grid.columns.get(state.label_col).map_or("", String::as_str))
            .show_ui(ui, |ui| {
                for (i, col) in grid.columns.iter().enumerate() {
                    ui.selectable_value(&mut state.label_col, i, col);
                }
            });
        ui.label(text(tr("Y / Value"), 12.0, palette().muted));
        ComboBox::from_id_salt((&id_salt, "chart_y"))
            .width(130.0)
            .selected_text(grid.columns.get(state.value_col).map_or("", String::as_str))
            .show_ui(ui, |ui| {
                for (i, col) in grid.columns.iter().enumerate() {
                    ui.selectable_value(&mut state.value_col, i, col);
                }
            });
        ui.label(text(tr("Max items"), 12.0, palette().muted));
        ComboBox::from_id_salt((&id_salt, "chart_max"))
            .width(64.0)
            .selected_text(state.max_points.to_string())
            .show_ui(ui, |ui| {
                for n in [15, 30, 50, 100, 200] {
                    ui.selectable_value(&mut state.max_points, n, n.to_string());
                }
            });
    });
    ui.add_space(4.0);

    let data = extract_series(grid, state.label_col, state.value_col, state.max_points);
    if data.is_empty() {
        ui.label(text(
            tr("Selected Y column has no numeric values to plot."),
            12.5,
            palette().muted,
        ));
        return;
    }

    let avail = ui.available_size();
    let canvas_size = vec2(avail.x.max(240.0), avail.y.max(180.0));
    let (rect, resp) = ui.allocate_exact_size(canvas_size, Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4, palette().surface);
    painter.rect_stroke(
        rect,
        4,
        Stroke::new(1.0_f32, palette().border),
        StrokeKind::Inside,
    );
    let hover_pos = resp.hover_pos();

    match state.kind {
        ChartKind::Bar | ChartKind::Line => {
            let pad_left = 68.0;
            let pad_right = 20.0;
            let pad_top = 18.0;
            let pad_bottom = 36.0;
            let plot = Rect::from_min_max(
                pos2(rect.left() + pad_left, rect.top() + pad_top),
                pos2(
                    (rect.right() - pad_right).max(rect.left() + pad_left + 40.0),
                    (rect.bottom() - pad_bottom).max(rect.top() + pad_top + 40.0),
                ),
            );
            let min_val = data.iter().map(|(_, v)| *v).fold(0.0_f64, f64::min);
            let max_val = data.iter().map(|(_, v)| *v).fold(0.0_f64, f64::max);
            let span = (max_val - min_val).max(1e-9);
            let map_y = |v: f64| -> f32 {
                let norm = ((v - min_val) / span) as f32;
                plot.bottom() - norm * plot.height()
            };

            // Horizontal gridlines & Y labels
            for step in 0..=4 {
                let t = step as f64 / 4.0;
                let v = min_val + span * t;
                let y = map_y(v);
                painter.hline(plot.x_range(), y, Stroke::new(1.0_f32, palette().border));
                let tick = if v.abs() >= 1_000_000.0 {
                    format!("{:.1}M", v / 1_000_000.0)
                } else if v.abs() >= 1_000.0 {
                    format!("{:.1}K", v / 1_000.0)
                } else if (v - v.round()).abs() < 1e-4 {
                    format!("{:.0}", v)
                } else {
                    format!("{:.2}", v)
                };
                painter.text(
                    pos2(plot.left() - 6.0, y),
                    Align2::RIGHT_CENTER,
                    tick,
                    FontId::monospace(10.5),
                    palette().muted,
                );
            }

            let zero_y = map_y(0.0).clamp(plot.top(), plot.bottom());
            let count = data.len();
            let step_w = plot.width() / count as f32;
            let mut hovered_tip: Option<(Pos2, String)> = None;

            if state.kind == ChartKind::Bar {
                let bar_w = (step_w * 0.68).clamp(3.0, 44.0);
                for (i, (label, val)) in data.iter().enumerate() {
                    let cx = plot.left() + step_w * (i as f32 + 0.5);
                    let vy = map_y(*val);
                    let bar = Rect::from_min_max(
                        pos2(cx - bar_w * 0.5, vy.min(zero_y)),
                        pos2(cx + bar_w * 0.5, vy.max(zero_y).max(vy.min(zero_y) + 1.5)),
                    );
                    let is_hot = hover_pos.is_some_and(|p| {
                        p.x >= cx - step_w * 0.5
                            && p.x <= cx + step_w * 0.5
                            && plot.y_range().contains(p.y)
                    });
                    let col = if is_hot {
                        palette().primary_hover
                    } else {
                        palette().accent
                    };
                    painter.rect_filled(bar, 2.0, col);
                    if is_hot && let Some(hp) = hover_pos {
                        hovered_tip = Some((hp, format!("{label}: {val}")));
                    }
                }
            } else {
                let mut pts = Vec::with_capacity(count);
                for (i, (label, val)) in data.iter().enumerate() {
                    let cx = if count == 1 {
                        plot.center().x
                    } else {
                        plot.left() + (i as f32 / (count - 1) as f32) * plot.width()
                    };
                    let cy = map_y(*val);
                    let pt = pos2(cx, cy);
                    pts.push(pt);
                    if hover_pos.is_some_and(|p| p.distance(pt) <= 14.0)
                        && let Some(hp) = hover_pos
                    {
                        hovered_tip = Some((hp, format!("{label}: {val}")));
                    }
                }
                if pts.len() >= 2 {
                    painter.add(Shape::line(
                        pts.clone(),
                        Stroke::new(2.0_f32, palette().accent),
                    ));
                }
                for pt in &pts {
                    painter.circle_filled(*pt, 3.2, palette().accent);
                }
            }

            // Sparse X labels so they don't overlap
            let label_stride = (count / ((plot.width() / 76.0).max(1.0) as usize)).max(1);
            for (i, (label, _)) in data.iter().enumerate().step_by(label_stride) {
                let cx = plot.left() + step_w * (i as f32 + 0.5);
                let short: String = label.chars().take(10).collect();
                painter.text(
                    pos2(cx, plot.bottom() + 14.0),
                    Align2::CENTER_CENTER,
                    short,
                    FontId::proportional(10.5),
                    palette().muted,
                );
            }
            if let Some((hp, tip)) = hovered_tip {
                paint_tooltip(&painter, rect, hp, &tip);
            }
        }
        ChartKind::Pie => {
            let positive: Vec<(&str, f64)> = data
                .iter()
                .filter(|(_, v)| *v > 0.0)
                .map(|(l, v)| (l.as_str(), *v))
                .collect();
            let sum: f64 = positive.iter().map(|(_, v)| *v).sum();
            if positive.is_empty() || sum <= 0.0 {
                painter.text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    tr("Pie chart requires positive values."),
                    FontId::proportional(12.5),
                    palette().muted,
                );
                return;
            }
            let legend_w = (rect.width() * 0.36).clamp(130.0, 240.0);
            let pie_area = Rect::from_min_max(
                rect.min + vec2(12.0, 12.0),
                pos2(rect.right() - legend_w - 12.0, rect.bottom() - 12.0),
            );
            let radius = (pie_area.width().min(pie_area.height()) * 0.44).max(32.0);
            let center = pie_area.center();
            let mut angle = -std::f32::consts::FRAC_PI_2;
            let mut hovered_tip: Option<(Pos2, String)> = None;

            for (i, (label, val)) in positive.iter().take(12).enumerate() {
                let frac = (*val / sum) as f32;
                let sweep = frac * std::f32::consts::TAU;
                let end_angle = angle + sweep;
                let steps = ((sweep * 24.0).ceil() as usize).clamp(4, 64);
                let mut pts = Vec::with_capacity(steps + 2);
                pts.push(center);
                for s in 0..=steps {
                    let a = angle + sweep * (s as f32 / steps as f32);
                    pts.push(center + vec2(a.cos() * radius, a.sin() * radius));
                }
                let col = rgb(CHART_PALETTE[i % CHART_PALETTE.len()]);
                painter.add(Shape::convex_polygon(
                    pts,
                    col,
                    Stroke::new(1.0_f32, palette().surface),
                ));

                if let Some(hp) = hover_pos {
                    let d = hp - center;
                    if d.length() <= radius {
                        let mut ha = d.y.atan2(d.x);
                        if ha < -std::f32::consts::FRAC_PI_2 {
                            ha += std::f32::consts::TAU;
                        }
                        if ha >= angle && ha <= end_angle {
                            hovered_tip = Some((
                                hp,
                                msg!(
                                    "{label}: {val} ({:.1}%)",
                                    "{label}：{val}（{:.1}%）",
                                    frac * 100.0
                                ),
                            ));
                        }
                    }
                }

                // Legend entry
                let ly = rect.top() + 18.0 + (i as f32) * 19.0;
                if ly < rect.bottom() - 14.0 {
                    let lx = rect.right() - legend_w;
                    painter.rect_filled(
                        Rect::from_min_size(pos2(lx, ly - 5.0), vec2(10.0, 10.0)),
                        2.0,
                        col,
                    );
                    painter.text(
                        pos2(lx + 16.0, ly),
                        Align2::LEFT_CENTER,
                        format!("{label} ({:.1}%)", frac * 100.0),
                        FontId::proportional(11.0),
                        palette().ink,
                    );
                }
                angle = end_angle;
            }
            if let Some((hp, tip)) = hovered_tip {
                paint_tooltip(&painter, rect, hp, &tip);
            }
        }
    }
}

fn paint_tooltip(painter: &Painter, bounds: Rect, pos: Pos2, text: &str) {
    let galley = painter.layout_no_wrap(text.to_owned(), FontId::proportional(11.5), palette().ink);
    let size = galley.size() + vec2(12.0, 8.0);
    let min_x = (pos.x + 10.0)
        .min(bounds.right() - size.x - 6.0)
        .max(bounds.left() + 4.0);
    let min_y = (pos.y - size.y - 6.0).max(bounds.top() + 4.0);
    let tip_rect = Rect::from_min_size(pos2(min_x, min_y), size);
    painter.rect(
        tip_rect,
        4,
        palette().surface,
        Stroke::new(1.0_f32, palette().accent),
        StrokeKind::Inside,
    );
    painter.galley(tip_rect.min + vec2(6.0, 4.0), galley, palette().ink);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_numeric_series_skipping_nulls_and_non_numeric() {
        let grid = db::Grid {
            columns: vec!["day".into(), "sales".into()],
            column_meta: vec![],
            rows: vec![
                vec![db::Cell::Text("Mon".into()), db::Cell::Text("120.5".into())],
                vec![db::Cell::Text("Tue".into()), db::Cell::Null],
                vec![db::Cell::Text("Wed".into()), db::Cell::Text("bad".into())],
                vec![db::Cell::Text("Thu".into()), db::Cell::Text("300".into())],
            ],
            total_rows: 4,
            truncated_cells: false,
            more_rows: false,
        };
        let series = extract_series(&grid, 0, 1, 10);
        assert_eq!(series.len(), 2);
        assert_eq!(series[0].0, "Mon");
        assert!((series[0].1 - 120.5).abs() < 1e-6);
        assert_eq!(series[1].0, "Thu");
        assert!((series[1].1 - 300.0).abs() < 1e-6);
    }
}
