use super::locale::{msg, tr};
use super::{Action, Load, er_diagram, style::*};
use crate::db::{self, SchemaErData};
use eframe::egui::*;
use std::{
    collections::{HashMap, HashSet},
    sync::mpsc::{Receiver, TryRecvError},
};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum JoinType {
    #[default]
    Inner,
    Left,
    Right,
    Cross,
}

impl JoinType {
    const ALL: [Self; 4] = [Self::Inner, Self::Left, Self::Right, Self::Cross];

    fn keyword(self) -> &'static str {
        match self {
            Self::Inner => "INNER JOIN",
            Self::Left => "LEFT JOIN",
            Self::Right => "RIGHT JOIN",
            Self::Cross => "CROSS JOIN",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum AggFunc {
    #[default]
    None,
    Count,
    Sum,
    Avg,
    Min,
    Max,
}

impl AggFunc {
    const ALL: [Self; 6] = [
        Self::None,
        Self::Count,
        Self::Sum,
        Self::Avg,
        Self::Min,
        Self::Max,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::None => "(none)",
            Self::Count => "COUNT",
            Self::Sum => "SUM",
            Self::Avg => "AVG",
            Self::Min => "MIN",
            Self::Max => "MAX",
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct SelectedColumn {
    pub table: String,
    pub column: String,
    pub alias: String,
    pub agg: AggFunc,
    pub group_by: bool,
}

#[derive(Clone, Debug)]
pub(super) struct QueryJoin {
    pub left_table: String,
    pub left_col: String,
    pub right_table: String,
    pub right_col: String,
    pub join_type: JoinType,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum WhereOp {
    #[default]
    Eq,
    Neq,
    Gt,
    Gte,
    Lt,
    Lte,
    Like,
    In,
    IsNull,
    IsNotNull,
}

impl WhereOp {
    const ALL: [Self; 10] = [
        Self::Eq,
        Self::Neq,
        Self::Gt,
        Self::Gte,
        Self::Lt,
        Self::Lte,
        Self::Like,
        Self::In,
        Self::IsNull,
        Self::IsNotNull,
    ];

    fn sql(self) -> &'static str {
        match self {
            Self::Eq => "=",
            Self::Neq => "!=",
            Self::Gt => ">",
            Self::Gte => ">=",
            Self::Lt => "<",
            Self::Lte => "<=",
            Self::Like => "LIKE",
            Self::In => "IN",
            Self::IsNull => "IS NULL",
            Self::IsNotNull => "IS NOT NULL",
        }
    }

    fn needs_value(self) -> bool {
        !matches!(self, Self::IsNull | Self::IsNotNull)
    }
}

#[derive(Clone, Debug)]
pub(super) struct WhereCond {
    pub conj: bool, // true = AND, false = OR
    pub table: String,
    pub column: String,
    pub op: WhereOp,
    pub value: String,
}

#[derive(Clone, Debug)]
pub(super) struct OrderItem {
    pub table: String,
    pub column: String,
    pub desc: bool,
}

#[derive(Clone, Debug)]
pub(super) struct CanvasTable {
    pub name: String,
    pub alias: String,
    pub pos: Pos2,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum BottomTab {
    #[default]
    Sql,
    Columns,
    Joins,
    WhereOrder,
}

pub(super) struct QueryBuilderView {
    pub profile_id: String,
    pub schema: String,
    pub data: Load<SchemaErData>,
    pub rx: Option<Receiver<Result<SchemaErData, db::Failure>>>,
    pub table_filter: String,
    pub canvas_tables: Vec<CanvasTable>,
    pub selected_cols: Vec<SelectedColumn>,
    pub joins: Vec<QueryJoin>,
    pub where_conds: Vec<WhereCond>,
    pub orders: Vec<OrderItem>,
    pub distinct: bool,
    pub limit: Option<usize>,
    pub pan: Vec2,
    pub zoom: f32,
    pub dragging_table: Option<String>,
    pub pending_link: Option<(String, String)>,
    bottom_tab: BottomTab,
}

impl QueryBuilderView {
    pub fn new(
        profile_id: String,
        schema: String,
        rx: Receiver<Result<SchemaErData, db::Failure>>,
    ) -> Self {
        Self {
            profile_id,
            schema,
            data: Load::Loading,
            rx: Some(rx),
            table_filter: String::new(),
            canvas_tables: Vec::new(),
            selected_cols: Vec::new(),
            joins: Vec::new(),
            where_conds: Vec::new(),
            orders: Vec::new(),
            distinct: false,
            limit: Some(200),
            pan: vec2(24.0, 24.0),
            zoom: 1.0,
            dragging_table: None,
            pending_link: None,
            bottom_tab: BottomTab::Sql,
        }
    }

    pub fn poll(&mut self) {
        let Some(rx) = &self.rx else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(er)) => {
                self.rx = None;
                self.data = Load::Ready(er);
            }
            Ok(Err(err)) => {
                self.rx = None;
                self.data = Load::Error(err.display_text());
            }
            Err(TryRecvError::Disconnected) => {
                self.rx = None;
                self.data = Load::Error(tr("Schema metadata load stopped unexpectedly.").into());
            }
            Err(TryRecvError::Empty) => {}
        }
    }

    fn next_alias(&self, table: &str) -> String {
        let base: String = table
            .split('_')
            .filter_map(|p| p.chars().next())
            .collect::<String>()
            .to_ascii_lowercase();
        let base = if base.is_empty() { "t".into() } else { base };
        let used: HashSet<&str> = self
            .canvas_tables
            .iter()
            .map(|t| t.alias.as_str())
            .collect();
        if !used.contains(base.as_str()) {
            return base;
        }
        for n in 2..99 {
            let cand = format!("{base}{n}");
            if !used.contains(cand.as_str()) {
                return cand;
            }
        }
        format!("t{}", self.canvas_tables.len() + 1)
    }

    fn add_table(&mut self, table_name: &str, er: &SchemaErData) {
        if self.canvas_tables.iter().any(|t| t.name == table_name) {
            return;
        }
        let idx = self.canvas_tables.len();
        let col = idx % 3;
        let row = idx / 3;
        let pos = pos2(28.0 + col as f32 * 270.0, 28.0 + row as f32 * 240.0);
        let alias = self.next_alias(table_name);
        self.canvas_tables.push(CanvasTable {
            name: table_name.to_owned(),
            alias,
            pos,
        });

        // Auto-wire FK or inferred *_id JOIN with already placed tables.
        let edges = er_diagram::collect_edges(er, true);
        let placed: HashSet<&str> = self.canvas_tables.iter().map(|t| t.name.as_str()).collect();
        for edge in edges {
            let involves_new = edge.from_table == table_name || edge.to_table == table_name;
            if !involves_new {
                continue;
            }
            let other = if edge.from_table == table_name {
                edge.to_table.as_str()
            } else {
                edge.from_table.as_str()
            };
            if other == table_name || !placed.contains(other) {
                continue;
            }
            let already = self.joins.iter().any(|j| {
                (j.left_table == edge.from_table && j.right_table == edge.to_table)
                    || (j.left_table == edge.to_table && j.right_table == edge.from_table)
            });
            if !already {
                let (lt, lc, rt, rc) = if edge.from_table == table_name {
                    (edge.to_table, edge.to_col, edge.from_table, edge.from_col)
                } else {
                    (edge.from_table, edge.from_col, edge.to_table, edge.to_col)
                };
                self.joins.push(QueryJoin {
                    left_table: lt,
                    left_col: lc,
                    right_table: rt,
                    right_col: rc,
                    join_type: JoinType::Left,
                });
                break;
            }
        }
    }

    fn remove_table(&mut self, table_name: &str) {
        self.canvas_tables.retain(|t| t.name != table_name);
        self.selected_cols.retain(|c| c.table != table_name);
        self.joins
            .retain(|j| j.left_table != table_name && j.right_table != table_name);
        self.where_conds.retain(|w| w.table != table_name);
        self.orders.retain(|o| o.table != table_name);
        if self
            .pending_link
            .as_ref()
            .is_some_and(|(t, _)| t == table_name)
        {
            self.pending_link = None;
        }
    }

    fn toggle_column(&mut self, table: &str, col: &str) {
        if let Some(pos) = self
            .selected_cols
            .iter()
            .position(|c| c.table == table && c.column == col)
        {
            self.selected_cols.remove(pos);
        } else {
            self.selected_cols.push(SelectedColumn {
                table: table.to_owned(),
                column: col.to_owned(),
                alias: String::new(),
                agg: AggFunc::None,
                group_by: false,
            });
        }
    }

    pub fn build_sql(&self) -> String {
        build_query_sql(
            &self.schema,
            &self.canvas_tables,
            &self.selected_cols,
            &self.joins,
            &self.where_conds,
            &self.orders,
            self.distinct,
            self.limit,
        )
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn build_query_sql(
    schema: &str,
    tables: &[CanvasTable],
    selected_cols: &[SelectedColumn],
    joins: &[QueryJoin],
    where_conds: &[WhereCond],
    orders: &[OrderItem],
    distinct: bool,
    limit: Option<usize>,
) -> String {
    if tables.is_empty() {
        return "-- Add tables from the left panel onto the canvas to build a SQL query.\n".into();
    }
    let alias_map: HashMap<&str, &str> = tables
        .iter()
        .map(|t| (t.name.as_str(), t.alias.as_str()))
        .collect();
    let qual_col = |tbl: &str, col: &str| -> String {
        let al = alias_map.get(tbl).copied().unwrap_or(tbl);
        format!("{}.{}", db::identifier(al), db::identifier(col))
    };
    let qual_tbl = |tbl: &str| -> String {
        let al = alias_map.get(tbl).copied().unwrap_or(tbl);
        if schema.is_empty() {
            format!("{} AS {}", db::identifier(tbl), db::identifier(al))
        } else {
            format!(
                "{}.{} AS {}",
                db::identifier(schema),
                db::identifier(tbl),
                db::identifier(al)
            )
        }
    };

    let select_kw = if distinct {
        "SELECT DISTINCT"
    } else {
        "SELECT"
    };
    let select_list = if selected_cols.is_empty() {
        tables
            .iter()
            .map(|t| format!("{}.*", db::identifier(&t.alias)))
            .collect::<Vec<_>>()
            .join(",\n    ")
    } else {
        selected_cols
            .iter()
            .map(|c| {
                let expr = match c.agg {
                    AggFunc::None => qual_col(&c.table, &c.column),
                    other => format!("{}({})", other.label(), qual_col(&c.table, &c.column)),
                };
                if c.alias.trim().is_empty() {
                    expr
                } else {
                    format!("{expr} AS {}", db::identifier(c.alias.trim()))
                }
            })
            .collect::<Vec<_>>()
            .join(",\n    ")
    };

    let mut out = format!(
        "{select_kw}\n    {select_list}\nFROM {}\n",
        qual_tbl(&tables[0].name)
    );

    let mut emitted: HashSet<&str> = HashSet::new();
    emitted.insert(tables[0].name.as_str());

    // Emit explicit JOINs in topological order where possible
    let mut remaining_joins: Vec<&QueryJoin> = joins.iter().collect();
    let mut progress = true;
    while progress && !remaining_joins.is_empty() {
        progress = false;
        let mut next_rem = Vec::new();
        for j in remaining_joins {
            let l_in = emitted.contains(j.left_table.as_str());
            let r_in = emitted.contains(j.right_table.as_str());
            if l_in && !r_in {
                if j.join_type == JoinType::Cross {
                    out.push_str(&format!("CROSS JOIN {}\n", qual_tbl(&j.right_table)));
                } else {
                    out.push_str(&format!(
                        "{} {}\n    ON {} = {}\n",
                        j.join_type.keyword(),
                        qual_tbl(&j.right_table),
                        qual_col(&j.left_table, &j.left_col),
                        qual_col(&j.right_table, &j.right_col),
                    ));
                }
                emitted.insert(j.right_table.as_str());
                progress = true;
            } else if r_in && !l_in {
                let flipped = match j.join_type {
                    JoinType::Left => JoinType::Right,
                    JoinType::Right => JoinType::Left,
                    other => other,
                };
                if flipped == JoinType::Cross {
                    out.push_str(&format!("CROSS JOIN {}\n", qual_tbl(&j.left_table)));
                } else {
                    out.push_str(&format!(
                        "{} {}\n    ON {} = {}\n",
                        flipped.keyword(),
                        qual_tbl(&j.left_table),
                        qual_col(&j.right_table, &j.right_col),
                        qual_col(&j.left_table, &j.left_col),
                    ));
                }
                emitted.insert(j.left_table.as_str());
                progress = true;
            } else if !l_in && !r_in {
                next_rem.push(j);
            }
        }
        remaining_joins = next_rem;
    }

    // Any remaining unlinked tables default to CROSS JOIN so SQL stays syntactically valid
    for t in tables {
        if !emitted.contains(t.name.as_str()) {
            out.push_str(&format!("CROSS JOIN {}\n", qual_tbl(&t.name)));
            emitted.insert(t.name.as_str());
        }
    }

    // WHERE clause
    if !where_conds.is_empty() {
        out.push_str("WHERE ");
        for (idx, cond) in where_conds.iter().enumerate() {
            if idx > 0 {
                out.push_str(if cond.conj { "\n  AND " } else { "\n   OR " });
            }
            let lhs = qual_col(&cond.table, &cond.column);
            if !cond.op.needs_value() {
                out.push_str(&format!("{lhs} {}", cond.op.sql()));
            } else {
                let val_trimmed = cond.value.trim();
                let rhs = if cond.op == WhereOp::In {
                    if val_trimmed.starts_with('(') && val_trimmed.ends_with(')') {
                        val_trimmed.to_owned()
                    } else {
                        format!("({val_trimmed})")
                    }
                } else if db::is_sql_decimal_literal(val_trimmed)
                    || (val_trimmed.starts_with('\'') && val_trimmed.ends_with('\''))
                    || val_trimmed.starts_with(':')
                {
                    val_trimmed.to_owned()
                } else {
                    db::format_sql_string(val_trimmed, false)
                };
                out.push_str(&format!("{lhs} {} {rhs}", cond.op.sql()));
            }
        }
        out.push('\n');
    }

    // GROUP BY
    let group_cols: Vec<String> = selected_cols
        .iter()
        .filter(|c| c.group_by)
        .map(|c| qual_col(&c.table, &c.column))
        .collect();
    if !group_cols.is_empty() {
        out.push_str(&format!("GROUP BY {}\n", group_cols.join(", ")));
    }

    // ORDER BY
    if !orders.is_empty() {
        let items: Vec<String> = orders
            .iter()
            .map(|o| {
                format!(
                    "{} {}",
                    qual_col(&o.table, &o.column),
                    if o.desc { "DESC" } else { "ASC" }
                )
            })
            .collect();
        out.push_str(&format!("ORDER BY {}\n", items.join(", ")));
    }

    if let Some(lim) = limit {
        out.push_str(&format!("LIMIT {lim}\n"));
    }
    if out.ends_with('\n') {
        out.pop();
    }
    out.push_str(";\n");
    out
}

pub(super) fn show(
    ui: &mut Ui,
    tab_id: u64,
    view: &mut QueryBuilderView,
    actions: &mut Vec<Action>,
) {
    view.poll();

    let bar = frame(palette().canvas, 12, 6).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                text(
                    msg!(
                        "Visual Query Builder · {}",
                        "可视化查询构建器 · {}",
                        view.schema
                    ),
                    14.0,
                    palette().ink,
                )
                .strong(),
            );
            ui.separator();
            ui.checkbox(&mut view.distinct, "DISTINCT");
            let mut has_limit = view.limit.is_some();
            if ui.checkbox(&mut has_limit, "LIMIT").changed() {
                view.limit = has_limit.then_some(200);
            }
            if let Some(lim) = &mut view.limit {
                ui.add(DragValue::new(lim).range(1..=100_000).speed(10));
            }
            if let Some((lt, lc)) = &view.pending_link {
                ui.separator();
                pill(
                    ui,
                    &msg!(
                        "Linking {lt}.{lc} → click target column",
                        "正在连线 {lt}.{lc} → 请点击目标列"
                    ),
                    palette().warn_bg,
                    palette().warn,
                );
                if button(ui, Some(Icon::Close), tr("Cancel"), ButtonKind::Ghost).clicked() {
                    view.pending_link = None;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let sql = view.build_sql();
                let ready = !view.canvas_tables.is_empty();
                if ui
                    .add_enabled_ui(ready, |ui| {
                        button(
                            ui,
                            Some(Icon::Play),
                            tr("Open in Query"),
                            ButtonKind::Primary,
                        )
                    })
                    .inner
                    .clicked()
                {
                    actions.push(Action::OpenMigrationSql {
                        profile_id: view.profile_id.clone(),
                        schema: view.schema.clone(),
                        sql: sql.clone(),
                    });
                }
                if ui
                    .add_enabled_ui(ready, |ui| {
                        button(ui, Some(Icon::Copy), tr("Copy SQL"), ButtonKind::Outline)
                    })
                    .inner
                    .clicked()
                {
                    ui.ctx().copy_text(sql);
                }
                if ui
                    .add_enabled_ui(ready, |ui| {
                        button(ui, Some(Icon::Trash), tr("Clear"), ButtonKind::Ghost)
                    })
                    .inner
                    .clicked()
                {
                    view.canvas_tables.clear();
                    view.selected_cols.clear();
                    view.joins.clear();
                    view.where_conds.clear();
                    view.orders.clear();
                    view.pending_link = None;
                }
            });
        });
    });
    ui.painter().hline(
        bar.response.rect.x_range(),
        bar.response.rect.bottom() - 0.5,
        Stroke::new(1.0_f32, palette().border),
    );

    let er = match &view.data {
        Load::Loading => {
            ui.centered_and_justified(|ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(tr("Loading schema tables & relations…"));
                });
            });
            return;
        }
        Load::Error(err) => {
            empty(ui, Icon::Database, tr("Could not load schema"), err);
            return;
        }
        Load::Ready(er) => er.clone(),
    };

    // Left panel: tables palette to add onto canvas
    SidePanel::left(Id::new(("qb_tables_sidebar", tab_id)))
        .default_width(215.0)
        .min_width(160.0)
        .frame(frame(palette().canvas, 8, 8))
        .show_inside(ui, |ui| {
            ui.label(text(tr("Tables"), 12.5, palette().ink).strong());
            ui.add_space(4.0);
            ui.add(
                TextEdit::singleline(&mut view.table_filter)
                    .hint_text(tr("Filter tables…"))
                    .desired_width(ui.available_width()),
            );
            ui.add_space(4.0);
            let needle = view.table_filter.trim().to_ascii_lowercase();
            ScrollArea::vertical()
                .id_salt(("qb_tbl_list", tab_id))
                .show(ui, |ui| {
                    for tbl in &er.tables {
                        if !needle.is_empty() && !tbl.name.to_ascii_lowercase().contains(&needle) {
                            continue;
                        }
                        let on_canvas = view.canvas_tables.iter().any(|c| c.name == tbl.name);
                        ui.horizontal(|ui| {
                            if button(
                                ui,
                                Some(if on_canvas { Icon::Close } else { Icon::Plus }),
                                "",
                                ButtonKind::Ghost,
                            )
                            .on_hover_text(if on_canvas {
                                tr("Remove from canvas")
                            } else {
                                tr("Add table to canvas")
                            })
                            .clicked()
                            {
                                if on_canvas {
                                    view.remove_table(&tbl.name);
                                } else {
                                    view.add_table(&tbl.name, &er);
                                }
                            }
                            let lbl = ui.add(
                                Label::new(
                                    text(
                                        &tbl.name,
                                        12.0,
                                        if on_canvas {
                                            palette().accent
                                        } else {
                                            palette().ink
                                        },
                                    )
                                    .monospace(),
                                )
                                .sense(Sense::click())
                                .truncate(),
                            );
                            if lbl.clicked() && !on_canvas {
                                view.add_table(&tbl.name, &er);
                            }
                        });
                    }
                });
        });

    // Bottom panel: SQL / Columns / JOINs / WHERE & ORDER BY
    TopBottomPanel::bottom(Id::new(("qb_bottom", tab_id)))
        .resizable(true)
        .default_height(210.0)
        .min_height(130.0)
        .frame(frame(palette().canvas, 10, 6))
        .show_inside(ui, |ui| {
            ui.horizontal(|ui| {
                for (bt, lbl) in [
                    (BottomTab::Sql, tr("Generated SQL")),
                    (BottomTab::Columns, tr("Columns & Aggregations")),
                    (BottomTab::Joins, tr("JOINs")),
                    (BottomTab::WhereOrder, tr("WHERE & ORDER BY")),
                ] {
                    if ui.selectable_label(view.bottom_tab == bt, lbl).clicked() {
                        view.bottom_tab = bt;
                    }
                }
            });
            ui.separator();
            match view.bottom_tab {
                BottomTab::Sql => {
                    let sql = view.build_sql();
                    ScrollArea::vertical()
                        .id_salt(("qb_sql_out", tab_id))
                        .show(ui, |ui| {
                            let mut ro = sql.as_str();
                            ui.add(
                                TextEdit::multiline(&mut ro)
                                    .font(TextStyle::Monospace)
                                    .desired_width(ui.available_width()),
                            );
                        });
                }
                BottomTab::Columns => {
                    ScrollArea::vertical()
                        .id_salt(("qb_cols_cfg", tab_id))
                        .show(ui, |ui| {
                            if view.selected_cols.is_empty() {
                                ui.label(text(
                                    tr("Check columns on table cards above (empty selects *)."),
                                    12.0,
                                    palette().muted,
                                ));
                                return;
                            }
                            let mut remove_idx = None;
                            Grid::new(("qb_col_grid", tab_id))
                                .striped(true)
                                .spacing(vec2(10.0, 4.0))
                                .show(ui, |ui| {
                                    ui.label(text(tr("Column"), 11.5, palette().muted).strong());
                                    ui.label(text(tr("Aggregate"), 11.5, palette().muted).strong());
                                    ui.label(text(tr("Alias"), 11.5, palette().muted).strong());
                                    ui.label(text("GROUP BY", 11.5, palette().muted).strong());
                                    ui.label("");
                                    ui.end_row();
                                    for (i, c) in view.selected_cols.iter_mut().enumerate() {
                                        ui.label(
                                            text(format!("{}.{}", c.table, c.column), 12.0, palette().ink)
                                                .monospace(),
                                        );
                                        ComboBox::from_id_salt(("qb_agg", tab_id, i))
                                            .width(90.0)
                                            .selected_text(c.agg.label())
                                            .show_ui(ui, |ui| {
                                                for agg in AggFunc::ALL {
                                                    ui.selectable_value(&mut c.agg, agg, agg.label());
                                                }
                                            });
                                        ui.add(
                                            TextEdit::singleline(&mut c.alias)
                                                .hint_text(tr("Optional"))
                                                .desired_width(110.0),
                                        );
                                        ui.checkbox(&mut c.group_by, "");
                                        if button(ui, Some(Icon::Close), "", ButtonKind::Ghost)
                                            .clicked()
                                        {
                                            remove_idx = Some(i);
                                        }
                                        ui.end_row();
                                    }
                                });
                            if let Some(idx) = remove_idx {
                                view.selected_cols.remove(idx);
                            }
                        });
                }
                BottomTab::Joins => {
                    ScrollArea::vertical()
                        .id_salt(("qb_joins_cfg", tab_id))
                        .show(ui, |ui| {
                            if view.joins.is_empty() {
                                ui.label(text(
                                    tr("Click the Link icon next to a column on one table, then click a column on another table to create a JOIN."),
                                    12.0,
                                    palette().muted,
                                ));
                                return;
                            }
                            let mut rm = None;
                            for (i, j) in view.joins.iter_mut().enumerate() {
                                ui.horizontal(|ui| {
                                    ComboBox::from_id_salt(("qb_jt", tab_id, i))
                                        .width(115.0)
                                        .selected_text(j.join_type.keyword())
                                        .show_ui(ui, |ui| {
                                            for jt in JoinType::ALL {
                                                ui.selectable_value(
                                                    &mut j.join_type,
                                                    jt,
                                                    jt.keyword(),
                                                );
                                            }
                                        });
                                    ui.label(
                                        text(
                                            format!(
                                                "{}.{} = {}.{}",
                                                j.left_table, j.left_col, j.right_table, j.right_col
                                            ),
                                            12.0,
                                            palette().ink,
                                        )
                                        .monospace(),
                                    );
                                    if button(ui, Some(Icon::Trash), "", ButtonKind::Ghost).clicked()
                                    {
                                        rm = Some(i);
                                    }
                                });
                            }
                            if let Some(i) = rm {
                                view.joins.remove(i);
                            }
                        });
                }
                BottomTab::WhereOrder => {
                    let all_cols: Vec<(String, String)> = view
                        .canvas_tables
                        .iter()
                        .flat_map(|ct| {
                            er.tables
                                .iter()
                                .find(|t| t.name == ct.name)
                                .into_iter()
                                .flat_map(move |t| {
                                    t.columns
                                        .iter()
                                        .map(move |c| (ct.name.clone(), c.name.clone()))
                                })
                        })
                        .collect();
                    ScrollArea::vertical()
                        .id_salt(("qb_wo_cfg", tab_id))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(text("WHERE", 12.0, palette().ink).strong());
                                if !all_cols.is_empty()
                                    && button(
                                        ui,
                                        Some(Icon::Plus),
                                        tr("Add condition"),
                                        ButtonKind::Ghost,
                                    )
                                    .clicked()
                                {
                                    view.where_conds.push(WhereCond {
                                        conj: true,
                                        table: all_cols[0].0.clone(),
                                        column: all_cols[0].1.clone(),
                                        op: WhereOp::Eq,
                                        value: String::new(),
                                    });
                                }
                                ui.separator();
                                ui.label(text("ORDER BY", 12.0, palette().ink).strong());
                                if !all_cols.is_empty()
                                    && button(
                                        ui,
                                        Some(Icon::Plus),
                                        tr("Add sort"),
                                        ButtonKind::Ghost,
                                    )
                                    .clicked()
                                {
                                    view.orders.push(OrderItem {
                                        table: all_cols[0].0.clone(),
                                        column: all_cols[0].1.clone(),
                                        desc: false,
                                    });
                                }
                            });
                            let mut rm_w = None;
                            for (i, cond) in view.where_conds.iter_mut().enumerate() {
                                ui.horizontal(|ui| {
                                    if i > 0 {
                                        if ui
                                            .selectable_label(
                                                cond.conj,
                                                if cond.conj { "AND" } else { "OR" },
                                            )
                                            .clicked()
                                        {
                                            cond.conj = !cond.conj;
                                        }
                                    } else {
                                        ui.label(text("WHERE", 11.5, palette().muted));
                                    }
                                    ComboBox::from_id_salt(("qb_wc", tab_id, i))
                                        .width(170.0)
                                        .selected_text(format!("{}.{}", cond.table, cond.column))
                                        .show_ui(ui, |ui| {
                                            for (t, c) in &all_cols {
                                                if ui
                                                    .selectable_label(
                                                        cond.table == *t && cond.column == *c,
                                                        format!("{t}.{c}"),
                                                    )
                                                    .clicked()
                                                {
                                                    cond.table = t.clone();
                                                    cond.column = c.clone();
                                                }
                                            }
                                        });
                                    ComboBox::from_id_salt(("qb_wo", tab_id, i))
                                        .width(92.0)
                                        .selected_text(cond.op.sql())
                                        .show_ui(ui, |ui| {
                                            for op in WhereOp::ALL {
                                                ui.selectable_value(&mut cond.op, op, op.sql());
                                            }
                                        });
                                    if cond.op.needs_value() {
                                        ui.add(
                                            TextEdit::singleline(&mut cond.value)
                                                .hint_text(tr("Value or :param"))
                                                .desired_width(140.0),
                                        );
                                    }
                                    if button(ui, Some(Icon::Close), "", ButtonKind::Ghost)
                                        .clicked()
                                    {
                                        rm_w = Some(i);
                                    }
                                });
                            }
                            if let Some(i) = rm_w {
                                view.where_conds.remove(i);
                            }

                            let mut rm_o = None;
                            for (i, ord) in view.orders.iter_mut().enumerate() {
                                ui.horizontal(|ui| {
                                    ui.label(text("ORDER", 11.5, palette().muted));
                                    ComboBox::from_id_salt(("qb_oc", tab_id, i))
                                        .width(170.0)
                                        .selected_text(format!("{}.{}", ord.table, ord.column))
                                        .show_ui(ui, |ui| {
                                            for (t, c) in &all_cols {
                                                if ui
                                                    .selectable_label(
                                                        ord.table == *t && ord.column == *c,
                                                        format!("{t}.{c}"),
                                                    )
                                                    .clicked()
                                                {
                                                    ord.table = t.clone();
                                                    ord.column = c.clone();
                                                }
                                            }
                                        });
                                    if ui
                                        .selectable_label(
                                            ord.desc,
                                            if ord.desc { "DESC" } else { "ASC" },
                                        )
                                        .clicked()
                                    {
                                        ord.desc = !ord.desc;
                                    }
                                    if button(ui, Some(Icon::Close), "", ButtonKind::Ghost)
                                        .clicked()
                                    {
                                        rm_o = Some(i);
                                    }
                                });
                            }
                            if let Some(i) = rm_o {
                                view.orders.remove(i);
                            }
                        });
                }
            }
        });

    // Central interactive canvas: draggable table cards + column checkboxes + click-to-link JOIN curves
    CentralPanel::default()
        .frame(frame(palette().surface, 0, 0))
        .show_inside(ui, |ui| {
            let canvas_rect = ui.available_rect_before_wrap();
            let bg_resp = ui.allocate_rect(canvas_rect, Sense::drag());
            let painter = ui.painter_at(canvas_rect);

            // Subtle dot grid background
            let step = (24.0 * view.zoom).max(12.0);
            let ox = view.pan.x.rem_euclid(step);
            let oy = view.pan.y.rem_euclid(step);
            let dot_col = palette().border.linear_multiply(0.55);
            let mut x = canvas_rect.left() + ox;
            while x < canvas_rect.right() {
                let mut y = canvas_rect.top() + oy;
                while y < canvas_rect.bottom() {
                    painter.circle_filled(pos2(x, y), 1.0, dot_col);
                    y += step;
                }
                x += step;
            }

            if bg_resp.dragged_by(PointerButton::Primary) && view.dragging_table.is_none() {
                view.pan += bg_resp.drag_delta();
            }

            if view.canvas_tables.is_empty() {
                painter.text(
                    canvas_rect.center(),
                    Align2::CENTER_CENTER,
                    tr("Click '+' on tables in the left panel to add them to the Query Builder canvas"),
                    FontId::proportional(13.5),
                    palette().muted,
                );
                return;
            }

            // Compute card rects first so JOIN curves attach to exact edges
            let card_w = 225.0;
            let mut card_rects: HashMap<String, Rect> = HashMap::new();
            for ct in &view.canvas_tables {
                let col_n = er
                    .tables
                    .iter()
                    .find(|t| t.name == ct.name)
                    .map_or(4, |t| t.columns.len());
                let h = (32.0 + col_n.min(12) as f32 * 22.0 + 10.0).min(310.0);
                let top_left = canvas_rect.min + view.pan + ct.pos.to_vec2() * view.zoom;
                card_rects.insert(ct.name.clone(), Rect::from_min_size(top_left, vec2(card_w, h)));
            }

            // Draw JOIN Bezier curves
            for j in &view.joins {
                if let (Some(lr), Some(rr)) =
                    (card_rects.get(&j.left_table), card_rects.get(&j.right_table))
                {
                    let (p0, p3) = if lr.center().x <= rr.center().x {
                        (pos2(lr.right(), lr.top() + 42.0), pos2(rr.left(), rr.top() + 42.0))
                    } else {
                        (pos2(lr.left(), lr.top() + 42.0), pos2(rr.right(), rr.top() + 42.0))
                    };
                    let dx = (p3.x - p0.x).abs().max(48.0) * 0.45;
                    let c1 = pos2(
                        if p0.x <= p3.x { p0.x + dx } else { p0.x - dx },
                        p0.y,
                    );
                    let c2 = pos2(
                        if p0.x <= p3.x { p3.x - dx } else { p3.x + dx },
                        p3.y,
                    );
                    let mut pts = Vec::with_capacity(17);
                    for s in 0..=16 {
                        let t = s as f32 / 16.0;
                        let u = 1.0 - t;
                        let pt = pos2(
                            u * u * u * p0.x
                                + 3.0 * u * u * t * c1.x
                                + 3.0 * u * t * t * c2.x
                                + t * t * t * p3.x,
                            u * u * u * p0.y
                                + 3.0 * u * u * t * c1.y
                                + 3.0 * u * t * t * c2.y
                                + t * t * t * p3.y,
                        );
                        pts.push(pt);
                    }
                    painter.add(Shape::line(pts, Stroke::new(2.0_f32, palette().accent)));
                    let mid = pos2((p0.x + p3.x) * 0.5, (p0.y + p3.y) * 0.5 - 8.0);
                    painter.text(
                        mid,
                        Align2::CENTER_CENTER,
                        j.join_type.keyword(),
                        FontId::proportional(10.5),
                        palette().accent,
                    );
                }
            }

            // Render interactive table cards
            let table_names: Vec<(String, String)> = view
                .canvas_tables
                .iter()
                .map(|ct| (ct.name.clone(), ct.alias.clone()))
                .collect();
            let mut to_remove: Option<String> = None;
            let mut to_toggle_col: Option<(String, String)> = None;
            let mut clicked_link: Option<(String, String)> = None;

            for (tname, talias) in table_names {
                let Some(rect) = card_rects.get(&tname).copied() else {
                    continue;
                };
                if !rect.intersects(canvas_rect) {
                    continue;
                }
                painter.rect(
                    rect,
                    6.0,
                    palette().surface,
                    Stroke::new(1.0_f32, palette().border),
                    StrokeKind::Inside,
                );
                let hdr_rect = Rect::from_min_size(rect.min, vec2(rect.width(), 28.0));
                painter.rect_filled(hdr_rect, 6.0, palette().canvas);
                let drag_resp = ui.interact(
                    hdr_rect,
                    ui.id().with(("qb_card_drag", tab_id, &tname)),
                    Sense::drag(),
                );
                if drag_resp.drag_started() {
                    view.dragging_table = Some(tname.clone());
                }
                if drag_resp.dragged_by(PointerButton::Primary)
                    && let Some(ct) = view.canvas_tables.iter_mut().find(|c| c.name == tname)
                {
                    ct.pos += drag_resp.drag_delta() / view.zoom;
                }
                if drag_resp.drag_stopped() {
                    view.dragging_table = None;
                }

                let mut card_ui = ui.new_child(
                    UiBuilder::new()
                        .id_salt(("qb_card_body", tab_id, &tname))
                        .max_rect(rect.shrink(4.0)),
                );
                card_ui.set_clip_rect(rect.intersect(canvas_rect));
                card_ui.horizontal(|ui| {
                    ui.label(
                        text(format!("{tname} ({talias})"), 12.0, palette().ink)
                            .strong()
                            .monospace(),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(Button::new(text("×", 12.0, palette().muted)).frame(false))
                            .clicked()
                        {
                            to_remove = Some(tname.clone());
                        }
                    });
                });
                card_ui.separator();

                if let Some(info) = er.tables.iter().find(|t| t.name == tname) {
                    ScrollArea::vertical()
                        .id_salt(("qb_card_cols", tab_id, &tname))
                        .max_height((rect.height() - 36.0).max(40.0))
                        .show(&mut card_ui, |ui| {
                            for col in &info.columns {
                                let mut checked = view
                                    .selected_cols
                                    .iter()
                                    .any(|c| c.table == tname && c.column == col.name);
                                let is_pending = view.pending_link.as_ref().is_some_and(|(pt, pc)| {
                                    pt == &tname && pc == &col.name
                                });
                                ui.horizontal(|ui| {
                                    if ui.checkbox(&mut checked, "").changed() {
                                        to_toggle_col = Some((tname.clone(), col.name.clone()));
                                    }
                                    ui.add(
                                        Label::new(
                                            text(
                                                &col.name,
                                                11.5,
                                                if col.is_primary_key {
                                                    palette().accent
                                                } else {
                                                    palette().ink
                                                },
                                            )
                                            .monospace(),
                                        )
                                        .truncate(),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if button(
                                            ui,
                                            Some(Icon::Link),
                                            "",
                                            if is_pending {
                                                ButtonKind::Primary
                                            } else {
                                                ButtonKind::Ghost
                                            },
                                        )
                                        .on_hover_text(tr("Click to join this column with another table"))
                                        .clicked()
                                        {
                                            clicked_link = Some((tname.clone(), col.name.clone()));
                                        }
                                    });
                                });
                            }
                        });
                }
            }

            if let Some(rm) = to_remove {
                view.remove_table(&rm);
            }
            if let Some((t, c)) = to_toggle_col {
                view.toggle_column(&t, &c);
            }
            if let Some((t, c)) = clicked_link {
                match view.pending_link.take() {
                    None => view.pending_link = Some((t, c)),
                    Some((lt, lc)) if lt == t => {
                        if lc != c {
                            view.pending_link = Some((t, c));
                        }
                    }
                    Some((lt, lc)) => {
                        view.joins.push(QueryJoin {
                            left_table: lt,
                            left_col: lc,
                            right_table: t,
                            right_col: c,
                            join_type: JoinType::Inner,
                        });
                    }
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_join_aggregation_where_group_order_limit_sql() {
        let tables = vec![
            CanvasTable {
                name: "users".into(),
                alias: "u".into(),
                pos: Pos2::ZERO,
            },
            CanvasTable {
                name: "orders".into(),
                alias: "o".into(),
                pos: pos2(260.0, 0.0),
            },
        ];
        let cols = vec![
            SelectedColumn {
                table: "users".into(),
                column: "name".into(),
                alias: String::new(),
                agg: AggFunc::None,
                group_by: true,
            },
            SelectedColumn {
                table: "orders".into(),
                column: "amount".into(),
                alias: "total_amount".into(),
                agg: AggFunc::Sum,
                group_by: false,
            },
        ];
        let joins = vec![QueryJoin {
            left_table: "users".into(),
            left_col: "id".into(),
            right_table: "orders".into(),
            right_col: "user_id".into(),
            join_type: JoinType::Left,
        }];
        let wheres = vec![WhereCond {
            conj: true,
            table: "orders".into(),
            column: "status".into(),
            op: WhereOp::Eq,
            value: "PAID".into(),
        }];
        let orders = vec![OrderItem {
            table: "users".into(),
            column: "name".into(),
            desc: false,
        }];
        let sql = build_query_sql(
            "shop",
            &tables,
            &cols,
            &joins,
            &wheres,
            &orders,
            false,
            Some(50),
        );
        assert!(sql.contains("SELECT\n    `u`.`name`,\n    SUM(`o`.`amount`) AS `total_amount`"));
        assert!(sql.contains("FROM `shop`.`users` AS `u`"));
        assert!(sql.contains("LEFT JOIN `shop`.`orders` AS `o`\n    ON `u`.`id` = `o`.`user_id`"));
        assert!(sql.contains("WHERE `o`.`status` = 'PAID'"));
        assert!(sql.contains("GROUP BY `u`.`name`"));
        assert!(sql.contains("ORDER BY `u`.`name` ASC"));
        assert!(sql.contains("LIMIT 50;"));
    }
}
