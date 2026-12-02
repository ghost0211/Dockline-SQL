use super::edits::TableEdits;
use super::locale::{msg, tr};
use super::{Action, style::*};
use crate::{
    db,
    preferences::{NullStyle, Results},
};
use eframe::egui::{self, scroll_area::ScrollSource, *};
use std::collections::{BTreeSet, HashSet};

const NUMBER: f32 = 58.0;
const HEADER_SINGLE: f32 = 34.0;
const HEADER_TWO_LINE: f32 = 46.0;
const HEADER_THREE_LINE: f32 = 52.0;

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct GridPaging {
    pub row_offset: usize,
    pub server_paged: bool,
}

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

#[derive(Clone, Copy, Debug)]
pub(super) struct NumericStats {
    pub count: usize,
    pub sum: f64,
    pub avg: f64,
    pub min: f64,
    pub max: f64,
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
    pub filter: String,
    pub sort: Option<(usize, bool)>,
    pub page: usize,
    pub page_size: Option<usize>,
    page_start: usize,
    col_widths: Vec<f32>,
    row_order: Vec<usize>,
    cache_key: (usize, usize, Option<(usize, bool)>, String),
    scroll_to_cursor: bool,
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

    fn clear_selection(&mut self) {
        self.range = None;
        self.columns = None;
        self.toggles.clear();
        self.anchor = None;
        self.cursor = None;
        self.context_cell = None;
        self.drag_anchor = None;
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

    pub(super) fn count(&self) -> usize {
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

    pub(super) fn visible_rows(&self, total: usize) -> usize {
        if self.row_order.is_empty() && self.filter.trim().is_empty() && self.sort.is_none() {
            total
        } else {
            self.row_order.len()
        }
    }

    pub(super) fn ensure_view(&mut self, grid: &db::Grid) {
        let key = (
            grid.rows.len(),
            grid.columns.len(),
            self.sort,
            self.filter.clone(),
        );
        if self.cache_key == key
            && (self.row_order.len() == grid.rows.len() || !self.filter.trim().is_empty())
        {
            return;
        }
        let needle = self.filter.trim().to_lowercase();
        let mut order: Vec<usize> = if needle.is_empty() {
            (0..grid.rows.len()).collect()
        } else {
            (0..grid.rows.len())
                .filter(|&r| {
                    grid.rows[r]
                        .iter()
                        .any(|cell| cell.text().to_lowercase().contains(&needle))
                })
                .collect()
        };
        if let Some((col, asc)) = self.sort
            && col < grid.columns.len()
        {
            let numeric = grid
                .column_meta
                .get(col)
                .is_some_and(|meta| meta.is_numeric);
            order.sort_by(|&a, &b| {
                let ca = grid.rows[a].get(col);
                let cb = grid.rows[b].get(col);
                let ord = match (ca, cb) {
                    (None | Some(db::Cell::Null), None | Some(db::Cell::Null)) => {
                        std::cmp::Ordering::Equal
                    }
                    (None | Some(db::Cell::Null), _) => return std::cmp::Ordering::Greater,
                    (_, None | Some(db::Cell::Null)) => return std::cmp::Ordering::Less,
                    (Some(va), Some(vb)) => {
                        let ta = va.text();
                        let tb = vb.text();
                        if numeric {
                            match (ta.parse::<f64>(), tb.parse::<f64>()) {
                                (Ok(na), Ok(nb)) => {
                                    na.partial_cmp(&nb).unwrap_or(std::cmp::Ordering::Equal)
                                }
                                _ => ta.to_lowercase().cmp(&tb.to_lowercase()),
                            }
                        } else if let (Ok(na), Ok(nb)) = (ta.parse::<f64>(), tb.parse::<f64>()) {
                            na.partial_cmp(&nb).unwrap_or(std::cmp::Ordering::Equal)
                        } else {
                            ta.to_lowercase().cmp(&tb.to_lowercase())
                        }
                    }
                };
                if asc { ord } else { ord.reverse() }
            });
        }
        if self.cache_key.2 != key.2 || self.cache_key.3 != key.3 {
            self.clear_selection();
            self.page = 0;
        }
        self.row_order = order;
        self.cache_key = key;
    }

    pub(super) fn effective_page_size(&self, default_page_size: usize) -> usize {
        self.page_size.unwrap_or(default_page_size)
    }

    pub(super) fn client_page_bounds(
        &mut self,
        total_visible: usize,
        default_page_size: usize,
    ) -> (usize, usize, usize, usize) {
        let size = self.effective_page_size(default_page_size);
        if size == 0 || total_visible <= size {
            self.page = 0;
            return (0, 1, 0, total_visible);
        }
        let total_pages = total_visible.div_ceil(size).max(1);
        if self.page >= total_pages {
            self.page = total_pages - 1;
        }
        let start = self.page * size;
        let end = (start + size).min(total_visible);
        (self.page, total_pages, start, end)
    }

    pub(super) fn set_page(&mut self, page: usize) {
        if self.page != page {
            self.page = page;
            self.clear_selection();
        }
    }

    pub(super) fn source_row(&self, visible_row: usize) -> Option<usize> {
        let global_visible = self.page_start.saturating_add(visible_row);
        if self.row_order.is_empty() && self.filter.trim().is_empty() && self.sort.is_none() {
            Some(global_visible)
        } else {
            self.row_order.get(global_visible).copied()
        }
    }

    pub(super) fn active_source_cell(&self) -> Option<(usize, usize)> {
        let cell = self.cursor?;
        Some((self.source_row(cell.row)?, cell.col))
    }

    fn selected_bounds(&self) -> Option<(Span, Vec<usize>)> {
        if self.count() == 0 {
            return None;
        }
        let base = self.range.or_else(|| {
            let columns = self.columns.as_ref()?;
            if columns.rows == 0 {
                return None;
            }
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
        Some((span, export_cols))
    }

    pub(super) fn numeric_stats(&self, grid: &db::Grid) -> Option<NumericStats> {
        let total = self.count();
        if !(2..=10_000).contains(&total) {
            return None;
        }
        let (span, cols) = self.selected_bounds()?;
        let mut count = 0usize;
        let mut sum = 0.0_f64;
        let mut min = f64::INFINITY;
        let mut max = f64::NEG_INFINITY;
        for vrow in span.first.row..=span.last.row {
            let Some(srow) = self.source_row(vrow) else {
                continue;
            };
            let Some(row) = grid.rows.get(srow) else {
                continue;
            };
            for &col in &cols {
                if !self.contains(Cell { row: vrow, col }) {
                    continue;
                }
                let Some(val) = row.get(col) else {
                    continue;
                };
                if matches!(val, db::Cell::Null) {
                    continue;
                }
                if let Ok(num) = val.text().trim().parse::<f64>()
                    && num.is_finite()
                {
                    count += 1;
                    sum += num;
                    min = min.min(num);
                    max = max.max(num);
                }
            }
        }
        (count >= 2).then(|| NumericStats {
            count,
            sum,
            avg: sum / count as f64,
            min,
            max,
        })
    }

    fn cell_ref<'a>(&self, grid: &'a db::Grid, vrow: usize, col: usize) -> Option<&'a db::Cell> {
        let srow = self.source_row(vrow)?;
        grid.rows.get(srow)?.get(col)
    }

    fn clipboard(&self, grid: &db::Grid, headers: bool) -> Option<String> {
        let count = self.count();
        let (span, export_cols) = self.selected_bounds()?;
        let cell_text =
            |vrow: usize, col: usize| self.cell_ref(grid, vrow, col).map_or("", db::Cell::text);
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

    fn copy_as_sql_insert(&self, grid: &db::Grid) -> Option<String> {
        let (span, cols) = self.selected_bounds()?;
        let table = grid
            .column_meta
            .first()
            .filter(|m| !m.org_table.is_empty())
            .map(|m| {
                if m.schema.is_empty() {
                    db::identifier(&m.org_table)
                } else {
                    format!(
                        "{}.{}",
                        db::identifier(&m.schema),
                        db::identifier(&m.org_table)
                    )
                }
            })
            .unwrap_or_else(|| "`table_name`".into());
        let col_list: Vec<String> = cols
            .iter()
            .map(|&c| db::identifier(&grid.columns[c]))
            .collect();
        let mut out = String::new();
        for vrow in span.first.row..=span.last.row {
            if !cols
                .iter()
                .any(|&c| self.contains(Cell { row: vrow, col: c }))
            {
                continue;
            }
            let vals: Vec<String> = cols
                .iter()
                .map(|&col| {
                    if !self.contains(Cell { row: vrow, col }) {
                        return "NULL".into();
                    }
                    let is_num = grid.column_meta.get(col).is_some_and(|m| m.is_numeric);
                    sql_literal(self.cell_ref(grid, vrow, col), is_num)
                })
                .collect();
            out.push_str(&format!(
                "INSERT INTO {table} ({}) VALUES ({});\n",
                col_list.join(", "),
                vals.join(", ")
            ));
        }
        (!out.is_empty()).then_some(out)
    }

    fn copy_as_sql_in(&self, grid: &db::Grid) -> Option<String> {
        let (span, cols) = self.selected_bounds()?;
        let mut items = Vec::new();
        for vrow in span.first.row..=span.last.row {
            for &col in &cols {
                if !self.contains(Cell { row: vrow, col }) {
                    continue;
                }
                let is_num = grid.column_meta.get(col).is_some_and(|m| m.is_numeric);
                if let Some(cell) = self.cell_ref(grid, vrow, col)
                    && !matches!(cell, db::Cell::Null)
                {
                    items.push(sql_literal(Some(cell), is_num));
                }
            }
        }
        (!items.is_empty()).then(|| format!("({})", items.join(", ")))
    }

    fn copy_as_json(&self, grid: &db::Grid) -> Option<String> {
        let (span, cols) = self.selected_bounds()?;
        let mut rows = Vec::new();
        for vrow in span.first.row..=span.last.row {
            if !cols
                .iter()
                .any(|&c| self.contains(Cell { row: vrow, col: c }))
            {
                continue;
            }
            let mut obj = serde_json::Map::new();
            for &col in &cols {
                if !self.contains(Cell { row: vrow, col }) {
                    continue;
                }
                let val = match self.cell_ref(grid, vrow, col) {
                    None | Some(db::Cell::Null) => serde_json::Value::Null,
                    Some(c) => {
                        let meta = grid.column_meta.get(col);
                        if meta.is_some_and(|m| m.is_numeric) {
                            if let Ok(i) = c.text().parse::<i64>() {
                                serde_json::Value::from(i)
                            } else if let Ok(f) = c.text().parse::<f64>() {
                                serde_json::Number::from_f64(f).map_or_else(
                                    || serde_json::Value::String(c.text().into()),
                                    serde_json::Value::Number,
                                )
                            } else {
                                serde_json::Value::String(c.text().into())
                            }
                        } else if meta.is_some_and(|m| m.is_json) {
                            serde_json::from_str(c.text())
                                .unwrap_or_else(|_| serde_json::Value::String(c.text().into()))
                        } else {
                            serde_json::Value::String(c.text().into())
                        }
                    }
                };
                obj.insert(grid.columns[col].clone(), val);
            }
            rows.push(serde_json::Value::Object(obj));
        }
        serde_json::to_string_pretty(&rows).ok()
    }

    fn copy_as_markdown(&self, grid: &db::Grid) -> Option<String> {
        let (span, cols) = self.selected_bounds()?;
        let escape = |s: &str| s.replace('|', "\\|").replace(['\r', '\n'], " ");
        let mut out = String::new();
        out.push('|');
        for &col in &cols {
            out.push(' ');
            out.push_str(&escape(&grid.columns[col]));
            out.push_str(" |");
        }
        out.push('\n');
        out.push('|');
        for _ in &cols {
            out.push_str(" --- |");
        }
        out.push('\n');
        for vrow in span.first.row..=span.last.row {
            if !cols
                .iter()
                .any(|&c| self.contains(Cell { row: vrow, col: c }))
            {
                continue;
            }
            out.push('|');
            for &col in &cols {
                out.push(' ');
                if self.contains(Cell { row: vrow, col }) {
                    let text = self.cell_ref(grid, vrow, col).map_or("", db::Cell::text);
                    out.push_str(&escape(text));
                }
                out.push_str(" |");
            }
            out.push('\n');
        }
        Some(out)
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

    fn select_row(&mut self, row: usize, col_count: usize) {
        if col_count != 0 {
            self.select(
                Cell { row, col: 0 },
                Cell {
                    row,
                    col: col_count - 1,
                },
            );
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

    fn cycle_sort(&mut self, col: usize) {
        self.sort = match self.sort {
            Some((c, true)) if c == col => Some((col, false)),
            Some((c, false)) if c == col => None,
            _ => Some((col, true)),
        };
    }

    fn move_cursor(&mut self, drow: isize, dcol: isize, rows: usize, cols: usize, extend: bool) {
        if rows == 0 || cols == 0 {
            return;
        }
        let cur = self.cursor.unwrap_or(Cell { row: 0, col: 0 });
        let next = Cell {
            row: (cur.row as isize + drow).clamp(0, rows as isize - 1) as usize,
            col: (cur.col as isize + dcol).clamp(0, cols as isize - 1) as usize,
        };
        if extend {
            let anchor = self.anchor.unwrap_or(cur);
            self.select(anchor, next);
        } else {
            self.select(next, next);
        }
        self.scroll_to_cursor = true;
    }
}

pub(crate) fn sql_literal(cell: Option<&db::Cell>, is_numeric: bool) -> String {
    match cell {
        None | Some(db::Cell::Null) => "NULL".into(),
        Some(c) => {
            let text = c.text();
            if is_numeric && text.parse::<f64>().is_ok() {
                text.to_owned()
            } else {
                format!("'{}'", text.replace('\\', "\\\\").replace('\'', "''"))
            }
        }
    }
}

fn inspect(grid: &db::Grid, selection: &Selection, cell: Cell, actions: &mut Vec<Action>) {
    if let Some(value) = selection.cell_ref(grid, cell.row, cell.col) {
        let orig_row = selection.source_row(cell.row).unwrap_or(cell.row);
        actions.push(Action::Cell(
            msg!(
                "{} · Row {}",
                "{} · 第 {} 行",
                grid.columns[cell.col],
                orig_row + 1
            ),
            value.text().into(),
        ));
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_input(
    ui: &mut Ui,
    response: &Response,
    hit: impl Fn(Pos2) -> Option<Cell>,
    grid: &db::Grid,
    visible_rows: usize,
    selection: &mut Selection,
    actions: &mut Vec<Action>,
    headers: bool,
    editable: bool,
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
        let wheel = ui.input(|i| i.smooth_scroll_delta);
        if wheel != Vec2::ZERO {
            ui.ctx().input_mut(|i| i.smooth_scroll_delta = Vec2::ZERO);
            ui.scroll_with_delta_animation(wheel, egui::style::ScrollAnimation::none());
            ui.ctx().request_repaint();
        }
        if let Some(pos) = pointer.or_else(|| ui.input(|i| i.pointer.hover_pos()))
            && body.is_positive()
        {
            let target = body.shrink(0.1).clamp(pos);
            if let Some(cell) = hit(target) {
                selection.select(anchor, cell);
            }
            if wheel == Vec2::ZERO && response.dragged_by(primary) {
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
            inspect(grid, selection, cell, actions);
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
    context_menu(response, |ui| {
        let has_sel = selection.count() > 0;
        if ui
            .add_enabled(has_sel, Button::new(tr("Copy selection")))
            .clicked()
        {
            if let Some(value) = selection.clipboard(grid, headers) {
                ui.ctx().copy_text(value);
            }
            ui.close();
        }
        if ui
            .add_enabled(has_sel, Button::new(tr("Copy with headers")))
            .clicked()
        {
            if let Some(value) = selection.clipboard(grid, true) {
                ui.ctx().copy_text(value);
            }
            ui.close();
        }
        ui.menu_button(tr("Copy as…"), |ui| {
            if ui.add_enabled(has_sel, Button::new("SQL INSERT")).clicked() {
                if let Some(value) = selection.copy_as_sql_insert(grid) {
                    ui.ctx().copy_text(value);
                }
                ui.close();
            }
            if ui.add_enabled(has_sel, Button::new("SQL IN (…)")).clicked() {
                if let Some(value) = selection.copy_as_sql_in(grid) {
                    ui.ctx().copy_text(value);
                }
                ui.close();
            }
            if ui.add_enabled(has_sel, Button::new("JSON")).clicked() {
                if let Some(value) = selection.copy_as_json(grid) {
                    ui.ctx().copy_text(value);
                }
                ui.close();
            }
            if ui.add_enabled(has_sel, Button::new("Markdown")).clicked() {
                if let Some(value) = selection.copy_as_markdown(grid) {
                    ui.ctx().copy_text(value);
                }
                ui.close();
            }
        });
        ui.separator();
        if ui.button(tr("Inspect cell")).clicked() {
            if let Some(cell) = selection.context_cell.or(selection.cursor) {
                inspect(grid, selection, cell, actions);
            }
            ui.close();
        }
        if editable {
            ui.separator();
            if ui.button(tr("Edit cell…")).clicked() {
                if let Some(cell) = selection.context_cell.or(selection.cursor)
                    && let Some(srow) = selection.source_row(cell.row)
                {
                    actions.push(Action::EditCell(srow, cell.col));
                }
                ui.close();
            }
            if ui.button(tr("Toggle delete row")).clicked() {
                if let Some(cell) = selection.context_cell.or(selection.cursor)
                    && let Some(srow) = selection.source_row(cell.row)
                {
                    actions.push(Action::ToggleDeleteRow(srow));
                }
                ui.close();
            }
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
            selection.select_columns(0, col, visible_rows);
        }
        if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            selection.clear_selection();
        }
        let cols = grid.columns.len();
        let shift = ui.input(|i| i.modifiers.shift);
        let nav_mods = if shift {
            Modifiers::SHIFT
        } else {
            Modifiers::NONE
        };
        if ui.input_mut(|i| i.consume_key(nav_mods, Key::ArrowUp)) {
            selection.move_cursor(-1, 0, visible_rows, cols, shift);
        } else if ui.input_mut(|i| i.consume_key(nav_mods, Key::ArrowDown)) {
            selection.move_cursor(1, 0, visible_rows, cols, shift);
        } else if ui.input_mut(|i| i.consume_key(nav_mods, Key::ArrowLeft)) {
            selection.move_cursor(0, -1, visible_rows, cols, shift);
        } else if ui.input_mut(|i| i.consume_key(nav_mods, Key::ArrowRight)) {
            selection.move_cursor(0, 1, visible_rows, cols, shift);
        } else if ui.input_mut(|i| i.consume_key(nav_mods, Key::PageUp)) {
            selection.move_cursor(-15, 0, visible_rows, cols, shift);
        } else if ui.input_mut(|i| i.consume_key(nav_mods, Key::PageDown)) {
            selection.move_cursor(15, 0, visible_rows, cols, shift);
        } else if ui.input_mut(|i| i.consume_key(nav_mods, Key::Home)) {
            selection.move_cursor(0, -(cols as isize), visible_rows, cols, shift);
        } else if ui.input_mut(|i| i.consume_key(nav_mods, Key::End)) {
            selection.move_cursor(0, cols as isize, visible_rows, cols, shift);
        } else if editable
            && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F2))
            && let Some((srow, col)) = selection.active_source_cell()
        {
            actions.push(Action::EditCell(srow, col));
        } else if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter))
            && let Some(cell) = selection.cursor
        {
            inspect(grid, selection, cell, actions);
        }
    }
}

fn display_units(text: &str, max_chars: usize) -> f32 {
    text.chars()
        .take(max_chars)
        .map(|c| {
            if c.is_ascii() {
                1.0
            } else if matches!(
                c as u32,
                0x1100..=0x115F
                    | 0x2E80..=0xA4CF
                    | 0xAC00..=0xD7A3
                    | 0xF900..=0xFAFF
                    | 0xFE10..=0xFE6F
                    | 0xFF00..=0xFF60
                    | 0xFFE0..=0xFFE6
                    | 0x20000..=0x2FFFD
            ) {
                1.9
            } else {
                1.2
            }
        })
        .sum()
}

fn auto_column_width(grid: &db::Grid, col: usize, font: f32, settings: &Results) -> f32 {
    let name = grid.columns.get(col).map_or("", String::as_str);
    let sample = grid
        .rows
        .iter()
        .take(40)
        .filter_map(|row| row.get(col))
        .map(|cell| display_units(cell.text().split(['\n', '\r']).next().unwrap_or(""), 36))
        .fold(0.0_f32, f32::max);
    let scale = font / 13.0;
    let mut label_width = display_units(name, 40) * 8.2;
    if let Some(meta) = grid.column_meta.get(col) {
        if settings.show_column_types && !meta.type_name.is_empty() {
            label_width = label_width.max(display_units(&meta.type_name, 26) * 6.8);
        }
        if settings.show_column_comments && !meta.comment.is_empty() {
            label_width = label_width.max(display_units(&meta.comment, 20) * 7.2);
        }
    }
    let sample_width = sample * 8.0 * scale;
    let max_width = f32::from(settings.max_auto_column_width).max(140.0) * scale.max(1.0);
    (label_width.max(sample_width) + 28.0).clamp(96.0, max_width)
}

fn header_height_for(grid: &db::Grid, settings: &Results) -> (f32, bool, bool) {
    let has_types =
        settings.show_column_types && grid.column_meta.iter().any(|m| !m.type_name.is_empty());
    let has_comments =
        settings.show_column_comments && grid.column_meta.iter().any(|m| !m.comment.is_empty());
    let height = match (has_types, has_comments) {
        (false, false) => HEADER_SINGLE,
        (true, true) => HEADER_THREE_LINE,
        _ => HEADER_TWO_LINE,
    };
    (height, has_types, has_comments)
}

pub(super) fn row_summary(grid: &db::Grid) -> String {
    let base = if grid.more_rows {
        msg!("{} rows (more)", "{} 行（还有更多）", grid.rows.len())
    } else if grid.rows.len() == grid.total_rows {
        msg!("{} rows", "{} 行", grid.total_rows)
    } else {
        msg!(
            "{} / {} rows",
            "{} / {} 行",
            grid.rows.len(),
            grid.total_rows
        )
    };
    if grid.truncated_cells {
        msg!("{base} · truncated", "{base} · 含截断值")
    } else {
        base
    }
}

pub(super) fn show(
    ui: &mut Ui,
    id: impl std::hash::Hash,
    grid: &db::Grid,
    selection: &mut Selection,
    paging: GridPaging,
    actions: &mut Vec<Action>,
    settings: &Results,
) {
    show_with_edits(
        ui, id, grid, selection, paging, None, false, actions, settings,
    );
}

#[allow(clippy::too_many_arguments)]
pub(super) fn show_with_edits(
    ui: &mut Ui,
    id: impl std::hash::Hash,
    grid: &db::Grid,
    selection: &mut Selection,
    paging: GridPaging,
    edits: Option<&TableEdits>,
    editable: bool,
    actions: &mut Vec<Action>,
    settings: &Results,
) {
    let id = Id::new(id);
    selection.ensure_view(grid);
    let total_visible = selection.visible_rows(grid.rows.len());
    let (page_start, page_rows, display_row_offset) = if paging.server_paged {
        selection.page_start = 0;
        (0, total_visible, paging.row_offset)
    } else {
        let (_, _, start, end) = selection.client_page_bounds(total_visible, settings.page_size);
        selection.page_start = start;
        (start, end.saturating_sub(start), start)
    };
    let visible_rows = page_rows;
    let count = selection.count();
    let viewport = ui.available_size();
    let row_height = f32::from(settings.row_height.max(settings.font_size + 7));
    let font = f32::from(settings.font_size);
    let (header_h, has_types, has_comments) = header_height_for(grid, settings);
    let body_height = header_h + visible_rows as f32 * row_height;

    if selection.col_widths.len() != grid.columns.len() {
        selection.col_widths = (0..grid.columns.len())
            .map(|i| auto_column_width(grid, i, font, settings))
            .collect();
    }
    let mut edges = Vec::with_capacity(grid.columns.len() + 1);
    edges.push(NUMBER);
    for &w in &selection.col_widths {
        edges.push(edges.last().copied().unwrap_or(NUMBER) + w);
    }
    let data_right = *edges.last().unwrap();
    let width = data_right.max(viewport.x);

    ScrollArea::both()
        .id_salt(id)
        .auto_shrink([false, false])
        .animated(false)
        .scroll_source(ScrollSource::SCROLL_BAR | ScrollSource::MOUSE_WHEEL)
        .show_viewport(ui, |ui, view| {
            let (rect, _) =
                ui.allocate_exact_size(vec2(width, body_height.max(viewport.y)), Sense::hover());
            let clip = ui.clip_rect().intersect(rect);
            let p = ui.painter_at(rect);
            let header = rect.top() + view.top();
            let body = Rect::from_min_max(
                pos2(rect.left() + NUMBER, header + header_h),
                pos2(rect.left() + data_right, rect.top() + body_height),
            )
            .intersect(clip);
            let hit = |pos: Pos2| {
                if pos.x < rect.left() + NUMBER || pos.y < rect.top() + header_h {
                    return None;
                }
                let row = ((pos.y - rect.top() - header_h) / row_height) as usize;
                let col = edges
                    .partition_point(|&x| x <= pos.x - rect.left())
                    .saturating_sub(1);
                (row < visible_rows && col < grid.columns.len()).then_some(Cell { row, col })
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
                    pos2(rect.left() + right, header + header_h),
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
                selection.select_columns(0, col, visible_rows);
                response.request_focus();
            }
            let mut hovered_column = None;
            let mut resize_delta: Option<(usize, f32)> = None;
            let mut auto_fit_col: Option<usize> = None;
            for col in first_col..last_col {
                let right_edge = rect.left() + edges[col + 1];
                let resize_rect = Rect::from_min_max(
                    pos2(right_edge - 4.0, header),
                    pos2(right_edge + 4.0, header + header_h),
                );
                let resize_resp = ui
                    .interact(
                        resize_rect,
                        id.with(("resize col", col)),
                        Sense::click_and_drag(),
                    )
                    .on_hover_cursor(CursorIcon::ResizeHorizontal);
                if resize_resp.double_clicked() {
                    auto_fit_col = Some(col);
                } else if resize_resp.dragged_by(PointerButton::Primary) {
                    let dx = resize_resp.drag_delta().x;
                    if dx != 0.0 {
                        resize_delta = Some((col, dx));
                    }
                }

                let col_tooltip = match grid.column_meta.get(col) {
                    Some(meta) if !meta.type_name.is_empty() || !meta.comment.is_empty() => {
                        let mut tip = grid.columns[col].clone();
                        if !meta.type_name.is_empty() {
                            let pk = if meta.is_primary_key { " · PK" } else { "" };
                            tip.push_str(&format!(" ({}{})", meta.type_name, pk));
                        }
                        if !meta.comment.is_empty() {
                            tip.push('\n');
                            tip.push_str(&meta.comment);
                        }
                        tip.push('\n');
                        tip.push_str(tr("Click to select · Double-click to sort"));
                        tip
                    }
                    _ => tr("Click to select · Double-click to sort").to_owned(),
                };
                let click_rect = Rect::from_min_max(
                    pos2(rect.left() + edges[col] + 2.0, header),
                    pos2(
                        (right_edge - 4.0).max(rect.left() + edges[col] + 4.0),
                        header + header_h,
                    ),
                );
                let header_response = ui
                    .interact(click_rect, id.with(("select column", col)), Sense::click())
                    .on_hover_text(col_tooltip)
                    .on_hover_cursor(CursorIcon::PointingHand);
                if header_response.double_clicked() {
                    selection.cycle_sort(col);
                    response.request_focus();
                } else if header_response.clicked() {
                    let ctrl = ui.input(|input| input.modifiers.ctrl || input.modifiers.mac_cmd);
                    selection.click_column(col, visible_rows, ctrl);
                    response.request_focus();
                }
                context_menu(&header_response, |ui| {
                    if ui.button(tr("Sort ascending")).clicked() {
                        selection.sort = Some((col, true));
                        ui.close();
                    }
                    if ui.button(tr("Sort descending")).clicked() {
                        selection.sort = Some((col, false));
                        ui.close();
                    }
                    if selection.sort.is_some() && ui.button(tr("Clear sort")).clicked() {
                        selection.sort = None;
                        ui.close();
                    }
                    ui.separator();
                    if ui.button(tr("Auto-fit column")).clicked() {
                        auto_fit_col = Some(col);
                        ui.close();
                    }
                    if ui.button(tr("Copy column name")).clicked() {
                        ui.ctx().copy_text(db::identifier(&grid.columns[col]));
                        ui.close();
                    }
                });
                if header_response.hovered() {
                    hovered_column = Some(col);
                }
            }
            if let Some((col, dx)) = resize_delta {
                selection.col_widths[col] = (selection.col_widths[col] + dx).clamp(54.0, 920.0);
                ui.ctx().request_repaint();
            }
            if let Some(col) = auto_fit_col {
                selection.col_widths[col] = auto_column_width(grid, col, font, settings);
                ui.ctx().request_repaint();
            }

            handle_input(
                ui,
                &response,
                hit,
                grid,
                visible_rows,
                selection,
                actions,
                settings.copy_headers,
                editable,
            );
            if selection.count() != count {
                ui.ctx().request_repaint();
            }
            if std::mem::take(&mut selection.scroll_to_cursor)
                && let Some(c) = selection.cursor
                && c.col + 1 < edges.len()
            {
                let y = rect.top() + header_h + c.row as f32 * row_height;
                let target = Rect::from_min_max(
                    pos2(rect.left() + edges[c.col], y),
                    pos2(rect.left() + edges[c.col + 1], y + row_height),
                );
                ui.scroll_to_rect(target, None);
            }
            let hovered = response.hover_pos().and_then(hit);

            let first_row = ((view.top() - header_h) / row_height).floor().max(0.0) as usize;
            let last_row = (((view.bottom() - header_h) / row_height).ceil().max(0.0) as usize)
                .min(visible_rows);
            for vrow in first_row..last_row {
                let srow = selection.source_row(vrow).unwrap_or(page_start + vrow);
                let row_deleted = edits.is_some_and(|e| e.deleted_rows.contains(&srow));
                let y = rect.top() + header_h + vrow as f32 * row_height;
                let band = Rect::from_min_size(pos2(rect.left(), y), vec2(width, row_height));
                if row_deleted {
                    p.rect_filled(band, 0, palette().error_bg);
                } else if settings.stripes && vrow % 2 == 1 {
                    p.rect_filled(band, 0, palette().stripe);
                }
                p.hline(
                    band.x_range(),
                    band.bottom(),
                    Stroke::new(1.0_f32, palette().border),
                );
                if view.left() < NUMBER {
                    let num_rect =
                        Rect::from_min_size(pos2(rect.left(), y), vec2(NUMBER, row_height));
                    let num_resp = ui
                        .interact(num_rect, id.with(("row num", vrow)), Sense::click())
                        .on_hover_cursor(CursorIcon::PointingHand);
                    if num_resp.clicked() {
                        selection.select_row(vrow, grid.columns.len());
                        response.request_focus();
                    }
                    let display_num = if paging.server_paged {
                        display_row_offset + srow + 1
                    } else if selection.sort.is_none() && selection.filter.trim().is_empty() {
                        display_row_offset + vrow + 1
                    } else {
                        srow + 1
                    };
                    p.text(
                        pos2(rect.left() + NUMBER - 10.0, y + row_height * 0.5),
                        Align2::RIGHT_CENTER,
                        if row_deleted {
                            format!("-{display_num}")
                        } else {
                            display_num.to_string()
                        },
                        FontId::monospace(11.5),
                        if row_deleted {
                            palette().error
                        } else {
                            palette().muted
                        },
                    );
                }
                for col in first_col..last_col {
                    let Some(orig_value) = selection.cell_ref(grid, vrow, col) else {
                        continue;
                    };
                    let staged = edits.and_then(|e| e.updates.get(&(srow, col)));
                    let owned_cell;
                    let value = match staged {
                        Some(None) => &db::Cell::Null,
                        Some(Some(s)) => {
                            owned_cell = db::Cell::Text(s.clone());
                            &owned_cell
                        }
                        None => orig_value,
                    };
                    let cell = Cell { row: vrow, col };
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
                    } else if staged.is_some() && !row_deleted {
                        p.rect_filled(bounds.shrink(0.6), 0, palette().warn_bg);
                    } else if hovered == Some(cell) {
                        p.rect_filled(bounds, 0, palette().soft);
                    }
                    let is_numeric = grid
                        .column_meta
                        .get(col)
                        .is_some_and(|meta| meta.is_numeric);
                    let cell_clip = bounds.shrink2(vec2(6.0, 0.0)).intersect(clip);
                    if matches!(value, db::Cell::Null) {
                        match settings.null_style {
                            NullStyle::Badge => {
                                let badge_size = vec2(38.0, (row_height - 8.0).clamp(14.0, 19.0));
                                let badge_x = if is_numeric {
                                    (bounds.right() - 10.0 - badge_size.x).max(bounds.left() + 8.0)
                                } else {
                                    bounds.left() + 9.0
                                };
                                let badge = Rect::from_min_size(
                                    pos2(badge_x, bounds.center().y - badge_size.y * 0.5),
                                    badge_size,
                                );
                                let clipped = p.with_clip_rect(cell_clip);
                                clipped.rect_filled(badge, 3, palette().canvas);
                                clipped.rect_stroke(
                                    badge,
                                    3,
                                    Stroke::new(1.0_f32, palette().border),
                                    StrokeKind::Inside,
                                );
                                clipped.text(
                                    badge.center(),
                                    Align2::CENTER_CENTER,
                                    "NULL",
                                    FontId::monospace((font - 2.0).max(9.5)),
                                    palette().muted,
                                );
                            }
                            NullStyle::Text => {
                                let (pos, align) = if is_numeric {
                                    (
                                        pos2(bounds.right() - 10.0, bounds.center().y),
                                        Align2::RIGHT_CENTER,
                                    )
                                } else {
                                    (
                                        pos2(bounds.left() + 10.0, bounds.center().y),
                                        Align2::LEFT_CENTER,
                                    )
                                };
                                p.with_clip_rect(cell_clip).text(
                                    pos,
                                    align,
                                    "NULL",
                                    FontId::monospace(font),
                                    palette().muted,
                                );
                            }
                            NullStyle::Empty => {}
                        }
                    } else {
                        let first_line =
                            value.text().split(['\n', '\r']).next().unwrap_or_default();
                        let mut chars = first_line.chars();
                        let mut label: String = chars.by_ref().take(64).collect();
                        if (chars.next().is_some()
                            || first_line.len() < value.text().len()
                            || matches!(value, db::Cell::Truncated(_)))
                            && !label.ends_with('…')
                        {
                            label.push('…');
                        }
                        let (pos, align) = if is_numeric {
                            (
                                pos2(bounds.right() - 10.0, bounds.center().y),
                                Align2::RIGHT_CENTER,
                            )
                        } else {
                            (
                                pos2(bounds.left() + 10.0, bounds.center().y),
                                Align2::LEFT_CENTER,
                            )
                        };
                        p.with_clip_rect(cell_clip).text(
                            pos,
                            align,
                            label,
                            FontId::monospace(font),
                            palette().ink,
                        );
                    }
                }
            }
            let head = Rect::from_min_size(pos2(rect.left(), header), vec2(width, header_h));
            p.rect_filled(head, 0, palette().canvas);
            p.hline(
                head.x_range(),
                head.bottom(),
                Stroke::new(1.0_f32, palette().border),
            );
            if view.left() < NUMBER {
                if corner.hovered()
                    || (visible_rows > 0 && selection.count() == visible_rows * grid.columns.len())
                {
                    p.rect_filled(header_rect(0.0, NUMBER).shrink(0.6), 0, palette().soft);
                }
                p.text(
                    pos2(rect.left() + NUMBER - 10.0, head.center().y),
                    Align2::RIGHT_CENTER,
                    "#",
                    FontId::monospace(12.0),
                    palette().muted,
                );
            }
            for col in first_col..last_col {
                if hovered_column == Some(col) || selection.column_selected(col, visible_rows) {
                    p.rect_filled(
                        header_rect(edges[col], edges[col + 1]).shrink(0.6),
                        0,
                        palette().soft,
                    );
                }
                let x = rect.left() + edges[col];
                let right = rect.left() + edges[col + 1];
                let sort_dir = selection
                    .sort
                    .and_then(|(c, asc)| (c == col).then_some(asc));
                let right_reserve = if sort_dir.is_some() { 20.0 } else { 6.0 };
                let bounds = Rect::from_min_max(
                    pos2(x + 6.0, header),
                    pos2((right - right_reserve).max(x + 6.0), header + header_h),
                );
                if settings.column_lines {
                    p.vline(
                        x,
                        Rangef::new(header, (rect.top() + body_height).min(clip.bottom())),
                        Stroke::new(1.0_f32, palette().border),
                    );
                }
                let clipped_head = p.with_clip_rect(bounds.intersect(clip));
                let meta = grid.column_meta.get(col);
                let type_text = meta
                    .filter(|_| has_types)
                    .map(|m| m.type_name.as_str())
                    .filter(|t| !t.is_empty());
                let comment_text = meta
                    .filter(|_| has_comments)
                    .map(|m| m.comment.as_str())
                    .filter(|c| !c.is_empty());

                if !has_types && !has_comments {
                    clipped_head.text(
                        pos2(x + 10.0, head.center().y),
                        Align2::LEFT_CENTER,
                        &grid.columns[col],
                        FontId::proportional(12.5),
                        palette().ink,
                    );
                } else if has_types && has_comments {
                    let name_line = if let Some(ty) = type_text {
                        format!("{}  ·  {ty}", grid.columns[col])
                    } else {
                        grid.columns[col].clone()
                    };
                    clipped_head.text(
                        pos2(x + 10.0, header + 15.0),
                        Align2::LEFT_CENTER,
                        name_line,
                        FontId::proportional(12.0),
                        palette().ink,
                    );
                    if let Some(comment) = comment_text {
                        clipped_head.text(
                            pos2(x + 10.0, header + 34.0),
                            Align2::LEFT_CENTER,
                            comment,
                            FontId::proportional(10.5),
                            palette().accent,
                        );
                    }
                } else {
                    clipped_head.text(
                        pos2(x + 10.0, header + 14.0),
                        Align2::LEFT_CENTER,
                        &grid.columns[col],
                        FontId::proportional(12.0),
                        palette().ink,
                    );
                    if let Some(sub) = comment_text.or(type_text) {
                        let sub_color = if comment_text.is_some() {
                            palette().accent
                        } else {
                            palette().muted
                        };
                        let sub_font = if comment_text.is_some() {
                            FontId::proportional(10.5)
                        } else {
                            FontId::monospace(10.0)
                        };
                        clipped_head.text(
                            pos2(x + 10.0, header + 32.0),
                            Align2::LEFT_CENTER,
                            sub,
                            sub_font,
                            sub_color,
                        );
                    }
                }
                if let Some(asc) = sort_dir {
                    p.text(
                        pos2(right - 10.0, head.center().y),
                        Align2::CENTER_CENTER,
                        if asc { "▲" } else { "▼" },
                        FontId::proportional(9.5),
                        palette().accent,
                    );
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> db::Grid {
        db::Grid {
            columns: vec!["First".into(), "Second".into(), "Third".into()],
            column_meta: Vec::new(),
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
            more_rows: false,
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
                        GridPaging::default(),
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

    #[test]
    fn sort_filter_numeric_stats_and_multi_format_copy_work() {
        let grid = db::Grid {
            columns: vec!["id".into(), "name".into()],
            column_meta: vec![
                db::ColumnMeta {
                    name: "id".into(),
                    is_numeric: true,
                    org_table: "users".into(),
                    ..Default::default()
                },
                db::ColumnMeta {
                    name: "name".into(),
                    org_table: "users".into(),
                    ..Default::default()
                },
            ],
            rows: vec![
                vec![db::Cell::Text("10".into()), db::Cell::Text("Bob".into())],
                vec![db::Cell::Text("2".into()), db::Cell::Text("Alice".into())],
                vec![db::Cell::Text("30".into()), db::Cell::Null],
            ],
            total_rows: 3,
            truncated_cells: false,
            more_rows: false,
        };
        let mut sel = Selection {
            sort: Some((0, true)),
            ..Default::default()
        };
        sel.ensure_view(&grid);
        assert_eq!(sel.source_row(0), Some(1));
        assert_eq!(sel.source_row(1), Some(0));
        assert_eq!(sel.source_row(2), Some(2));
        sel.select_columns(0, 0, 3);
        let stats = sel.numeric_stats(&grid).unwrap();
        assert_eq!(
            (stats.count, stats.sum, stats.min, stats.max),
            (3, 42.0, 2.0, 30.0)
        );
        assert_eq!(sel.copy_as_sql_in(&grid).unwrap(), "(2, 10, 30)");
        sel.select_row(0, 2);
        assert_eq!(
            sel.copy_as_sql_insert(&grid).unwrap(),
            "INSERT INTO `users` (`id`, `name`) VALUES (2, 'Alice');\n"
        );
        let json = sel.copy_as_json(&grid).unwrap();
        assert!(json.contains("\"name\": \"Alice\"") && json.contains("\"id\": 2"));
        sel.filter = "bob".into();
        sel.ensure_view(&grid);
        assert_eq!(sel.visible_rows(grid.rows.len()), 1);
        assert_eq!(sel.source_row(0), Some(0));
    }
}
