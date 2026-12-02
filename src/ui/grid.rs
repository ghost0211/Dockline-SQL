use super::locale::{msg, tr};
use super::{Action, style::*};
use crate::{db, preferences::Results};
use eframe::egui::{self, scroll_area::ScrollSource, *};
use std::collections::{BTreeSet, HashSet};

const NUMBER: f32 = 54.0;
const HEADER: f32 = 34.0;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct Cell {
    row: usize,
    col: usize,
}

#[derive(Clone, Copy)]
struct Span {
    first: Cell,
    last: Cell,
}

impl Span {
    fn between(a: Cell, b: Cell) -> Self {
        Self {
            first: Cell {
                row: a.row.min(b.row),
                col: a.col.min(b.col),
            },
            last: Cell {
                row: a.row.max(b.row),
                col: a.col.max(b.col),
            },
        }
    }

    fn contains(self, cell: Cell) -> bool {
        (self.first.row..=self.last.row).contains(&cell.row)
            && (self.first.col..=self.last.col).contains(&cell.col)
    }

    fn include(self, cell: Cell) -> Self {
        Self {
            first: Self::between(self.first, cell).first,
            last: Self::between(self.last, cell).last,
        }
    }
}

struct Columns {
    selected: BTreeSet<usize>,
    rows: usize,
}

#[derive(Default)]
pub(super) struct Selection {
    range: Option<Span>,
    columns: Option<Columns>,
    toggles: HashSet<Cell>,
    anchor: Option<Cell>,
    cursor: Option<Cell>,
    context_cell: Option<Cell>,
    drag_anchor: Option<Cell>,
}

impl Selection {
    fn base_contains(&self, cell: Cell) -> bool {
        if let Some(columns) = &self.columns {
            cell.row < columns.rows && columns.selected.contains(&cell.col)
        } else {
            self.range.is_some_and(|range| range.contains(cell))
        }
    }

    fn contains(&self, cell: Cell) -> bool {
        self.base_contains(cell) ^ self.toggles.contains(&cell)
    }

    fn select(&mut self, anchor: Cell, cursor: Cell) {
        self.range = Some(Span::between(anchor, cursor));
        self.columns = None;
        self.toggles.clear();
        self.anchor = Some(anchor);
        self.cursor = Some(cursor);
    }

    fn click(&mut self, cell: Cell, modifiers: Modifiers) {
        if modifiers.shift
            && let Some(anchor) = self.anchor
        {
            self.select(anchor, cell);
        } else if modifiers.ctrl && self.anchor.is_some() {
            if !self.toggles.remove(&cell) {
                self.toggles.insert(cell);
            }
            self.cursor = Some(cell);
        } else {
            self.select(cell, cell);
        }
    }

    fn count(&self) -> usize {
        let mut count = self.range.map_or(0, |span| {
            (span.last.row - span.first.row + 1) * (span.last.col - span.first.col + 1)
        });
        if let Some(columns) = &self.columns {
            count += columns.rows * columns.selected.len();
        }
        for &cell in &self.toggles {
            if self.base_contains(cell) {
                count -= 1;
            } else {
                count += 1;
            }
        }
        count
    }

    fn clipboard(&self, grid: &db::Grid, headers: bool) -> Option<String> {
        let count = self.count();
        if count == 0 {
            return None;
        }
        let base = self.range.or_else(|| {
            let columns = self.columns.as_ref()?;
            Some(Span {
                first: Cell {
                    row: 0,
                    col: *columns.selected.first()?,
                },
                last: Cell {
                    row: columns.rows - 1,
                    col: *columns.selected.last()?,
                },
            })
        });
        let span = self
            .toggles
            .iter()
            .filter(|&&c| self.contains(c))
            .fold(base, |span, &c| {
                Some(match span {
                    Some(s) => s.include(c),
                    None => Span::between(c, c),
                })
            })?;
        let cell_text = |row: usize, col: usize| {
            grid.rows
                .get(row)
                .and_then(|r| r.get(col))
                .map_or("", db::Cell::text)
        };
        if count == 1 && !headers {
            let cell = self.cursor.filter(|&c| self.contains(c)).or_else(|| {
                (span.first.row..=span.last.row).find_map(|row| {
                    (span.first.col..=span.last.col)
                        .map(|col| Cell { row, col })
                        .find(|&c| self.contains(c))
                })
            })?;
            return Some(cell_text(cell.row, cell.col).into());
        }
        let mut writer = csv::WriterBuilder::new()
            .delimiter(b'\t')
            .from_writer(Vec::new());
        let export_cols = if let Some(columns) = &self.columns {
            let mut selected = columns.selected.clone();
            for &cell in &self.toggles {
                if self.contains(cell) {
                    selected.insert(cell.col);
                }
            }
            selected.into_iter().collect::<Vec<_>>()
        } else {
            (span.first.col..=span.last.col).collect()
        };
        if headers {
            writer
                .write_record(export_cols.iter().map(|&col| &grid.columns[col]))
                .ok()?;
        }
        for row in span.first.row..=span.last.row {
            writer
                .write_record(export_cols.iter().map(|&col| {
                    if self.contains(Cell { row, col }) {
                        cell_text(row, col)
                    } else {
                        ""
                    }
                }))
                .ok()?;
        }
        String::from_utf8(writer.into_inner().ok()?).ok()
    }

    fn select_columns(&mut self, first: usize, last: usize, row_count: usize) {
        if row_count != 0 {
            self.range = None;
            self.columns = Some(Columns {
                selected: (first..=last).collect(),
                rows: row_count,
            });
            self.toggles.clear();
            self.anchor = Some(Cell { row: 0, col: first });
            self.cursor = Some(Cell {
                row: row_count - 1,
                col: last,
            });
        }
    }

    fn click_column(&mut self, col: usize, rows: usize, ctrl: bool) {
        if rows == 0 {
            return;
        }
        if ctrl && let Some(columns) = &mut self.columns {
            if !columns.selected.remove(&col) {
                columns.selected.insert(col);
            }
            self.toggles.retain(|cell| cell.col != col);
            self.cursor = Some(Cell { row: rows - 1, col });
        } else {
            self.select_columns(col, col, rows);
        }
    }

    fn column_selected(&self, col: usize, row_count: usize) -> bool {
        let full = self
            .columns
            .as_ref()
            .is_some_and(|columns| columns.selected.contains(&col))
            || self.range.is_some_and(|range| {
                range.first.row == 0
                    && range.last.row + 1 == row_count
                    && (range.first.col..=range.last.col).contains(&col)
            });
        full && !self.toggles.iter().any(|cell| cell.col == col)
    }
}

fn inspect(grid: &db::Grid, cell: Cell, actions: &mut Vec<Action>) {
    if let Some(value) = grid.rows.get(cell.row).and_then(|row| row.get(cell.col)) {
        actions.push(Action::Cell(
            msg!(
                "{} · Row {}",
                "{} · 第 {} 行",
                grid.columns[cell.col],
                cell.row + 1
            ),
            value.text().into(),
        ));
    }
}

fn handle_input(
    ui: &mut Ui,
    response: &Response,
    hit: impl Fn(Pos2) -> Option<Cell>,
    grid: &db::Grid,
    selection: &mut Selection,
    actions: &mut Vec<Action>,
    headers: bool,
) {
    let body = response.rect;
    let primary = PointerButton::Primary;
    let modifiers = ui.input(|i| i.modifiers);
    let pointer = response.interact_pointer_pos();
    let cell = pointer.filter(|pos| body.contains(*pos)).and_then(&hit);
    if response.drag_started_by(primary)
        && let Some(origin) = ui.input(|i| i.pointer.press_origin()).and_then(&hit)
    {
        let anchor = if modifiers.shift {
            selection.anchor.unwrap_or(origin)
        } else {
            origin
        };
        selection.drag_anchor = Some(anchor);
        response.request_focus();
    }
    if let Some(anchor) = selection.drag_anchor {
        if let Some(pos) = pointer.or_else(|| ui.input(|i| i.pointer.hover_pos()))
            && body.is_positive()
        {
            let target = body.shrink(0.1).clamp(pos);
            if let Some(cell) = hit(target) {
                selection.select(anchor, cell);
            }
            if response.dragged_by(primary) {
                let scroll = (target - pos).clamp(vec2(-24.0, -24.0), vec2(24.0, 24.0));
                if scroll != Vec2::ZERO {
                    ui.scroll_with_delta_animation(scroll, egui::style::ScrollAnimation::none());
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(16));
                }
            }
        }
        if !ui.input(|i| i.pointer.primary_down()) {
            selection.drag_anchor = None;
        }
    } else if response.clicked_by(primary)
        && let Some(cell) = cell
    {
        response.request_focus();
        selection.click(cell, modifiers);
        if response.double_clicked_by(primary) && !modifiers.shift && !modifiers.ctrl {
            inspect(grid, cell, actions);
        }
    }

    if response.secondary_clicked()
        && let Some(cell) = cell
    {
        response.request_focus();
        if !selection.contains(cell) {
            selection.select(cell, cell);
        }
        selection.context_cell = Some(cell);
    }
    response.context_menu(|ui| {
        if ui
            .add_enabled(selection.count() > 0, Button::new(tr("Copy selection")))
            .clicked()
        {
            if let Some(value) = selection.clipboard(grid, headers) {
                ui.ctx().copy_text(value);
            }
            ui.close();
        }
        if ui.button(tr("Inspect cell")).clicked() {
            if let Some(cell) = selection.context_cell {
                inspect(grid, cell, actions);
            }
            ui.close();
        }
    });
    if response.has_focus() {
        let copy = ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::C))
            || ui.input(|i| i.events.iter().any(|e| matches!(e, Event::Copy)));
        if copy && let Some(value) = selection.clipboard(grid, headers) {
            ui.ctx().copy_text(value);
        }
        if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::A))
            && let Some(col) = grid.columns.len().checked_sub(1)
        {
            selection.select_columns(0, col, grid.rows.len());
        }
        if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            *selection = Selection::default();
        }
    }
}

pub(super) fn show(
    ui: &mut Ui,
    id: impl std::hash::Hash,
    grid: &db::Grid,
    selection: &mut Selection,
    actions: &mut Vec<Action>,
    settings: &Results,
) {
    let id = Id::new(id);
    let bottom = if grid.rows.len() == grid.total_rows {
        msg!("{} rows", "{} 行", grid.total_rows)
    } else {
        msg!(
            "Showing {} of {} rows",
            "显示 {} 行，共 {} 行",
            grid.rows.len(),
            grid.total_rows
        )
    };
    let count = selection.count();
    TopBottomPanel::bottom(id.with("row count"))
        .exact_height(27.0)
        .frame(frame(palette().canvas, 11, 0))
        .show_inside(ui, |ui| {
            ui.add_space(5.0);
            ui.horizontal(|ui| {
                let bottom = if grid.truncated_cells {
                    msg!(
                        "{bottom}  ·  Some values were truncated",
                        "{bottom}  ·  部分值已截断"
                    )
                } else {
                    bottom
                };
                ui.add(Label::new(text(bottom, 12.0, palette().muted)).truncate());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let hint = if count > 0 {
                        msg!(
                            "{count} selected · Ctrl+C to copy",
                            "已选 {count} 格 · Ctrl+C 复制"
                        )
                    } else {
                        tr("Drag to select · Double-click to inspect").into()
                    };
                    ui.add(Label::new(text(hint, 12.0, palette().muted)).truncate());
                });
            });
        });

    let viewport = ui.available_size();
    let row_height = f32::from(settings.row_height.max(settings.font_size + 7));
    let font = f32::from(settings.font_size);
    let body_height = HEADER + grid.rows.len() as f32 * row_height;
    let mut edges = vec![NUMBER];
    for (i, name) in grid.columns.iter().enumerate() {
        let sample = grid
            .rows
            .iter()
            .take(12)
            .filter_map(|row| row.get(i))
            .map(|cell| cell.text().chars().take(31).count())
            .max()
            .unwrap_or(0);
        let scale = font / 13.0;
        let label_width = name.chars().count() as f32 * 7.9;
        let sample_width = sample as f32 * 7.9 * scale;
        let width = (label_width.max(sample_width) + 28.0).clamp(100.0, 275.0 * scale.max(1.0));
        edges.push(edges.last().copied().unwrap_or(NUMBER) + width);
    }
    let data_right = *edges.last().unwrap();
    let width = data_right.max(viewport.x);

    ScrollArea::both()
        .id_salt(id)
        .auto_shrink([false, false])
        .scroll_source(ScrollSource::SCROLL_BAR | ScrollSource::MOUSE_WHEEL)
        .show_viewport(ui, |ui, view| {
            let (rect, _) =
                ui.allocate_exact_size(vec2(width, body_height.max(viewport.y)), Sense::hover());
            let clip = ui.clip_rect().intersect(rect);
            let p = ui.painter_at(rect);
            let header = rect.top() + view.top();
            let body = Rect::from_min_max(
                pos2(rect.left() + NUMBER, header + HEADER),
                pos2(rect.left() + data_right, rect.top() + body_height),
            )
            .intersect(clip);
            let hit = |pos: Pos2| {
                if pos.x < rect.left() + NUMBER || pos.y < rect.top() + HEADER {
                    return None;
                }
                let row = ((pos.y - rect.top() - HEADER) / row_height) as usize;
                let col = edges
                    .partition_point(|&x| x <= pos.x - rect.left())
                    .saturating_sub(1);
                (row < grid.rows.len() && col < grid.columns.len()).then_some(Cell { row, col })
            };
            let response = ui.interact(body, id.with("cells"), Sense::click_and_drag());
            let first_col = edges
                .partition_point(|&x| x < view.left())
                .saturating_sub(1);
            let last_col = edges
                .partition_point(|&x| x <= view.right())
                .min(grid.columns.len());
            let header_rect = |left, right| {
                Rect::from_min_max(
                    pos2(rect.left() + left, header),
                    pos2(rect.left() + right, header + HEADER),
                )
            };
            let corner = ui
                .interact(
                    header_rect(0.0, NUMBER),
                    id.with("select all"),
                    Sense::click(),
                )
                .on_hover_text(tr("Select all loaded cells"))
                .on_hover_cursor(CursorIcon::PointingHand);
            if corner.clicked()
                && let Some(col) = grid.columns.len().checked_sub(1)
            {
                selection.select_columns(0, col, grid.rows.len());
                response.request_focus();
            }
            let mut hovered_column = None;
            for col in first_col..last_col {
                let header_response = ui
                    .interact(
                        header_rect(edges[col], edges[col + 1]),
                        id.with(("select column", col)),
                        Sense::click(),
                    )
                    .on_hover_text(tr("Select column · Ctrl+click to toggle"))
                    .on_hover_cursor(CursorIcon::PointingHand);
                if header_response.clicked() {
                    let ctrl = ui.input(|input| input.modifiers.ctrl || input.modifiers.mac_cmd);
                    selection.click_column(col, grid.rows.len(), ctrl);
                    response.request_focus();
                }
                if header_response.hovered() {
                    hovered_column = Some(col);
                }
            }
            handle_input(
                ui,
                &response,
                hit,
                grid,
                selection,
                actions,
                settings.copy_headers,
            );
            if selection.count() != count {
                ui.ctx().request_repaint();
            }
            let hovered = response.hover_pos().and_then(hit);

            let first_row = ((view.top() - HEADER) / row_height).floor().max(0.0) as usize;
            let last_row = (((view.bottom() - HEADER) / row_height).ceil().max(0.0) as usize)
                .min(grid.rows.len());
            for row in first_row..last_row {
                let y = rect.top() + HEADER + row as f32 * row_height;
                let band = Rect::from_min_size(pos2(rect.left(), y), vec2(width, row_height));
                if settings.stripes && row % 2 == 1 {
                    p.rect_filled(band, 0, palette().stripe);
                }
                p.hline(
                    band.x_range(),
                    band.bottom(),
                    Stroke::new(1.0_f32, palette().border),
                );
                if view.left() < NUMBER {
                    p.text(
                        pos2(rect.left() + NUMBER - 12.0, y + row_height * 0.5),
                        Align2::RIGHT_CENTER,
                        (row + 1).to_string(),
                        FontId::monospace(12.0),
                        palette().muted,
                    );
                }
                for col in first_col..last_col {
                    let Some(value) = grid.rows[row].get(col) else {
                        continue;
                    };
                    let cell = Cell { row, col };
                    let bounds = Rect::from_min_max(
                        pos2(rect.left() + edges[col], y),
                        pos2(rect.left() + edges[col + 1], y + row_height),
                    );
                    if selection.contains(cell) {
                        p.rect_filled(bounds.shrink(0.6), 0, palette().selection);
                        if selection.cursor == Some(cell) && response.has_focus() {
                            p.rect_stroke(
                                bounds.shrink(1.0),
                                0,
                                Stroke::new(1.0_f32, palette().accent),
                                StrokeKind::Inside,
                            );
                        }
                    } else if hovered == Some(cell) {
                        p.rect_filled(bounds, 0, palette().soft);
                    }
                    let color = if matches!(value, db::Cell::Null | db::Cell::Truncated(_)) {
                        palette().muted
                    } else {
                        palette().ink
                    };
                    let first_line = value.text().split(['\n', '\r']).next().unwrap_or_default();
                    let mut chars = first_line.chars();
                    let mut label: String = chars.by_ref().take(48).collect();
                    if chars.next().is_some() || first_line.len() < value.text().len() {
                        label.push('…');
                    }
                    p.with_clip_rect(bounds.shrink2(vec2(6.0, 0.0)).intersect(clip))
                        .text(
                            pos2(bounds.left() + 11.0, bounds.center().y),
                            Align2::LEFT_CENTER,
                            label,
                            FontId::monospace(font),
                            color,
                        );
                }
            }
            let head = Rect::from_min_size(pos2(rect.left(), header), vec2(width, HEADER));
            p.rect_filled(head, 0, palette().canvas);
            p.hline(
                head.x_range(),
                head.bottom(),
                Stroke::new(1.0_f32, palette().border),
            );
            if view.left() < NUMBER {
                if corner.hovered()
                    || (!grid.rows.is_empty()
                        && selection.count() == grid.rows.len() * grid.columns.len())
                {
                    p.rect_filled(header_rect(0.0, NUMBER).shrink(0.6), 0, palette().soft);
                }
                p.text(
                    pos2(rect.left() + NUMBER - 12.0, head.center().y),
                    Align2::RIGHT_CENTER,
                    "#",
                    FontId::monospace(12.0),
                    palette().muted,
                );
            }
            for col in first_col..last_col {
                if hovered_column == Some(col) || selection.column_selected(col, grid.rows.len()) {
                    p.rect_filled(
                        header_rect(edges[col], edges[col + 1]).shrink(0.6),
                        0,
                        palette().soft,
                    );
                }
                let x = rect.left() + edges[col];
                let bounds = Rect::from_min_max(
                    pos2(x + 6.0, header),
                    pos2(rect.left() + edges[col + 1] - 6.0, header + HEADER),
                );
                if settings.column_lines {
                    p.vline(
                        x,
                        Rangef::new(header, (rect.top() + body_height).min(clip.bottom())),
                        Stroke::new(1.0_f32, palette().border),
                    );
                }
                p.with_clip_rect(bounds.intersect(clip)).text(
                    pos2(x + 11.0, head.center().y),
                    Align2::LEFT_CENTER,
                    &grid.columns[col],
                    FontId::proportional(13.0),
                    palette().ink,
                );
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> db::Grid {
        db::Grid {
            columns: vec!["First".into(), "Second".into(), "Third".into()],
            rows: vec![
                vec![
                    db::Cell::Text("one".into()),
                    db::Cell::Text("two".into()),
                    db::Cell::Text("five".into()),
                ],
                vec![
                    db::Cell::Text("three".into()),
                    db::Cell::Null,
                    db::Cell::Text("six".into()),
                ],
            ],
            total_rows: 2,
            truncated_cells: false,
        }
    }

    fn pointer(pos: Pos2, pressed: bool, modifiers: Modifiers) -> Event {
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers,
        }
    }

    #[test]
    fn click_drag_extend_toggle_and_copy_use_the_grid() {
        let ctx = Context::default();
        let grid = sample();
        let mut selection = Selection::default();
        let a = pos2(92.0, 55.0);
        let b = pos2(185.0, 82.0);
        let mut time = 0.0;
        let mut render = |selection: &mut Selection, events, modifiers| {
            time += 0.10;
            let mut actions = Vec::new();
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(640.0, 450.0))),
                modifiers,
                events,
                time: Some(time),
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    show(
                        ui,
                        "test-grid",
                        &grid,
                        selection,
                        &mut actions,
                        &Results::default(),
                    );
                });
            });
            assert!(
                actions.is_empty(),
                "normal selection must not open a cell dialog"
            );
            output.platform_output.commands
        };
        let plain = Modifiers::NONE;
        render(&mut selection, vec![], plain);
        render(
            &mut selection,
            vec![Event::PointerMoved(a), pointer(a, true, plain)],
            plain,
        );
        render(&mut selection, vec![pointer(a, false, plain)], plain);
        assert_eq!(selection.count(), 1);
        render(
            &mut selection,
            vec![Event::PointerMoved(b), pointer(b, true, Modifiers::SHIFT)],
            Modifiers::SHIFT,
        );
        render(
            &mut selection,
            vec![pointer(b, false, Modifiers::SHIFT)],
            Modifiers::SHIFT,
        );
        assert_eq!(selection.count(), 4);
        render(
            &mut selection,
            vec![Event::PointerMoved(a), pointer(a, true, Modifiers::CTRL)],
            Modifiers::CTRL,
        );
        render(
            &mut selection,
            vec![pointer(a, false, Modifiers::CTRL)],
            Modifiers::CTRL,
        );
        assert_eq!(selection.count(), 3);
        render(
            &mut selection,
            vec![Event::PointerMoved(a), pointer(a, true, plain)],
            plain,
        );
        render(&mut selection, vec![Event::PointerMoved(b)], plain);
        render(&mut selection, vec![pointer(b, false, plain)], plain);
        assert_eq!(selection.count(), 4);
        let commands = render(&mut selection, vec![Event::Copy], Modifiers::COMMAND);
        assert!(commands.contains(&OutputCommand::CopyText("one\ttwo\nthree\tNULL\n".into())));

        let header = pos2(185.0, 22.0);
        render(
            &mut selection,
            vec![Event::PointerMoved(header), pointer(header, true, plain)],
            plain,
        );
        render(&mut selection, vec![pointer(header, false, plain)], plain);
        assert_eq!(selection.count(), 2);
        assert_eq!(
            selection.clipboard(&grid, true).unwrap(),
            "Second\ntwo\nNULL\n"
        );
        let commands = render(&mut selection, vec![Event::Copy], Modifiers::COMMAND);
        assert!(commands.contains(&OutputCommand::CopyText("two\nNULL\n".into())));

        let first = pos2(92.0, 22.0);
        let third = pos2(285.0, 22.0);
        for (pos, modifiers) in [(first, plain), (third, Modifiers::CTRL)] {
            render(
                &mut selection,
                vec![Event::PointerMoved(pos), pointer(pos, true, modifiers)],
                modifiers,
            );
            render(
                &mut selection,
                vec![pointer(pos, false, modifiers)],
                modifiers,
            );
        }
        assert_eq!(selection.count(), 4);
        assert!(selection.column_selected(0, 2));
        assert!(!selection.column_selected(1, 2));
        assert!(selection.column_selected(2, 2));
        assert_eq!(
            selection.clipboard(&grid, true).unwrap(),
            "First\tThird\none\tfive\nthree\tsix\n"
        );
        let commands = render(&mut selection, vec![Event::Copy], Modifiers::COMMAND);
        assert!(commands.contains(&OutputCommand::CopyText("one\tfive\nthree\tsix\n".into())));
        render(
            &mut selection,
            vec![pointer(third, true, Modifiers::CTRL)],
            Modifiers::CTRL,
        );
        render(
            &mut selection,
            vec![pointer(third, false, Modifiers::CTRL)],
            Modifiers::CTRL,
        );
        assert_eq!(selection.count(), 2);
        assert!(!selection.column_selected(2, 2));

        let corner = pos2(35.0, 22.0);
        render(
            &mut selection,
            vec![Event::PointerMoved(corner), pointer(corner, true, plain)],
            plain,
        );
        render(&mut selection, vec![pointer(corner, false, plain)], plain);
        assert_eq!(selection.count(), 6);
        let commands = render(&mut selection, vec![Event::Copy], Modifiers::COMMAND);
        assert!(commands.contains(&OutputCommand::CopyText(
            "one\ttwo\tfive\nthree\tNULL\tsix\n".into()
        )));
    }
}
