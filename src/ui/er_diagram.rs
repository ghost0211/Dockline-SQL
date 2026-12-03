use super::locale::{msg, tr};
use super::{Action, Load, style::*};
use crate::db::{self, SchemaErData, SchemaObject};
use eframe::egui::*;
use std::{
    collections::{HashMap, HashSet},
    sync::mpsc::{Receiver, TryRecvError},
};

#[derive(Clone, Debug)]
pub(super) struct ErEdge {
    pub from_table: String,
    pub from_col: String,
    pub to_table: String,
    pub to_col: String,
    pub label: String,
    pub inferred: bool,
}

pub(super) struct ErDiagramView {
    pub schema: String,
    pub data: Load<SchemaErData>,
    pub rx: Option<Receiver<Result<SchemaErData, db::Failure>>>,
    pub positions: HashMap<String, Pos2>,
    pub pan: Vec2,
    pub zoom: f32,
    pub show_inferred: bool,
    pub search: String,
    pub dragging_table: Option<String>,
    pub hovered_table: Option<String>,
    pub notice: Option<String>,
}

impl ErDiagramView {
    pub fn new(schema: String, rx: Receiver<Result<SchemaErData, db::Failure>>) -> Self {
        Self {
            schema,
            data: Load::Loading,
            rx: Some(rx),
            positions: HashMap::new(),
            pan: vec2(24.0, 24.0),
            zoom: 1.0,
            show_inferred: true,
            search: String::new(),
            dragging_table: None,
            hovered_table: None,
            notice: None,
        }
    }

    pub fn poll(&mut self) {
        let Some(rx) = &self.rx else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(er)) => {
                self.rx = None;
                self.auto_layout(&er);
                self.data = Load::Ready(er);
            }
            Ok(Err(err)) => {
                self.rx = None;
                self.data = Load::Error(err.display_text());
            }
            Err(TryRecvError::Disconnected) => {
                self.rx = None;
                self.data = Load::Error(tr("ER metadata load stopped unexpectedly.").into());
            }
            Err(TryRecvError::Empty) => {}
        }
    }

    pub fn auto_layout(&mut self, er: &SchemaErData) {
        self.positions.clear();
        let cols_per_row = ((er.tables.len() as f32).sqrt().ceil() as usize).clamp(1, 5);
        let card_w = 240.0;
        let gap_x = 56.0;
        let gap_y = 48.0;
        let mut row_y = 24.0_f32;
        for chunk in er.tables.chunks(cols_per_row) {
            let mut max_h = 120.0_f32;
            for (c_idx, tbl) in chunk.iter().enumerate() {
                let h = card_height(tbl.columns.len());
                max_h = max_h.max(h);
                let x = 24.0 + c_idx as f32 * (card_w + gap_x);
                self.positions.insert(tbl.name.clone(), pos2(x, row_y));
            }
            row_y += max_h + gap_y;
        }
    }
}

fn card_height(col_count: usize) -> f32 {
    let shown = col_count.min(14);
    32.0 + shown as f32 * 18.0 + if col_count > 14 { 18.0 } else { 8.0 }
}

pub(super) fn collect_edges(er: &SchemaErData, include_inferred: bool) -> Vec<ErEdge> {
    let mut edges = Vec::new();
    let mut existing_pairs: HashSet<(String, String, String)> = HashSet::new();
    for fk in &er.foreign_keys {
        let from_col = fk.columns.first().cloned().unwrap_or_default();
        let to_col = fk.referenced_columns.first().cloned().unwrap_or_default();
        existing_pairs.insert((
            fk.table.to_ascii_lowercase(),
            from_col.to_ascii_lowercase(),
            fk.referenced_table.to_ascii_lowercase(),
        ));
        edges.push(ErEdge {
            from_table: fk.table.clone(),
            from_col,
            to_table: fk.referenced_table.clone(),
            to_col,
            label: fk.name.clone(),
            inferred: false,
        });
    }
    if include_inferred {
        let table_map: HashMap<String, &db::ErTableInfo> = er
            .tables
            .iter()
            .map(|t| (t.name.to_ascii_lowercase(), t))
            .collect();
        for tbl in &er.tables {
            for col in &tbl.columns {
                let lower = col.name.to_ascii_lowercase();
                let Some(stem) = lower.strip_suffix("_id") else {
                    continue;
                };
                if stem.is_empty() {
                    continue;
                }
                let target = table_map
                    .get(stem)
                    .or_else(|| table_map.get(&format!("{stem}s")))
                    .or_else(|| table_map.get(&format!("{stem}es")))
                    .copied();
                let Some(target) = target else {
                    continue;
                };
                if target.name.eq_ignore_ascii_case(&tbl.name) {
                    continue;
                }
                let pk = target
                    .columns
                    .iter()
                    .find(|c| c.is_primary_key)
                    .or_else(|| {
                        target
                            .columns
                            .iter()
                            .find(|c| c.name.eq_ignore_ascii_case("id"))
                    });
                let Some(pk) = pk else {
                    continue;
                };
                let key = (
                    tbl.name.to_ascii_lowercase(),
                    lower,
                    target.name.to_ascii_lowercase(),
                );
                if existing_pairs.insert(key) {
                    edges.push(ErEdge {
                        from_table: tbl.name.clone(),
                        from_col: col.name.clone(),
                        to_table: target.name.clone(),
                        to_col: pk.name.clone(),
                        label: "inferred".into(),
                        inferred: true,
                    });
                }
            }
        }
    }
    edges
}

pub(super) fn to_mermaid(er: &SchemaErData, include_inferred: bool) -> String {
    let mut out = String::from("erDiagram\n");
    for tbl in &er.tables {
        out.push_str(&format!("    {} {{\n", sanitize_mermaid_id(&tbl.name)));
        for col in &tbl.columns {
            let ty = col
                .column_type
                .split('(')
                .next()
                .unwrap_or("varchar")
                .replace(' ', "_");
            let pk = if col.is_primary_key { " PK" } else { "" };
            out.push_str(&format!(
                "        {ty} {}{pk}\n",
                sanitize_mermaid_id(&col.name)
            ));
        }
        out.push_str("    }\n");
    }
    for edge in collect_edges(er, include_inferred) {
        let rel = if edge.inferred { "}o..||" } else { "}o--||" };
        let desc = if edge.to_col.is_empty() {
            edge.from_col.clone()
        } else {
            format!("{} -> {}", edge.from_col, edge.to_col)
        };
        out.push_str(&format!(
            "    {} {rel} {} : \"{}\"\n",
            sanitize_mermaid_id(&edge.from_table),
            sanitize_mermaid_id(&edge.to_table),
            desc
        ));
    }
    out
}

fn sanitize_mermaid_id(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

pub(super) fn to_svg(
    er: &SchemaErData,
    positions: &HashMap<String, Pos2>,
    include_inferred: bool,
) -> String {
    let card_w = 240.0_f32;
    let mut max_x = 600.0_f32;
    let mut max_y = 400.0_f32;
    for tbl in &er.tables {
        if let Some(pos) = positions.get(&tbl.name) {
            max_x = max_x.max(pos.x + card_w + 48.0);
            max_y = max_y.max(pos.y + card_height(tbl.columns.len()) + 48.0);
        }
    }
    let esc = |s: &str| {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
    };
    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{:.0}\" height=\"{:.0}\" viewBox=\"0 0 {:.0} {:.0}\">\n<title>ER Diagram: {}</title>\n",
        max_x,
        max_y,
        max_x,
        max_y,
        esc(&er.schema)
    );
    svg.push_str("<rect width=\"100%\" height=\"100%\" fill=\"#0f172a\"/>\n");
    for edge in collect_edges(er, include_inferred) {
        let (Some(a), Some(b)) = (
            positions.get(&edge.from_table),
            positions.get(&edge.to_table),
        ) else {
            continue;
        };
        let x1 = a.x + card_w;
        let y1 = a.y + 40.0;
        let x2 = b.x;
        let _ = &edge.label;
        let y2 = b.y + 40.0;
        let mx = (x1 + x2) * 0.5;
        let dash = if edge.inferred {
            " stroke-dasharray=\"5,4\" stroke=\"#64748b\""
        } else {
            " stroke=\"#2dd4bf\""
        };
        svg.push_str(&format!(
            "<path d=\"M {x1:.1} {y1:.1} C {mx:.1} {y1:.1}, {mx:.1} {y2:.1}, {x2:.1} {y2:.1}\" fill=\"none\" stroke-width=\"1.6\"{dash}/>\n"
        ));
    }
    for tbl in &er.tables {
        let Some(pos) = positions.get(&tbl.name) else {
            continue;
        };
        let h = card_height(tbl.columns.len());
        svg.push_str(&format!(
            "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{card_w:.1}\" height=\"{h:.1}\" rx=\"6\" fill=\"#1e293b\" stroke=\"#334155\"/>\n",
            pos.x, pos.y
        ));
        svg.push_str(&format!(
            "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{card_w:.1}\" height=\"28\" rx=\"6\" fill=\"#0f766e\"/>\n",
            pos.x, pos.y
        ));
        svg.push_str(&format!(
            "<text x=\"{:.1}\" y=\"{:.1}\" fill=\"#f8fafc\" font-family=\"Segoe UI,sans-serif\" font-size=\"13\" font-weight=\"bold\">{}</text>\n",
            pos.x + 10.0,
            pos.y + 18.0,
            esc(&tbl.name)
        ));
        for (i, col) in tbl.columns.iter().take(14).enumerate() {
            let cy = pos.y + 44.0 + i as f32 * 18.0;
            let prefix = if col.is_primary_key { "PK " } else { "" };
            svg.push_str(&format!(
                "<text x=\"{:.1}\" y=\"{cy:.1}\" fill=\"#e2e8f0\" font-family=\"Consolas,monospace\" font-size=\"11\">{}{}</text>\n",
                pos.x + 10.0,
                prefix,
                esc(&col.name)
            ));
            svg.push_str(&format!(
                "<text x=\"{:.1}\" y=\"{cy:.1}\" text-anchor=\"end\" fill=\"#94a3b8\" font-family=\"Consolas,monospace\" font-size=\"10.5\">{}</text>\n",
                pos.x + card_w - 10.0,
                esc(&col.column_type)
            ));
        }
    }
    svg.push_str("</svg>\n");
    svg
}

pub(super) fn show(
    ui: &mut Ui,
    tab_id: u64,
    profile_id: Option<&str>,
    view: &mut ErDiagramView,
    actions: &mut Vec<Action>,
) {
    view.poll();

    frame(palette().surface, 12, 8).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 4.0);
            ui.label(
                text(
                    msg!("ER Diagram · {}", "ER 关系图 · {}", view.schema),
                    14.0,
                    palette().ink,
                )
                .strong(),
            );
            ui.add(
                TextEdit::singleline(&mut view.search)
                    .hint_text(tr("Locate table…"))
                    .desired_width(160.0),
            );
            ui.checkbox(&mut view.show_inferred, tr("Inferred *_id relations"));
            if button(ui, None, tr("Auto layout"), ButtonKind::Outline).clicked()
                && let Load::Ready(er) = &view.data
            {
                let er_clone = er.clone();
                view.auto_layout(&er_clone);
                view.pan = vec2(24.0, 24.0);
                view.zoom = 1.0;
            }
            if button(ui, None, "−", ButtonKind::Ghost).clicked() {
                view.zoom = (view.zoom - 0.15).clamp(0.35, 2.0);
            }
            ui.label(text(
                format!("{:.0}%", view.zoom * 100.0),
                12.0,
                palette().muted,
            ));
            if button(ui, None, "+", ButtonKind::Ghost).clicked() {
                view.zoom = (view.zoom + 0.15).clamp(0.35, 2.0);
            }
            if let Load::Ready(er) = &view.data {
                if button(
                    ui,
                    Some(Icon::Copy),
                    tr("Copy Mermaid"),
                    ButtonKind::Outline,
                )
                .clicked()
                {
                    let md = to_mermaid(er, view.show_inferred);
                    ui.ctx().copy_text(md);
                    view.notice = Some(tr("Copied Mermaid erDiagram to clipboard.").into());
                }
                if button(
                    ui,
                    Some(Icon::Export),
                    tr("Export SVG"),
                    ButtonKind::Outline,
                )
                .clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .add_filter("SVG", &["svg"])
                        .set_file_name(format!("{}_er.svg", view.schema))
                        .save_file()
                {
                    let svg = to_svg(er, &view.positions, view.show_inferred);
                    view.notice = Some(match std::fs::write(&path, svg) {
                        Ok(()) => msg!("Saved SVG to {}", "已导出 SVG 至 {}", path.display()),
                        Err(e) => msg!("Could not save SVG: {e}", "导出 SVG 失败：{e}"),
                    });
                }
            }
            if let Some(msg_text) = &view.notice {
                ui.label(text(msg_text, 11.5, palette().accent));
            }
        });
    });

    let er = match &view.data {
        Load::Loading => {
            ui.centered_and_justified(|ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(text(
                        tr("Loading schema tables and foreign keys…"),
                        13.0,
                        palette().muted,
                    ));
                });
            });
            return;
        }
        Load::Error(err) => {
            ui.centered_and_justified(|ui| {
                ui.label(text(err, 13.0, palette().error));
            });
            return;
        }
        Load::Ready(er) => er.clone(),
    };

    if er.tables.is_empty() {
        empty(
            ui,
            Icon::Table,
            tr("No tables in this schema"),
            tr("Create tables first to visualize relationships."),
        );
        return;
    }

    let edges = collect_edges(&er, view.show_inferred);
    let canvas_size = ui.available_size();
    let (rect, resp) = ui.allocate_exact_size(canvas_size, Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0, palette().canvas);

    // Zoom with Ctrl+Wheel or plain wheel on canvas
    if resp.hovered() {
        let scroll_y = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll_y.abs() > 0.1 {
            let factor = if scroll_y > 0.0 { 1.08 } else { 1.0 / 1.08 };
            view.zoom = (view.zoom * factor).clamp(0.35, 2.0);
        }
    }

    let z = view.zoom;
    let to_screen = |world: Pos2, pan: Vec2| -> Pos2 {
        pos2(
            rect.left() + pan.x + world.x * z,
            rect.top() + pan.y + world.y * z,
        )
    };
    let card_w = 240.0_f32;

    // Locate search match
    let search_q = view.search.trim().to_ascii_lowercase();
    if !search_q.is_empty()
        && ui.input(|i| i.key_pressed(Key::Enter))
        && let Some(found) = er
            .tables
            .iter()
            .find(|t| t.name.to_ascii_lowercase().contains(&search_q))
        && let Some(pos) = view.positions.get(&found.name)
    {
        view.pan = vec2(
            rect.width() * 0.5 - (pos.x + card_w * 0.5) * z,
            rect.height() * 0.4 - pos.y * z,
        );
    }

    // Handle drag on table card vs canvas pan
    let pointer = ui.input(|i| i.pointer.hover_pos());
    let mut hit_table: Option<String> = None;
    for tbl in er.tables.iter().rev() {
        let Some(&wpos) = view.positions.get(&tbl.name) else {
            continue;
        };
        let smin = to_screen(wpos, view.pan);
        let srect = Rect::from_min_size(smin, vec2(card_w * z, card_height(tbl.columns.len()) * z));
        if pointer.is_some_and(|p| srect.contains(p)) {
            hit_table = Some(tbl.name.clone());
            break;
        }
    }
    view.hovered_table = hit_table.clone();

    if resp.drag_started_by(PointerButton::Primary) {
        view.dragging_table = hit_table.clone();
    }
    if resp.dragged_by(PointerButton::Primary) || resp.dragged_by(PointerButton::Middle) {
        let delta = resp.drag_delta();
        if let Some(tbl_name) = &view.dragging_table
            && let Some(pos) = view.positions.get_mut(tbl_name)
        {
            *pos += delta / z;
        } else {
            view.pan += delta;
        }
    }
    if resp.drag_stopped() {
        view.dragging_table = None;
    }
    if resp.double_clicked()
        && let Some(tbl_name) = hit_table
        && let Some(pid) = profile_id
    {
        actions.push(Action::OpenObject(
            pid.to_owned(),
            SchemaObject {
                schema: view.schema.clone(),
                name: tbl_name,
                kind: db::ObjectKind::Table,
            },
        ));
    }

    // Draw background grid dots
    let grid_step = (28.0 * z).max(12.0);
    let ox = view.pan.x.rem_euclid(grid_step);
    let oy = view.pan.y.rem_euclid(grid_step);
    let dot_col = Color32::from_rgba_unmultiplied(
        palette().border.r(),
        palette().border.g(),
        palette().border.b(),
        110,
    );
    let mut gx = rect.left() + ox;
    while gx < rect.right() {
        let mut gy = rect.top() + oy;
        while gy < rect.bottom() {
            painter.circle_filled(pos2(gx, gy), 1.0, dot_col);
            gy += grid_step;
        }
        gx += grid_step;
    }

    // Draw edges
    for edge in &edges {
        let (Some(&a), Some(&b)) = (
            view.positions.get(&edge.from_table),
            view.positions.get(&edge.to_table),
        ) else {
            continue;
        };
        let highlighted = view.hovered_table.as_deref().is_some_and(|h| {
            h.eq_ignore_ascii_case(&edge.from_table) || h.eq_ignore_ascii_case(&edge.to_table)
        });
        let p1 = to_screen(pos2(a.x + card_w, a.y + 42.0), view.pan);
        let p2 = to_screen(pos2(b.x, b.y + 42.0), view.pan);
        let ctrl_dx = ((p2.x - p1.x).abs() * 0.45).max(36.0 * z);
        let color = if highlighted {
            palette().warn
        } else if edge.inferred {
            palette().muted
        } else {
            palette().accent
        };
        let stroke = Stroke::new(if highlighted { 2.2_f32 } else { 1.4_f32 }, color);
        let mut pts = Vec::with_capacity(17);
        let c1 = pos2(p1.x + ctrl_dx, p1.y);
        let c2 = pos2(p2.x - ctrl_dx, p2.y);
        for s in 0..=16 {
            let t = s as f32 / 16.0;
            let u = 1.0 - t;
            let x = u * u * u * p1.x
                + 3.0 * u * u * t * c1.x
                + 3.0 * u * t * t * c2.x
                + t * t * t * p2.x;
            let y = u * u * u * p1.y
                + 3.0 * u * u * t * c1.y
                + 3.0 * u * t * t * c2.y
                + t * t * t * p2.y;
            pts.push(pos2(x, y));
        }
        painter.add(Shape::line(pts, stroke));
        painter.circle_filled(p2, 3.0 * z.clamp(0.7, 1.3), color);
    }

    // Draw table cards
    let fk_cols: HashSet<(String, String)> = edges
        .iter()
        .map(|e| {
            (
                e.from_table.to_ascii_lowercase(),
                e.from_col.to_ascii_lowercase(),
            )
        })
        .collect();
    for tbl in &er.tables {
        let Some(&wpos) = view.positions.get(&tbl.name) else {
            continue;
        };
        let smin = to_screen(wpos, view.pan);
        let card_h = card_height(tbl.columns.len());
        let srect = Rect::from_min_size(smin, vec2(card_w * z, card_h * z));
        if !srect.intersects(rect) {
            continue;
        }
        let matched = !search_q.is_empty() && tbl.name.to_ascii_lowercase().contains(&search_q);
        let hovered = view.hovered_table.as_deref() == Some(tbl.name.as_str());
        let border = if matched || hovered {
            Stroke::new(1.8_f32, palette().accent)
        } else {
            Stroke::new(1.0_f32, palette().border)
        };
        painter.rect(
            srect,
            6.0 * z,
            palette().surface,
            border,
            StrokeKind::Inside,
        );
        let hdr = Rect::from_min_size(srect.min, vec2(srect.width(), 26.0 * z));
        painter.rect_filled(
            hdr,
            CornerRadius {
                nw: (6.0 * z) as u8,
                ne: (6.0 * z) as u8,
                sw: 0,
                se: 0,
            },
            palette().soft,
        );
        let clipped = painter.with_clip_rect(srect.intersect(rect));
        clipped.text(
            pos2(hdr.left() + 8.0 * z, hdr.center().y),
            Align2::LEFT_CENTER,
            &tbl.name,
            FontId::proportional((12.5 * z).clamp(8.5, 22.0)),
            palette().ink,
        );
        for (i, col) in tbl.columns.iter().take(14).enumerate() {
            let cy = srect.top() + (36.0 + i as f32 * 18.0) * z;
            let is_fk =
                fk_cols.contains(&(tbl.name.to_ascii_lowercase(), col.name.to_ascii_lowercase()));
            let badge = if col.is_primary_key {
                "PK "
            } else if is_fk {
                "FK "
            } else {
                ""
            };
            let name_col = if col.is_primary_key {
                palette().warn
            } else if is_fk {
                palette().accent
            } else {
                palette().ink
            };
            clipped.text(
                pos2(srect.left() + 8.0 * z, cy),
                Align2::LEFT_CENTER,
                format!("{badge}{}", col.name),
                FontId::monospace((11.0 * z).clamp(7.5, 18.0)),
                name_col,
            );
            clipped.text(
                pos2(srect.right() - 8.0 * z, cy),
                Align2::RIGHT_CENTER,
                &col.column_type,
                FontId::monospace((10.0 * z).clamp(7.0, 16.0)),
                palette().muted,
            );
        }
        if tbl.columns.len() > 14 {
            let cy = srect.top() + (36.0 + 14.0 * 18.0) * z;
            clipped.text(
                pos2(srect.left() + 8.0 * z, cy),
                Align2::LEFT_CENTER,
                msg!("… +{} more", "… 其余 {} 列", tbl.columns.len() - 14),
                FontId::proportional((10.5 * z).clamp(7.5, 16.0)),
                palette().muted,
            );
        }
    }
    let _ = tab_id;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn infers_logical_relations_and_exports_mermaid_and_svg() {
        let er = SchemaErData {
            schema: "shop".into(),
            tables: vec![
                db::ErTableInfo {
                    name: "users".into(),
                    columns: vec![db::ColumnInfo {
                        name: "id".into(),
                        column_type: "bigint".into(),
                        comment: String::new(),
                        is_primary_key: true,
                    }],
                },
                db::ErTableInfo {
                    name: "orders".into(),
                    columns: vec![
                        db::ColumnInfo {
                            name: "id".into(),
                            column_type: "bigint".into(),
                            comment: String::new(),
                            is_primary_key: true,
                        },
                        db::ColumnInfo {
                            name: "user_id".into(),
                            column_type: "bigint".into(),
                            comment: String::new(),
                            is_primary_key: false,
                        },
                    ],
                },
            ],
            foreign_keys: vec![],
        };
        let edges = collect_edges(&er, true);
        assert_eq!(edges.len(), 1);
        assert!(edges[0].inferred);
        assert_eq!(edges[0].from_table, "orders");
        assert_eq!(edges[0].to_table, "users");

        let mmd = to_mermaid(&er, true);
        assert!(mmd.contains("erDiagram"));
        assert!(mmd.contains("orders }o..|| users"));

        let mut pos = HashMap::new();
        pos.insert("users".into(), pos2(20.0, 20.0));
        pos.insert("orders".into(), pos2(320.0, 20.0));
        let svg = to_svg(&er, &pos, true);
        assert!(svg.starts_with("<svg "));
        assert!(svg.contains("users"));
        assert!(svg.contains("orders"));
    }
}
