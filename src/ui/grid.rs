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

#[derive(Default)]
pub(super) struct GridExtras<'a> {
    pub masking: Option<(&'a crate::preferences::MaskingSettings, bool)>,
    pub foreign_keys: &'a [db::TableForeignKeyDef],
    pub fk_profile: Option<&'a str>,
}

fn find_fk_for_column<'a>(
    fks: &'a [db::TableForeignKeyDef],
    col_name: &str,
) -> Option<(&'a db::TableForeignKeyDef, usize)> {
    for fk in fks {
        if let Some(pos) = fk
            .columns
            .iter()
            .position(|c| c.eq_ignore_ascii_case(col_name))
            && pos < fk.referenced_columns.len()
        {
            return Some((fk, pos));
        }
    }
    None
}

fn display_cell_text(
    grid: &db::Grid,
    scol: usize,
    value: &db::Cell,
    masking: Option<(&crate::preferences::MaskingSettings, bool)>,
) -> (String, bool) {
    if let Some((cfg, active)) = masking
        && active
        && !matches!(value, db::Cell::Null)
        && let Some(col_name) = grid.columns.get(scol)
        && cfg.matches_column(col_name)
    {
        return (
            crate::preferences::MaskingSettings::mask_value(col_name, value.text()),
            true,
        );
    }
    (value.text().to_owned(), false)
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

#[derive(Clone)]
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

#[derive(Clone, Default)]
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
    col_order: Vec<usize>,
    col_drag: Option<(usize, usize)>,
    row_order: Vec<usize>,
    cache_key: (usize, usize, Option<(usize, bool)>, String),
    scroll_to_cursor: bool,
    pub form_row: usize,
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

    pub(super) fn column_order(&self) -> &[usize] {
        &self.col_order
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

    fn ensure_col_order(&mut self, col_count: usize) {
        if self.col_order.len() != col_count {
            self.col_order = (0..col_count).collect();
            self.col_drag = None;
        }
    }

    pub(super) fn source_col(&self, display_col: usize) -> usize {
        self.col_order
            .get(display_col)
            .copied()
            .unwrap_or(display_col)
    }

    fn move_column(&mut self, from: usize, to: usize) {
        let len = self.col_order.len();
        if from >= len || to > len {
            return;
        }
        let target = if to > from { to - 1 } else { to }.min(len - 1);
        if target == from {
            return;
        }
        let col = self.col_order.remove(from);
        self.col_order.insert(target, col);
        self.clear_selection();
    }

    fn has_custom_col_order(&self) -> bool {
        self.col_order.iter().enumerate().any(|(i, &c)| i != c)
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
        Some((self.source_row(cell.row)?, self.source_col(cell.col)))
    }

    pub(super) fn ordered_rows(&mut self, grid: &db::Grid) -> &[usize] {
        self.ensure_view(grid);
        &self.row_order
    }

    pub(super) fn sync_form_row_from_cursor(&mut self) {
        if let Some(cell) = self.cursor {
            self.form_row = self.page_start.saturating_add(cell.row);
        }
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
                let scol = self.source_col(col);
                let Some(val) = row.get(scol) else {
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
        if count >= 2 {
            Some(NumericStats {
                count,
                sum,
                avg: sum / count as f64,
                min,
                max,
            })
        } else {
            None
        }
    }

    fn cell_ref<'a>(&self, grid: &'a db::Grid, vrow: usize, col: usize) -> Option<&'a db::Cell> {
        let srow = self.source_row(vrow)?;
        grid.rows.get(srow)?.get(self.source_col(col))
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
                .write_record(
                    export_cols
                        .iter()
                        .map(|&col| &grid.columns[self.source_col(col)]),
                )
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
            .map(|&c| db::identifier(&grid.columns[self.source_col(c)]))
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
                    let scol = self.source_col(col);
                    let is_num = grid.column_meta.get(scol).is_some_and(|m| m.is_numeric);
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
                let scol = self.source_col(col);
                let is_num = grid.column_meta.get(scol).is_some_and(|m| m.is_numeric);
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
                let scol = self.source_col(col);
                let val = match self.cell_ref(grid, vrow, col) {
                    None | Some(db::Cell::Null) => serde_json::Value::Null,
                    Some(c) => {
                        let meta = grid.column_meta.get(scol);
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
                obj.insert(grid.columns[scol].clone(), val);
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
            out.push_str(&escape(&grid.columns[self.source_col(col)]));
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

    fn selected_source_rows(&self, visible_rows: usize) -> Vec<usize> {
        let mut rows = BTreeSet::new();
        if let Some(range) = self.range {
            for r in range.first.row..=range.last.row.min(visible_rows.saturating_sub(1)) {
                if let Some(srow) = self.source_row(r) {
                    rows.insert(srow);
                }
            }
        }
        if let Some(cols) = &self.columns
            && !cols.selected.is_empty()
        {
            for r in 0..visible_rows {
                if let Some(srow) = self.source_row(r) {
                    rows.insert(srow);
                }
            }
        }
        for cell in &self.toggles {
            if let Some(srow) = self.source_row(cell.row) {
                rows.insert(srow);
            }
        }
        if rows.is_empty()
            && let Some(cur) = self.cursor
            && let Some(srow) = self.source_row(cur.row)
        {
            rows.insert(srow);
        }
        rows.into_iter().collect()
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
    sql_literal_typed(cell, is_numeric, false, false)
}

pub(crate) fn sql_literal_typed(
    cell: Option<&db::Cell>,
    is_numeric: bool,
    is_binary: bool,
    no_backslash_escapes: bool,
) -> String {
    match cell {
        None | Some(db::Cell::Null) => "NULL".into(),
        Some(c) => {
            let text = c.text();
            if is_binary && let Some(hex_lit) = db::format_binary_hex_literal(text) {
                return hex_lit;
            }
            if is_numeric && db::is_sql_decimal_literal(text) {
                text.to_owned()
            } else {
                db::format_sql_string(text, no_backslash_escapes)
            }
        }
    }
}

fn inspect(
    grid: &db::Grid,
    selection: &Selection,
    cell: Cell,
    masking: Option<(&crate::preferences::MaskingSettings, bool)>,
    actions: &mut Vec<Action>,
) {
    if let Some(value) = selection.cell_ref(grid, cell.row, cell.col) {
        let orig_row = selection.source_row(cell.row).unwrap_or(cell.row);
        let scol = selection.source_col(cell.col);
        let (shown, _) = display_cell_text(grid, scol, value, masking);
        actions.push(Action::Cell(
            msg!(
                "{} · Row {}",
                "{} · 第 {} 行",
                grid.columns[scol],
                orig_row + 1
            ),
            shown,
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
    extras: &GridExtras<'_>,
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
        let mut jumped_fk = false;
        if modifiers.ctrl
            && !modifiers.shift
            && let Some(pid) = extras.fk_profile
            && !extras.foreign_keys.is_empty()
        {
            let scol = selection.source_col(cell.col);
            if let Some(col_name) = grid.columns.get(scol)
                && let Some((fk, idx)) = find_fk_for_column(extras.foreign_keys, col_name)
                && let Some(val) = selection.cell_ref(grid, cell.row, cell.col)
                && !matches!(val, db::Cell::Null)
            {
                actions.push(Action::JumpForeignKey {
                    profile: pid.to_owned(),
                    schema: fk.referenced_schema.clone(),
                    table: fk.referenced_table.clone(),
                    column: fk.referenced_columns[idx].clone(),
                    value: val.text().to_owned(),
                });
                jumped_fk = true;
            }
        }
        if !jumped_fk {
            selection.click(cell, modifiers);
            if response.double_clicked_by(primary) && !modifiers.shift && !modifiers.ctrl {
                inspect(grid, selection, cell, extras.masking, actions);
            }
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
                inspect(grid, selection, cell, extras.masking, actions);
            }
            ui.close();
        }
        // Foreign-key jump to parent row
        if let Some(pid) = extras.fk_profile
            && !extras.foreign_keys.is_empty()
            && let Some(cell) = selection.context_cell.or(selection.cursor)
        {
            let scol = selection.source_col(cell.col);
            if let Some(col_name) = grid.columns.get(scol)
                && let Some((fk, idx)) = find_fk_for_column(extras.foreign_keys, col_name)
                && let Some(val) = selection.cell_ref(grid, cell.row, cell.col)
                && !matches!(val, db::Cell::Null)
            {
                let target_col = &fk.referenced_columns[idx];
                let label = msg!(
                    "Jump to {}.{} = {}",
                    "跳转到 {}.{} = {}",
                    fk.referenced_table,
                    target_col,
                    val.text()
                );
                if ui.button(label).clicked() {
                    actions.push(Action::JumpForeignKey {
                        profile: pid.to_owned(),
                        schema: fk.referenced_schema.clone(),
                        table: fk.referenced_table.clone(),
                        column: target_col.clone(),
                        value: val.text().to_owned(),
                    });
                    ui.close();
                }
            }
        }
        // Compare 2 selected rows side-by-side
        let sel_rows = selection.selected_source_rows(visible_rows);
        if sel_rows.len() == 2 && ui.button(tr("Compare 2 selected rows")).clicked() {
            let r1 = sel_rows[0];
            let r2 = sel_rows[1];
            let fmt_row = |r: usize| -> Vec<String> {
                grid.rows
                    .get(r)
                    .map(|row| {
                        row.iter()
                            .enumerate()
                            .map(|(c, cell)| display_cell_text(grid, c, cell, extras.masking).0)
                            .collect()
                    })
                    .unwrap_or_default()
            };
            actions.push(Action::CompareRows {
                columns: grid.columns.clone(),
                left_label: msg!("Row {}", "第 {} 行", r1 + 1),
                right_label: msg!("Row {}", "第 {} 行", r2 + 1),
                left: fmt_row(r1),
                right: fmt_row(r2),
            });
            ui.close();
        }
        if editable {
            ui.separator();
            let active_cell = selection.context_cell.or(selection.cursor);
            let cell_target = active_cell.and_then(|c| {
                let srow = selection.source_row(c.row)?;
                let scol = selection.source_col(c.col);
                Some((srow, scol))
            });
            let cell_truncated = cell_target
                .and_then(|(r, c)| grid.rows.get(r).and_then(|row| row.get(c)))
                .is_some_and(|c| matches!(c, db::Cell::Truncated(_)));
            let cell_binary = cell_target
                .and_then(|(_, c)| grid.column_meta.get(c))
                .is_some_and(|m| m.is_binary);
            let can_edit_cell = cell_target.is_some() && !cell_truncated && !cell_binary;
            if ui
                .add_enabled(can_edit_cell, Button::new(tr("Edit cell…")))
                .on_disabled_hover_text(if cell_truncated {
                    tr("Truncated values (> 64 KiB) cannot be edited inline.")
                } else if cell_binary {
                    tr("Binary / BLOB values cannot be edited inline.")
                } else {
                    tr("Select a cell to edit.")
                })
                .clicked()
            {
                if let Some((srow, scol)) = cell_target {
                    actions.push(Action::EditCell(srow, scol));
                }
                ui.close();
            }
            if ui.button(tr("Revert cell edit")).clicked() {
                if let Some((srow, scol)) = cell_target {
                    actions.push(Action::RevertCellEdit(srow, scol));
                }
                ui.close();
            }
            if ui.button(tr("Toggle delete row")).clicked() {
                let mut rows: Vec<usize> = selection.selected_source_rows(visible_rows);
                if rows.is_empty()
                    && let Some((srow, _)) = cell_target
                {
                    rows.push(srow);
                }
                for srow in rows {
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
        } else if editable && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Delete)) {
            for srow in selection.selected_source_rows(visible_rows) {
                actions.push(Action::ToggleDeleteRow(srow));
            }
        } else if editable
            && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F2))
            && let Some((srow, col)) = selection.active_source_cell()
        {
            actions.push(Action::EditCell(srow, col));
        } else if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter))
            && let Some(cell) = selection.cursor
        {
            inspect(grid, selection, cell, extras.masking, actions);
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

#[cfg(test)]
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

#[cfg(test)]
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
    show_full(
        ui,
        id,
        grid,
        selection,
        paging,
        edits,
        editable,
        &GridExtras::default(),
        actions,
        settings,
    );
}

#[allow(clippy::too_many_arguments)]
pub(super) fn show_full(
    ui: &mut Ui,
    id: impl std::hash::Hash,
    grid: &db::Grid,
    selection: &mut Selection,
    paging: GridPaging,
    edits: Option<&TableEdits>,
    editable: bool,
    extras: &GridExtras<'_>,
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
    selection.ensure_col_order(grid.columns.len());
    let mut edges = Vec::with_capacity(grid.columns.len() + 1);
    edges.push(NUMBER);
    for dcol in 0..grid.columns.len() {
        let scol = selection.source_col(dcol);
        edges.push(edges.last().copied().unwrap_or(NUMBER) + selection.col_widths[scol]);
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
            let data_top = header + header_h;
            let data_clip =
                clip.intersect(Rect::from_min_max(pos2(clip.left(), data_top), clip.max));
            let body = Rect::from_min_max(
                pos2(rect.left() + NUMBER, data_top),
                pos2(rect.left() + data_right, rect.top() + body_height),
            )
            .intersect(data_clip);
            let hit = |pos: Pos2| {
                if pos.x < rect.left() + NUMBER || pos.y < data_top {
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

            handle_input(
                ui,
                &response,
                hit,
                grid,
                visible_rows,
                selection,
                extras,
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
            let hovered = if selection.col_drag.is_none() {
                response.hover_pos().and_then(hit)
            } else {
                None
            };

            let first_row = ((view.top() - header_h) / row_height).floor().max(0.0) as usize;
            let last_row = (((view.bottom() - header_h) / row_height).ceil().max(0.0) as usize)
                .min(visible_rows);
            for vrow in first_row..last_row {
                let srow = selection.source_row(vrow).unwrap_or(page_start + vrow);
                let row_deleted = edits.is_some_and(|e| e.deleted_rows.contains(&srow));
                let y = rect.top() + header_h + vrow as f32 * row_height;
                if y + row_height <= data_top {
                    continue;
                }
                let band = Rect::from_min_size(pos2(rect.left(), y), vec2(data_right, row_height));
                let row_painter = p.with_clip_rect(data_clip);
                if row_deleted {
                    row_painter.rect_filled(band, 0, palette().error_bg);
                } else if settings.stripes && vrow % 2 == 1 {
                    row_painter.rect_filled(band, 0, palette().stripe);
                }
                row_painter.hline(
                    band.x_range(),
                    band.bottom(),
                    Stroke::new(1.0_f32, palette().border),
                );
                if view.left() < NUMBER {
                    let num_rect =
                        Rect::from_min_size(pos2(rect.left(), y), vec2(NUMBER, row_height))
                            .intersect(data_clip);
                    if num_rect.is_positive() {
                        let num_resp = ui
                            .interact(num_rect, id.with(("row num", vrow)), Sense::click())
                            .on_hover_cursor(CursorIcon::PointingHand);
                        if num_resp.clicked() {
                            selection.select_row(vrow, grid.columns.len());
                            response.request_focus();
                        }
                    }
                    let display_num = if paging.server_paged {
                        display_row_offset + srow + 1
                    } else if selection.sort.is_none() && selection.filter.trim().is_empty() {
                        display_row_offset + vrow + 1
                    } else {
                        srow + 1
                    };
                    row_painter.text(
                        pos2(rect.left() + NUMBER - 10.0, y + row_height * 0.5),
                        Align2::RIGHT_CENTER,
                        if row_deleted {
                            format!("-{display_num}")
                        } else {
                            display_num.to_string()
                        },
                        results_font_id(ui.ctx(), 11.5),
                        if row_deleted {
                            palette().error
                        } else {
                            palette().muted
                        },
                    );
                }
                for dcol in first_col..last_col {
                    let scol = selection.source_col(dcol);
                    let Some(orig_value) = selection.cell_ref(grid, vrow, dcol) else {
                        continue;
                    };
                    let staged = edits.and_then(|e| e.updates.get(&(srow, scol)));
                    let owned_cell;
                    let value = match staged {
                        Some(None) => &db::Cell::Null,
                        Some(Some(s)) => {
                            owned_cell = db::Cell::Text(s.clone());
                            &owned_cell
                        }
                        None => orig_value,
                    };
                    let cell = Cell {
                        row: vrow,
                        col: dcol,
                    };
                    let bounds = Rect::from_min_max(
                        pos2(rect.left() + edges[dcol], y),
                        pos2(rect.left() + edges[dcol + 1], y + row_height),
                    );
                    if selection.contains(cell) {
                        row_painter.rect_filled(bounds.shrink(0.6), 0, palette().selection);
                        if selection.cursor == Some(cell) && response.has_focus() {
                            row_painter.rect_stroke(
                                bounds.shrink(1.0),
                                0,
                                Stroke::new(1.0_f32, palette().accent),
                                StrokeKind::Inside,
                            );
                        }
                    } else if staged.is_some() && !row_deleted {
                        row_painter.rect_filled(bounds.shrink(0.6), 0, palette().warn_bg);
                    } else if hovered == Some(cell) {
                        row_painter.rect_filled(bounds, 0, palette().soft);
                    }
                    let is_numeric = grid
                        .column_meta
                        .get(scol)
                        .is_some_and(|meta| meta.is_numeric);
                    let cell_clip = bounds.shrink2(vec2(6.0, 0.0)).intersect(data_clip);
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
                                    results_font_id(ui.ctx(), (font - 2.0).max(9.5)),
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
                                    results_font_id(ui.ctx(), font),
                                    palette().muted,
                                );
                            }
                            NullStyle::Empty => {}
                        }
                    } else {
                        let (display_raw, is_masked) =
                            display_cell_text(grid, scol, value, extras.masking);
                        let is_fk_cell = extras.fk_profile.is_some()
                            && !extras.foreign_keys.is_empty()
                            && grid.columns.get(scol).is_some_and(|c| {
                                find_fk_for_column(extras.foreign_keys, c).is_some()
                            });
                        let first_line = display_raw.split(['\n', '\r']).next().unwrap_or_default();
                        let mut chars = first_line.chars();
                        let mut label: String = chars.by_ref().take(64).collect();
                        if (chars.next().is_some()
                            || first_line.len() < display_raw.len()
                            || (!is_masked && matches!(value, db::Cell::Truncated(_))))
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
                        let text_color = if is_masked {
                            palette().warn
                        } else if is_fk_cell
                            && hovered == Some(cell)
                            && ui.input(|i| i.modifiers.ctrl)
                        {
                            palette().accent
                        } else {
                            palette().ink
                        };
                        p.with_clip_rect(cell_clip).text(
                            pos,
                            align,
                            label,
                            results_font_id(ui.ctx(), font),
                            text_color,
                        );
                    }
                }
            }

            // Register sticky header hit-tests AFTER scrolled data rows so `#` and column
            // headers always retain click/drag priority at every scroll offset.
            let corner_rect = Rect::from_min_max(
                pos2(rect.left() + view.left(), header),
                pos2(rect.left() + view.left() + NUMBER, header + header_h),
            );
            let corner = ui
                .interact(corner_rect, id.with("select all"), Sense::click())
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
            let mut reset_order = false;
            for dcol in first_col..last_col {
                let scol = selection.source_col(dcol);
                let right_edge = rect.left() + edges[dcol + 1];
                let resize_rect = Rect::from_min_max(
                    pos2(right_edge - 4.0, header),
                    pos2(right_edge + 4.0, header + header_h),
                );
                let resize_resp = ui
                    .interact(
                        resize_rect,
                        id.with(("resize col", scol)),
                        Sense::click_and_drag(),
                    )
                    .on_hover_cursor(CursorIcon::ResizeHorizontal);
                if resize_resp.double_clicked() {
                    auto_fit_col = Some(scol);
                } else if resize_resp.dragged_by(PointerButton::Primary) {
                    let dx = resize_resp.drag_delta().x;
                    if dx != 0.0 {
                        resize_delta = Some((scol, dx));
                    }
                }

                let col_tooltip = match grid.column_meta.get(scol) {
                    Some(meta) if !meta.type_name.is_empty() || !meta.comment.is_empty() => {
                        let mut tip = grid.columns[scol].clone();
                        if !meta.type_name.is_empty() {
                            let pk = if meta.is_primary_key { " · PK" } else { "" };
                            tip.push_str(&format!(" ({}{})", meta.type_name, pk));
                        }
                        if !meta.comment.is_empty() {
                            tip.push('\n');
                            tip.push_str(&meta.comment);
                        }
                        tip.push('\n');
                        tip.push_str(tr(
                            "Click to select · Double-click to sort · Drag to reorder",
                        ));
                        tip
                    }
                    _ => tr("Click to select · Double-click to sort · Drag to reorder").to_owned(),
                };
                let click_rect = Rect::from_min_max(
                    pos2(
                        (rect.left() + edges[dcol] + 2.0).max(corner_rect.right()),
                        header,
                    ),
                    pos2(
                        (right_edge - 4.0).max(rect.left() + edges[dcol] + 4.0),
                        header + header_h,
                    ),
                );
                let header_response = ui
                    .interact(
                        click_rect,
                        id.with(("select column", scol)),
                        Sense::click_and_drag(),
                    )
                    .on_hover_text(col_tooltip)
                    .on_hover_cursor(if selection.col_drag.is_some() {
                        CursorIcon::Grabbing
                    } else {
                        CursorIcon::PointingHand
                    });
                if header_response.drag_started_by(PointerButton::Primary) {
                    selection.col_drag = Some((dcol, dcol));
                } else if header_response.double_clicked() {
                    selection.cycle_sort(scol);
                    response.request_focus();
                } else if header_response.clicked() {
                    let ctrl = ui.input(|input| input.modifiers.ctrl || input.modifiers.mac_cmd);
                    selection.click_column(dcol, visible_rows, ctrl);
                    response.request_focus();
                }
                context_menu(&header_response, |ui| {
                    if ui.button(tr("Sort ascending")).clicked() {
                        selection.sort = Some((scol, true));
                        ui.close();
                    }
                    if ui.button(tr("Sort descending")).clicked() {
                        selection.sort = Some((scol, false));
                        ui.close();
                    }
                    if selection.sort.is_some() && ui.button(tr("Clear sort")).clicked() {
                        selection.sort = None;
                        ui.close();
                    }
                    ui.separator();
                    if ui.button(tr("Auto-fit column")).clicked() {
                        auto_fit_col = Some(scol);
                        ui.close();
                    }
                    if selection.has_custom_col_order()
                        && ui.button(tr("Reset column order")).clicked()
                    {
                        reset_order = true;
                        ui.close();
                    }
                    if ui.button(tr("Copy column name")).clicked() {
                        ui.ctx().copy_text(db::identifier(&grid.columns[scol]));
                        ui.close();
                    }
                });
                if header_response.hovered() {
                    hovered_column = Some(dcol);
                }
            }
            if let Some((scol, dx)) = resize_delta {
                selection.col_widths[scol] = (selection.col_widths[scol] + dx).clamp(54.0, 920.0);
                ui.ctx().request_repaint();
            }
            if let Some(scol) = auto_fit_col {
                selection.col_widths[scol] = auto_column_width(grid, scol, font, settings);
                ui.ctx().request_repaint();
            }
            if reset_order {
                selection.col_order = (0..grid.columns.len()).collect();
                selection.clear_selection();
                ui.ctx().request_repaint();
            }

            let mut commit_reorder: Option<(usize, usize)> = None;
            if let Some((from_dcol, ref mut target_slot)) = selection.col_drag {
                if let Some(pos) = ui.input(|i| i.pointer.latest_pos()) {
                    let rel_x = pos.x - rect.left();
                    let mut best = 0usize;
                    for dcol in 0..grid.columns.len() {
                        let mid = 0.5 * (edges[dcol] + edges[dcol + 1]);
                        if rel_x > mid {
                            best = dcol + 1;
                        }
                    }
                    *target_slot = best;
                    let edge_scroll = if pos.x < clip.left() + NUMBER + 12.0 {
                        18.0
                    } else if pos.x > clip.right() - 16.0 {
                        -18.0
                    } else {
                        0.0
                    };
                    if edge_scroll != 0.0 {
                        ui.scroll_with_delta_animation(
                            vec2(edge_scroll, 0.0),
                            egui::style::ScrollAnimation::none(),
                        );
                        ui.ctx()
                            .request_repaint_after(std::time::Duration::from_millis(16));
                    }
                }
                if !ui.input(|i| i.pointer.primary_down()) {
                    commit_reorder = Some((from_dcol, *target_slot));
                }
            }

            let head = Rect::from_min_size(pos2(rect.left(), header), vec2(data_right, header_h));
            p.rect_filled(head, 0, palette().canvas);
            p.hline(
                head.x_range(),
                head.bottom(),
                Stroke::new(1.0_f32, palette().border),
            );
            for dcol in first_col..last_col {
                let scol = selection.source_col(dcol);
                let is_dragged = selection.col_drag.is_some_and(|(from, _)| from == dcol);
                if is_dragged {
                    p.rect_filled(
                        header_rect(edges[dcol], edges[dcol + 1]).shrink(0.6),
                        0,
                        palette().selection,
                    );
                } else if hovered_column == Some(dcol)
                    || selection.column_selected(dcol, visible_rows)
                {
                    p.rect_filled(
                        header_rect(edges[dcol], edges[dcol + 1]).shrink(0.6),
                        0,
                        palette().soft,
                    );
                }
                let x = rect.left() + edges[dcol];
                let right = rect.left() + edges[dcol + 1];
                let sort_dir = selection
                    .sort
                    .and_then(|(c, asc)| (c == scol).then_some(asc));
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
                let meta = grid.column_meta.get(scol);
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
                        &grid.columns[scol],
                        FontId::proportional(12.5),
                        palette().ink,
                    );
                } else if has_types && has_comments {
                    let name_line = if let Some(ty) = type_text {
                        format!("{}  ·  {ty}", grid.columns[scol])
                    } else {
                        grid.columns[scol].clone()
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
                        &grid.columns[scol],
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
            if !grid.columns.is_empty() && last_col == grid.columns.len() {
                let right_x = rect.left() + data_right - 0.5;
                if right_x >= clip.left() - 1.0 && right_x <= clip.right() + 1.0 {
                    let bottom = if settings.column_lines || data_right < viewport.x {
                        (rect.top() + body_height).min(clip.bottom())
                    } else {
                        (header + header_h).min(clip.bottom())
                    };
                    p.vline(
                        right_x,
                        Rangef::new(header, bottom),
                        Stroke::new(1.0_f32, palette().border),
                    );
                }
            }

            // Paint sticky `#` select-all corner on top of header cells so it stays clickable
            // regardless of horizontal or vertical scroll position.
            let corner_fill = if corner.hovered()
                || (visible_rows > 0 && selection.count() == visible_rows * grid.columns.len())
            {
                palette().soft
            } else {
                palette().canvas
            };
            p.rect_filled(corner_rect, 0, corner_fill);
            p.vline(
                corner_rect.right(),
                corner_rect.y_range(),
                Stroke::new(1.0_f32, palette().border),
            );
            p.hline(
                corner_rect.x_range(),
                corner_rect.bottom(),
                Stroke::new(1.0_f32, palette().border),
            );
            p.text(
                pos2(corner_rect.right() - 10.0, corner_rect.center().y),
                Align2::RIGHT_CENTER,
                "#",
                FontId::monospace(12.0),
                palette().muted,
            );

            // Paint drop-target bar and floating column ghost while dragging a header.
            if let Some((from_dcol, target_slot)) = selection.col_drag {
                if let Some(&slot_x) = edges.get(target_slot) {
                    let drop_x = rect.left() + slot_x;
                    p.vline(
                        drop_x,
                        Rangef::new(header, (rect.top() + body_height).min(clip.bottom())),
                        Stroke::new(2.5_f32, palette().accent),
                    );
                }
                if let Some(pos) = ui.input(|i| i.pointer.latest_pos()) {
                    let label = &grid.columns[selection.source_col(from_dcol)];
                    let fg_painter = ui
                        .ctx()
                        .layer_painter(LayerId::new(Order::Tooltip, id.with("col drag ghost")));
                    let galley = fg_painter.layout_no_wrap(
                        label.clone(),
                        FontId::proportional(12.0),
                        palette().ink,
                    );
                    let ghost = Rect::from_min_size(
                        pos + vec2(10.0, -14.0),
                        vec2(galley.size().x + 18.0, 24.0),
                    );
                    fg_painter.rect(
                        ghost,
                        5,
                        palette().surface,
                        Stroke::new(1.25_f32, palette().accent),
                        StrokeKind::Inside,
                    );
                    fg_painter.galley(
                        pos2(ghost.left() + 9.0, ghost.center().y - galley.size().y * 0.5),
                        galley,
                        palette().ink,
                    );
                }
            }
            if let Some((from, target)) = commit_reorder {
                selection.col_drag = None;
                selection.move_column(from, target);
                ui.ctx().request_repaint();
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

    #[test]
    fn select_all_corner_works_after_scrolling_down() {
        let ctx = Context::default();
        let grid = db::Grid {
            columns: vec!["id".into(), "name".into()],
            column_meta: vec![],
            rows: (1..=40)
                .map(|i| {
                    vec![
                        db::Cell::Text(i.to_string()),
                        db::Cell::Text(format!("r{i}")),
                    ]
                })
                .collect(),
            total_rows: 40,
            truncated_cells: false,
            more_rows: false,
        };
        let mut sel = Selection::default();
        let settings = Results::default();
        let screen = Some(Rect::from_min_size(Pos2::ZERO, vec2(420.0, 200.0)));
        let mut time = 0.0_f64;

        let mut render = |events: Vec<Event>| {
            time += 0.05;
            let mut actions = Vec::new();
            let _ = ctx.run(
                RawInput {
                    screen_rect: screen,
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                        show(
                            ui,
                            "scroll select all",
                            &grid,
                            &mut sel,
                            GridPaging::default(),
                            &mut actions,
                            &settings,
                        );
                    });
                },
            );
        };

        render(vec![]);
        // Scroll down several rows so row 1 slides underneath the sticky `#` header.
        let inside = pos2(120.0, 100.0);
        for _ in 0..4 {
            render(vec![
                Event::PointerMoved(inside),
                Event::MouseWheel {
                    unit: MouseWheelUnit::Point,
                    delta: vec2(0.0, -90.0),
                    modifiers: Modifiers::NONE,
                },
            ]);
        }
        render(vec![]);

        // Click the `#` select-all corner at top-left.
        let corner = pos2(24.0, 16.0);
        render(vec![
            Event::PointerMoved(corner),
            pointer(corner, true, Modifiers::NONE),
        ]);
        render(vec![pointer(corner, false, Modifiers::NONE)]);
        assert_eq!(
            sel.count(),
            grid.rows.len() * grid.columns.len(),
            "clicking # after scrolling down must select all cells"
        );
    }

    #[test]
    fn dragging_column_header_reorders_columns_and_copy_order() {
        let ctx = Context::default();
        let grid = sample();
        let mut sel = Selection::default();
        let settings = Results::default();
        let screen = Some(Rect::from_min_size(Pos2::ZERO, vec2(520.0, 220.0)));
        let mut time = 0.0_f64;

        let mut render = |sel: &mut Selection, events: Vec<Event>| {
            time += 0.05;
            let mut actions = Vec::new();
            let _ = ctx.run(
                RawInput {
                    screen_rect: screen,
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                        show(
                            ui,
                            "reorder cols",
                            &grid,
                            sel,
                            GridPaging::default(),
                            &mut actions,
                            &settings,
                        );
                    });
                },
            );
        };

        render(&mut sel, vec![]);
        // Drag column 0 ("First") past column 2 ("Third").
        let start = pos2(NUMBER + sel.col_widths[0] * 0.5, 16.0);
        let dest = pos2(
            NUMBER + sel.col_widths[0] + sel.col_widths[1] + sel.col_widths[2] - 8.0,
            16.0,
        );
        render(
            &mut sel,
            vec![
                Event::PointerMoved(start),
                pointer(start, true, Modifiers::NONE),
            ],
        );
        render(&mut sel, vec![Event::PointerMoved(start + vec2(14.0, 0.0))]);
        render(&mut sel, vec![Event::PointerMoved(dest)]);
        render(&mut sel, vec![pointer(dest, false, Modifiers::NONE)]);
        render(&mut sel, vec![]);

        assert_eq!(sel.col_order, vec![1, 2, 0]);
        sel.select_row(0, 3);
        let copied = sel.clipboard(&grid, true).unwrap();
        assert_eq!(copied, "Second\tThird\tFirst\ntwo\tfive\tone\n");
    }

    #[test]
    fn last_column_stops_at_content_width_with_closing_right_border() {
        let ctx = Context::default();
        let grid = sample();
        let mut sel = Selection::default();
        let settings = Results::default();
        let viewport_w = 1000.0;
        let mut actions = Vec::new();
        let out = ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(viewport_w, 260.0))),
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                    show(
                        ui,
                        "narrow cols in wide viewport",
                        &grid,
                        &mut sel,
                        GridPaging::default(),
                        &mut actions,
                        &settings,
                    );
                });
            },
        );

        let data_right = NUMBER + sel.col_widths.iter().sum::<f32>();
        assert!(
            data_right < viewport_w - 200.0,
            "expected narrow table in wide viewport: data_right={data_right}"
        );

        let mut max_painted_x = 0.0_f32;
        let mut has_closing_right_border = false;
        fn inspect_shape(
            shape: &Shape,
            data_right: f32,
            max_painted_x: &mut f32,
            has_closing_right_border: &mut bool,
        ) {
            match shape {
                Shape::Rect(r) => {
                    // Ignore the panel's own full-viewport background rect (if any).
                    if r.rect.height() < 120.0 {
                        *max_painted_x = max_painted_x.max(r.rect.right());
                    }
                }
                Shape::LineSegment { points: [a, b], .. } => {
                    *max_painted_x = max_painted_x.max(a.x.max(b.x));
                    if (a.x - b.x).abs() < 0.1
                        && (a.x - (data_right - 0.5)).abs() < 1.0
                        && (b.y - a.y).abs() > HEADER_SINGLE
                    {
                        *has_closing_right_border = true;
                    }
                }
                Shape::Vec(list) => {
                    for s in list {
                        inspect_shape(s, data_right, max_painted_x, has_closing_right_border);
                    }
                }
                _ => {}
            }
        }
        for cs in &out.shapes {
            inspect_shape(
                &cs.shape,
                data_right,
                &mut max_painted_x,
                &mut has_closing_right_border,
            );
        }

        assert!(
            max_painted_x <= data_right + 1.0,
            "table header/rows must not visually stretch past last column: max_painted_x={max_painted_x}, data_right={data_right}"
        );
        assert!(
            has_closing_right_border,
            "last column must paint a closing right vertical border at x≈{}",
            data_right - 0.5
        );
    }
}
