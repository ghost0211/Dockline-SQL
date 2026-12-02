use super::locale::{msg, tr};
use super::{Action, Query, Session, style::*, suggestions};
use crate::preferences::Editor as EditorSettings;
use crate::sql::{
    self, Check, Kind,
    completion::{Choice, Context as Completion},
};
use eframe::egui::{
    self,
    text::{CCursor, CCursorRange},
    *,
};
use std::{
    ops::Range,
    sync::mpsc,
    time::{Duration, Instant},
};

const TOP: f32 = 14.0;
const ROUTINE_KEYWORDS: &str = "DEFINER COMMENT DETERMINISTIC NO SQL READS MODIFIES CONTAINS SECURITY INVOKER WHILE DO LOOP REPEAT UNTIL LEAVE ITERATE HANDLER CONDITION CONTINUE EXIT CURSOR OPEN FETCH CLOSE SIGNAL RESIGNAL SQLSTATE DELIMITER SCHEDULE ENABLE DISABLE COMPLETION";

struct Menu {
    choices: Vec<Choice>,
    selection: usize,
    range: Range<usize>,
    caret: usize,
    rect: Rect,
}

pub(super) struct Assist {
    revision: u64,
    due: Instant,
    pending: Option<mpsc::Receiver<(u64, Check)>>,
    check: Option<Check>,
    issue: usize,
    feedback: Option<String>,
    menu: Option<Menu>,
    scroll_to_caret: bool,
    composing: bool,
    request_menu: bool,
}

impl Default for Assist {
    fn default() -> Self {
        Self {
            revision: 0,
            due: Instant::now(),
            pending: None,
            check: None,
            issue: 0,
            feedback: None,
            menu: None,
            scroll_to_caret: false,
            composing: false,
            request_menu: false,
        }
    }
}

impl Assist {
    fn changed(&mut self) {
        self.revision += 1;
        self.due = Instant::now() + Duration::from_millis(300);
        self.check = None;
        self.feedback = None;
        self.issue = 0;
    }

    pub(super) fn poll(&mut self, ctx: &Context, sql: &str) {
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok((rev, check)) => {
                    self.pending = None;
                    if self.revision == rev {
                        self.check = Some(check);
                    }
                }
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.pending = None;
                    self.check = Some(Check {
                        partial: true,
                        ..Default::default()
                    });
                }
            }
        }
        if self.check.is_some() {
            return;
        }
        if let Some(wait) = self.due.checked_duration_since(Instant::now()) {
            ctx.request_repaint_after(wait);
            return;
        }
        if sql.len() > sql::INTERACTIVE_LIMIT {
            self.check = Some(Check {
                partial: true,
                ..Default::default()
            });
            return;
        }
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        let sql = sql.to_owned();
        let rev = self.revision;
        self.pending = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send((rev, sql::check(&sql)));
            ctx.request_repaint();
        });
    }
}

fn id(tab: u64) -> Id {
    Id::new(("sql-editor", tab))
}

fn cursor_range(ctx: &Context, tab: u64) -> CCursorRange {
    TextEdit::load_state(ctx, id(tab))
        .and_then(|s| s.cursor.char_range())
        .unwrap_or_default()
}

fn selected_bytes(ctx: &Context, tab: u64, sql: &str) -> Range<usize> {
    let chars = cursor_range(ctx, tab).as_sorted_char_range();
    if chars.is_empty() {
        return 0..sql.len();
    }
    sql::byte_at_char(sql, chars.start)..sql::byte_at_char(sql, chars.end)
}

pub fn selection(ctx: &Context, tab: u64, sql: &str) -> String {
    sql[selected_bytes(ctx, tab, sql)].into()
}

fn replace(
    ctx: &Context,
    tab: u64,
    query: &mut Query,
    range: Range<usize>,
    insert: &str,
    new_cursor: CCursorRange,
) {
    let mut state = TextEdit::load_state(ctx, id(tab)).unwrap_or_default();
    let mut undoer = state.undoer();
    undoer.add_undo(&(
        state.cursor.char_range().unwrap_or_default(),
        query.sql.clone(),
    ));
    query.sql.replace_range(range, insert);
    state.set_undoer(undoer);
    state.cursor.set_char_range(Some(new_cursor));
    state.store(ctx, id(tab));
    ctx.memory_mut(|m| m.request_focus(id(tab)));
    query.dirty = true;
    query.assist.changed();
    query.assist.menu = None;
    query.assist.scroll_to_caret = true;
    ctx.request_repaint();
}

pub(super) enum Command {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
    Format,
    Complete,
}

pub(super) fn command(ctx: &Context, tab: u64, query: &mut Query, command: Command) {
    ctx.memory_mut(|mem| mem.request_focus(id(tab)));
    ctx.request_repaint();
    query.assist.menu = None;
    match command {
        Command::Cut => ctx.send_viewport_cmd(ViewportCommand::RequestCut),
        Command::Copy => ctx.send_viewport_cmd(ViewportCommand::RequestCopy),
        Command::Paste => ctx.send_viewport_cmd(ViewportCommand::RequestPaste),
        Command::Format => format(ctx, tab, query),
        Command::Complete => query.assist.request_menu = true,
        Command::SelectAll => select_range(ctx, tab, query, 0..query.sql.chars().count()),
        Command::Undo | Command::Redo => {
            let mut state = TextEdit::load_state(ctx, id(tab)).unwrap_or_default();
            let mut undoer = state.undoer();
            let current = (
                state.cursor.char_range().unwrap_or_default(),
                query.sql.clone(),
            );
            let previous = if matches!(command, Command::Undo) {
                undoer.undo(&current)
            } else {
                undoer.redo(&current)
            };
            if let Some((cursor, sql)) = previous.cloned() {
                state.cursor.set_char_range(Some(cursor));
                state.set_undoer(undoer);
                state.store(ctx, id(tab));
                if query.sql != sql {
                    query.sql = sql;
                    query.dirty = true;
                    query.assist.changed();
                }
                query.assist.scroll_to_caret = true;
            }
        }
    }
}

fn select_range(ctx: &Context, tab: u64, query: &mut Query, range: Range<usize>) {
    let mut state = TextEdit::load_state(ctx, id(tab)).unwrap_or_default();
    state.cursor.set_char_range(Some(CCursorRange::two(
        CCursor::new(range.start),
        CCursor::new(range.end),
    )));
    state.store(ctx, id(tab));
    ctx.memory_mut(|mem| mem.request_focus(id(tab)));
    query.assist.scroll_to_caret = true;
    query.assist.menu = None;
    ctx.request_repaint();
}

pub(super) fn find(
    ctx: &Context,
    tab: u64,
    query: &mut Query,
    term: &str,
    match_case: bool,
) -> bool {
    if term.is_empty() {
        return false;
    }
    let start = sql::byte_at_char(
        &query.sql,
        cursor_range(ctx, tab).as_sorted_char_range().end,
    );
    let matches = |sql: &str| {
        if match_case {
            sql.find(term)
        } else {
            sql.as_bytes()
                .windows(term.len())
                .position(|window| window.eq_ignore_ascii_case(term.as_bytes()))
        }
    };
    let Some(byte) = matches(&query.sql[start..])
        .map(|offset| start + offset)
        .or_else(|| matches(&query.sql))
    else {
        return false;
    };
    let position = query.sql[..byte].chars().count();
    select_range(ctx, tab, query, position..position + term.chars().count());
    true
}

pub(super) fn format(ctx: &Context, tab: u64, query: &mut Query) {
    let selection = cursor_range(ctx, tab);
    let range = selected_bytes(ctx, tab, &query.sql);
    let formatted = match sql::format_range(&query.sql, range.clone()) {
        Ok(text) => text,
        Err(message) => {
            query.assist.feedback = Some(message.into());
            return;
        }
    };
    if query.sql[range.clone()] == formatted {
        return;
    }
    let cursor = if selection.is_empty() {
        let old_byte = sql::byte_at_char(&query.sql, selection.primary.index);
        let old = sql::lex(&query.sql);
        let new = sql::lex(&formatted);
        let index = old.partition_point(|t| t.end() < old_byte);
        let offset = old
            .get(index)
            .zip(new.get(index))
            .map_or(formatted.len(), |(a, b)| {
                b.start + old_byte.saturating_sub(a.start).min(b.text.len())
            });
        CCursorRange::one(CCursor::new(formatted[..offset].chars().count()))
    } else {
        let start = query.sql[..range.start].chars().count();
        CCursorRange::two(
            CCursor::new(start),
            CCursor::new(start + formatted.chars().count()),
        )
    };
    replace(ctx, tab, query, range, &formatted, cursor);
}

fn accept(ctx: &Context, tab: u64, query: &mut Query, index: usize) {
    let Some(menu) = query.assist.menu.take() else {
        return;
    };
    let Some(choice) = menu.choices.get(index) else {
        return;
    };
    query.assist.request_menu = choice.insert.ends_with('.');
    let pos = query.sql[..menu.range.start].chars().count()
        + choice.insert.chars().count().saturating_sub(choice.back);
    replace(
        ctx,
        tab,
        query,
        menu.range,
        &choice.insert,
        CCursorRange::one(CCursor::new(pos)),
    );
}

pub(super) fn status(ui: &mut Ui, tab: u64, query: &mut Query, syntax_check: bool) {
    if let Some(feedback) = &query.assist.feedback {
        ui.add(Label::new(text(feedback, 12.0, palette().error)).truncate())
            .on_hover_text(feedback);
        return;
    }
    if !syntax_check {
        return;
    }
    let Some(check) = &query.assist.check else {
        ui.label(text(tr("Checking SQL…"), 12.0, palette().muted));
        return;
    };
    if check.issues.is_empty() {
        if !query.sql.trim().is_empty() {
            ui.label(text(if check.partial { tr("Limited syntax check") } else { tr("Syntax checked") }, 12.0, palette().muted))
                .on_hover_text(tr("Local MySQL syntax check. Server-specific scripts and large inputs have limited coverage."));
        }
        return;
    }
    let i = &check.issues[query.assist.issue % check.issues.len()];
    let label = msg!(
        "{} · Ln {}, Col {} · {}",
        "{} · 第 {} 行，第 {} 列 · {}",
        check.issues.len(),
        i.line,
        i.column,
        i.message
    );
    if ui
        .add(
            Label::new(text(&label, 12.0, palette().error))
                .truncate()
                .sense(Sense::click()),
        )
        .on_hover_text(msg!(
            "{label}\nClick to jump to this hint",
            "{label}\n点击跳转到此处"
        ))
        .clicked()
    {
        let mut state = TextEdit::load_state(ui.ctx(), id(tab)).unwrap_or_default();
        state
            .cursor
            .set_char_range(Some(CCursorRange::one(CCursor::new(
                query.sql[..i.byte].chars().count(),
            ))));
        state.store(ui.ctx(), id(tab));
        ui.memory_mut(|m| m.request_focus(id(tab)));
        query.assist.scroll_to_caret = true;
        query.assist.issue = (query.assist.issue + 1) % check.issues.len();
    }
}

pub fn show(
    ui: &mut Ui,
    tab: u64,
    query: &mut Query,
    focus: bool,
    connection: Option<(&str, &Session)>,
    actions: &mut Vec<Action>,
    settings: &EditorSettings,
) {
    let ctx = ui.ctx().clone();
    let focused = ctx.memory(|m| m.has_focus(id(tab)));
    if let Some(composing) = ctx.input(|i| {
        i.events.iter().rev().find_map(|e| match e {
            Event::Ime(event) => Some(matches!(event, ImeEvent::Enabled | ImeEvent::Preedit(_))),
            _ => None,
        })
    }) {
        query.assist.composing = composing;
        query.assist.menu = None;
    }
    let key = |mods, key| ctx.input_mut(|i| i.consume_key(mods, key));
    let manual = std::mem::take(&mut query.assist.request_menu)
        || (focused && !query.assist.composing && key(Modifiers::CTRL, Key::Space));
    if focused && !query.assist.composing && key(Modifiers::CTRL | Modifiers::SHIFT, Key::F) {
        format(&ctx, tab, query);
    }
    let mut moved = false;
    if let Some(menu) = &mut query.assist.menu
        && focused
    {
        if key(Modifiers::NONE, Key::Escape) {
            query.assist.menu = None;
        } else if !menu.choices.is_empty() {
            if key(Modifiers::NONE, Key::ArrowDown) {
                menu.selection = (menu.selection + 1) % menu.choices.len();
                moved = true;
            } else if key(Modifiers::NONE, Key::ArrowUp) {
                menu.selection = (menu.selection + menu.choices.len() - 1) % menu.choices.len();
                moved = true;
            } else if key(Modifiers::NONE, Key::Tab) || key(Modifiers::NONE, Key::Enter) {
                let index = menu.selection;
                accept(&ctx, tab, query, index);
            }
        }
    }
    let scroll = std::mem::take(&mut query.assist.scroll_to_caret);
    let out = code_view(
        ui,
        id(tab),
        &mut query.sql,
        query
            .assist
            .check
            .as_ref()
            .filter(|_| settings.syntax_check),
        focus,
        scroll,
        settings,
    );
    if ctx.input(|i| i.modifiers.ctrl)
        && (out.response.hovered() || out.response.clicked_by(PointerButton::Primary))
    {
        let pointer = out
            .response
            .interact_pointer_pos()
            .or_else(|| out.response.hover_pos());
        if let Some(pointer) = pointer
            && let Some(object) = definition_at(&out, &query.sql, pointer)
        {
            ctx.set_cursor_icon(CursorIcon::PointingHand);
            if out.response.clicked_by(PointerButton::Primary) {
                query.assist.menu = None;
                actions.push(Action::LookupDefinition(tab, object));
                return;
            }
        }
    }
    let changed = out.response.changed();
    out.response.context_menu(|ui| {
        if ui.button(tr("Complete SQL  ·  Ctrl+Space")).clicked() {
            query.assist.request_menu = true;
            ui.close();
            out.response.request_focus();
        }
        if ui.button(tr("Format SQL  ·  Ctrl+Shift+F")).clicked() {
            ui.close();
            format(&ctx, tab, query);
        }
    });
    if changed {
        query.dirty = true;
        query.assist.changed();
    }
    let menu_hovered = query.assist.menu.as_ref().is_some_and(|menu| {
        ctx.pointer_hover_pos()
            .is_some_and(|p| menu.rect.contains(p))
    });
    let Some(cursor) = out.state.cursor.char_range().filter(|r| r.is_empty()) else {
        query.assist.menu = None;
        return;
    };
    let caret = cursor.primary.index;
    let was_open = query.assist.menu.as_ref().is_some_and(|m| m.caret == caret);
    if query.sql.len() > sql::INTERACTIVE_LIMIT
        || query.assist.composing
        || (!out.response.has_focus() && !menu_hovered)
        || !(manual || (settings.completion && changed) || was_open)
    {
        query.assist.menu = None;
        return;
    }
    let Some(context) = Completion::at(&query.sql, sql::byte_at_char(&query.sql, caret)) else {
        query.assist.menu = None;
        return;
    };
    if !manual && !was_open && context.prefix.chars().count() < 2 && context.qualifier.is_none() {
        query.assist.menu = None;
        return;
    }
    let found = suggestions::complete(&context, connection.map(|(_, s)| s));
    if let Some((profile, _)) = connection {
        for need in found.requests {
            actions.push(Action::Metadata(profile.into(), need));
        }
    }
    if found.items.is_empty() && found.status.is_none() && !manual && !was_open {
        query.assist.menu = None;
        return;
    }
    let selected = query
        .assist
        .menu
        .as_ref()
        .filter(|_| !changed)
        .map_or(0, |m| m.selection)
        .min(found.items.len().saturating_sub(1));
    let caret_rect = out
        .galley
        .pos_from_cursor(cursor.primary)
        .translate(out.galley_pos.to_vec2());
    if !out.text_clip_rect.intersects(caret_rect.expand(2.0)) {
        query.assist.menu = None;
        return;
    }
    let screen = ctx.content_rect();
    let height = (found.items.len().clamp(1, 7) as f32 * 28.0 + 28.0).min(236.0);
    let anchor = if caret_rect.bottom() + height > screen.bottom() {
        pos2(caret_rect.left(), caret_rect.top() - height)
    } else {
        caret_rect.left_bottom() + vec2(0.0, 3.0)
    };
    let mut clicked = None;
    let area = Area::new(id(tab).with("suggestions"))
        .order(Order::Foreground)
        .movable(false)
        .fixed_pos(anchor)
        .show(&ctx, |ui| {
            Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(260.0);
                ScrollArea::vertical().max_height(192.0).show(ui, |ui| {
                    for (i, choice) in found.items.iter().enumerate() {
                        let row = ui.selectable_label(
                            i == selected,
                            format!("{}    ·    {}", choice.label, tr(choice.kind)),
                        );
                        if moved && i == selected {
                            row.scroll_to_me(None);
                        }
                        if row.clicked() {
                            clicked = Some(i);
                        }
                    }
                });
                if let Some(status) = &found.status {
                    ui.add(Label::new(text(status, 12.0, palette().muted)).truncate())
                        .on_hover_text(status);
                } else if found.items.is_empty() {
                    ui.label(text(tr("No suggestions"), 12.0, palette().muted));
                }
            });
        });
    query.assist.menu = Some(Menu {
        choices: found.items,
        selection: selected,
        range: context.range,
        caret,
        rect: area.response.rect,
    });
    if let Some(index) = clicked {
        accept(&ctx, tab, query, index);
    }
}

pub(super) fn show_definition(ui: &mut Ui, tab: u64, mut sql: &str, settings: &EditorSettings) {
    code_view(
        ui,
        Id::new(("definition", tab)),
        &mut sql,
        None,
        false,
        false,
        settings,
    );
}

fn definition_at(
    out: &egui::text_edit::TextEditOutput,
    sql: &str,
    pointer: Pos2,
) -> Option<crate::db::ObjectLookup> {
    if !out.text_clip_rect.contains(pointer) {
        return None;
    }
    let pos = pointer - out.galley_pos;
    let cursor = out.galley.cursor_from_pos(pos);
    let boundary = out.galley.pos_from_cursor(cursor);
    if pos.y < boundary.top() || pos.y > boundary.bottom() {
        return None;
    }
    let index = if pos.x < boundary.left() {
        cursor.index.checked_sub(1)?
    } else {
        cursor.index
    };
    let start = out.galley.pos_from_cursor(CCursor::new(index));
    let end = out.galley.pos_from_cursor(CCursor::new(index + 1));
    if pos.x < start.left() || pos.x >= end.left() || start.top() != end.top() {
        return None;
    }
    sql::navigation::object_at(sql, sql::byte_at_char(sql, index))
}

fn code_view(
    ui: &mut Ui,
    editor_id: Id,
    buffer: &mut dyn TextBuffer,
    check: Option<&Check>,
    focus: bool,
    scroll_to_caret: bool,
    settings: &EditorSettings,
) -> egui::text_edit::TextEditOutput {
    let font = FontId::monospace(f32::from(settings.font_size));
    let row_height = ui.fonts_mut(|fonts| fonts.row_height(&font));
    let viewport = ui.available_size();
    let gutter_width = if settings.line_numbers { 51.0 } else { 0.0 };
    let code_width = (viewport.x - gutter_width - 30.0).max(72.0);
    let offsets: Vec<_> = check
        .iter()
        .flat_map(|c| c.issues.iter().map(|issue| issue.byte))
        .collect();
    ScrollArea::both()
        .id_salt(editor_id.with("scroll"))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.horizontal_top(|ui| {
                let gutter_pos = ui.cursor().min;
                if settings.line_numbers {
                    ui.allocate_exact_size(vec2(gutter_width, 0.0), Sense::hover());
                }
                let mut layouter = |ui: &Ui, buffer: &dyn TextBuffer, _width: f32| {
                    let mut job = ui.ctx().memory_mut(|m| {
                        m.caches
                            .cache::<egui::cache::FrameCache<egui::text::LayoutJob, Highlighter>>()
                            .get((
                                buffer.as_str(),
                                offsets.as_slice(),
                                settings.font_size,
                                settings.syntax_colors,
                                palette().dark,
                            ))
                    });
                    if settings.wrap {
                        job.wrap.max_width = code_width;
                    }
                    ui.fonts_mut(|fonts| fonts.layout_job(job))
                };
                let out = TextEdit::multiline(buffer)
                    .id(editor_id)
                    .font(font)
                    .code_editor()
                    .frame(false)
                    .margin(Margin::symmetric(15, TOP as i8))
                    .desired_rows(((viewport.y - TOP * 2.0) / row_height).floor().max(1.0) as usize)
                    .desired_width(code_width)
                    .layouter(&mut layouter)
                    .show(ui);
                if settings.line_numbers {
                    let height = (out.response.rect.bottom() - gutter_pos.y).max(viewport.y);
                    let gutter = Rect::from_min_size(gutter_pos, vec2(gutter_width, height));
                    let painter = ui.painter_at(gutter);
                    painter.rect_filled(gutter, 0, palette().canvas);
                    painter.vline(
                        gutter.right(),
                        gutter.y_range(),
                        Stroke::new(1.0_f32, palette().border),
                    );
                    let rows = &out.galley.rows;
                    let first = rows.partition_point(|row| {
                        row.rect().bottom() + out.galley_pos.y < painter.clip_rect().top()
                    });
                    let mut line = rows[..first]
                        .iter()
                        .filter(|row| row.ends_with_newline)
                        .count()
                        + 1;
                    let mut first_in_line = first == 0 || rows[first - 1].ends_with_newline;
                    for row in &rows[first..] {
                        if row.pos.y + out.galley_pos.y > painter.clip_rect().bottom() {
                            break;
                        }
                        if first_in_line {
                            let y = row.rect().center().y + out.galley_pos.y;
                            if check
                                .is_some_and(|c| c.issues.iter().any(|issue| issue.line == line))
                            {
                                painter.circle_filled(
                                    pos2(gutter.left() + 9.0, y),
                                    3.0,
                                    palette().error,
                                );
                            }
                            painter.text(
                                pos2(gutter.right() - 12.0, y),
                                Align2::RIGHT_CENTER,
                                line.to_string(),
                                FontId::monospace(12.0),
                                palette().muted,
                            );
                        }
                        first_in_line = row.ends_with_newline;
                        line += usize::from(first_in_line);
                    }
                }
                if focus {
                    out.response.request_focus();
                }
                if scroll_to_caret && let Some(cursor) = out.cursor_range {
                    ui.scroll_to_rect(
                        out.galley
                            .pos_from_cursor(cursor.primary)
                            .translate(out.galley_pos.to_vec2()),
                        None,
                    );
                }
                out
            })
            .inner
        })
        .inner
}

pub fn cursor(ctx: &Context, tab: u64, sql: &str) -> (usize, usize) {
    sql.chars()
        .take(cursor_range(ctx, tab).primary.index)
        .fold((1, 1), |(line, column), c| {
            if c == '\n' {
                (line + 1, 1)
            } else {
                (line, column + 1)
            }
        })
}

#[derive(Default)]
struct Highlighter;

impl egui::cache::ComputerMut<(&str, &[usize], u8, bool, bool), egui::text::LayoutJob>
    for Highlighter
{
    fn compute(
        &mut self,
        (sql, issues, size, colored, dark): (&str, &[usize], u8, bool, bool),
    ) -> egui::text::LayoutJob {
        highlight(sql, issues, size, colored, dark)
    }
}

fn highlight(
    sql: &str,
    issues: &[usize],
    size: u8,
    colored: bool,
    dark: bool,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let fmt = |color| egui::TextFormat {
        font_id: FontId::monospace(f32::from(size)),
        color,
        valign: Align::Center,
        ..Default::default()
    };
    if sql.len() > sql::INTERACTIVE_LIMIT || sql.is_empty() || (!colored && issues.is_empty()) {
        job.append(sql, 0.0, fmt(palette().ink));
        return job;
    }
    let tokens = sql::lex(sql);
    let mut end = 0;
    for (i, t) in tokens.iter().enumerate() {
        if t.start > end {
            job.append(&sql[end..t.start], 0.0, fmt(palette().ink));
        }
        let color = match (colored, t.kind) {
            (true, Kind::Comment) => syntax_color(dark, 0x60757F, 0xA0AEB9),
            (true, Kind::String) => syntax_color(dark, 0x006F4A, 0xA8D899),
            (true, Kind::Identifier) => syntax_color(dark, 0x1C6382, 0x9DD8F1),
            (true, Kind::Number) => syntax_color(dark, 0x96471B, 0xF6BA87),
            (true, Kind::Variable) => syntax_color(dark, 0x9A335C, 0xEDA5C4),
            (true, Kind::Word)
                if tokens.get(i + 1).is_some_and(|n| n.text == "(")
                    && sql::in_words(t.text, sql::FUNCTIONS) =>
            {
                syntax_color(dark, 0x005987, 0x91C5FF)
            }
            (true, Kind::Word) if sql::in_words(t.text, sql::TYPES) => {
                syntax_color(dark, 0x904518, 0xF4C887)
            }
            (true, Kind::Word)
                if sql::in_words(t.text, sql::KEYWORDS)
                    || sql::in_words(t.text, ROUTINE_KEYWORDS) =>
            {
                syntax_color(dark, 0x603A9A, 0xCFB1FA)
            }
            _ => palette().ink,
        };
        let mut format = fmt(color);
        if issues
            .iter()
            .any(|offset| (t.start..t.end()).contains(offset))
        {
            format.underline = Stroke::new(1.5_f32, palette().error);
        }
        job.append(t.text, 0.0, format);
        end = t.end();
    }
    if end < sql.len() {
        job.append(&sql[end..], 0.0, fmt(palette().ink));
    }
    job
}

fn syntax_color(dark: bool, light: u32, dark_color: u32) -> Color32 {
    rgb(if dark { dark_color } else { light })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query(sql: &str) -> Query {
        Query {
            selections: Default::default(),
            sql: sql.into(),
            assist: Box::default(),
            path: None,
            dirty: false,
            report: None,
            selected_output: 0,
            history: false,
            result_fraction: None,
        }
    }

    fn frame(ctx: &Context, q: &mut Query, events: Vec<Event>, focus: bool) {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 480.0))),
            events,
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            CentralPanel::default().show(ctx, |ui| {
                show(
                    ui,
                    1,
                    q,
                    focus,
                    None,
                    &mut Vec::new(),
                    &EditorSettings::default(),
                )
            });
        });
    }

    fn key(key: Key, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    #[test]
    fn completion_keyboard_and_format_undo_use_the_editor_selection() {
        let ctx = Context::default();
        let mut q = query("");
        frame(&ctx, &mut q, vec![], true);
        frame(&ctx, &mut q, vec![Event::Text("sel".into())], false);
        let menu = q
            .assist
            .menu
            .as_ref()
            .expect("typed prefix opens completion");
        assert_eq!(menu.choices[0].label, "SELECT");
        frame(&ctx, &mut q, vec![key(Key::Tab, Modifiers::NONE)], false);
        assert_eq!(q.sql, "SELECT");
        assert!(q.assist.menu.is_none());
        frame(&ctx, &mut q, vec![key(Key::Space, Modifiers::CTRL)], false);
        assert!(q.assist.menu.is_some());
        frame(&ctx, &mut q, vec![key(Key::Escape, Modifiers::NONE)], false);
        assert!(q.assist.menu.is_none());

        let before = "SELECT '前'; select a,b from t where c=1; SELECT '后';";
        let mut q = query(before);
        let ctx = Context::default();
        frame(&ctx, &mut q, vec![], true);
        let start = before.find("select").unwrap();
        let end = before[start..].find(';').unwrap() + start;
        let mut state = TextEdit::load_state(&ctx, id(1)).unwrap();
        state.cursor.set_char_range(Some(CCursorRange::two(
            CCursor::new(before[..start].chars().count()),
            CCursor::new(before[..end].chars().count()),
        )));
        state.store(&ctx, id(1));
        frame(
            &ctx,
            &mut q,
            vec![key(Key::F, Modifiers::CTRL | Modifiers::SHIFT)],
            false,
        );
        assert!(
            q.sql.starts_with("SELECT '前'; SELECT a,") && q.sql.ends_with("; SELECT '后';"),
            "{}",
            q.sql
        );
        assert!(selection(&ctx, 1, &q.sql).contains("\nWHERE c = 1"));
        frame(
            &ctx,
            &mut q,
            vec![key(Key::Z, Modifiers::CTRL | Modifiers::COMMAND)],
            false,
        );
        assert_eq!(q.sql, before);
    }

    #[test]
    fn highlight_preserves_unicode_and_styles_functions_and_errors() {
        let sql = "SELECT SUM(`金额`), @v, '中文', 12 # foo";
        let offset = sql.find("SUM").unwrap();
        let job = highlight(sql, &[offset], 15, true, false);
        assert_eq!(job.text, sql);
        let style = |value: &str| {
            &job.sections
                .iter()
                .find(|s| &sql[s.byte_range.clone()] == value)
                .unwrap()
                .format
        };
        assert_ne!(style("SUM").color, style("SELECT").color);
        assert_ne!(style("@v").color, style("'中文'").color);
        assert!(style("SUM").underline.width > 0.0);
    }

    #[test]
    fn wrapped_selection_matches_the_text_rows_at_different_font_sizes() {
        let sql = format!("{}\nSELECT 1;", "SELECT field_name, ".repeat(12));
        for font_size in [12, 26] {
            let ctx = Context::default();
            super::super::style::setup(&ctx);
            let editor = id(1);
            let settings = EditorSettings {
                font_size,
                wrap: true,
                ..Default::default()
            };
            let mut state = egui::text_edit::TextEditState::default();
            state.cursor.set_char_range(Some(CCursorRange::two(
                CCursor::new(0),
                CCursor::new(sql.chars().count()),
            )));
            state.store(&ctx, editor);
            ctx.memory_mut(|memory| memory.request_focus(editor));
            let _ = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(500.0, 320.0))),
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        let mut buffer = sql.as_str();
                        let out = code_view(ui, editor, &mut buffer, None, false, false, &settings);
                        let font = FontId::monospace(f32::from(font_size));
                        let expected = ui.fonts_mut(|fonts| fonts.row_height(&font));
                        assert!(out.galley.rows.len() > 2);
                        for row in &out.galley.rows {
                            assert!((row.size.y - expected).abs() <= 1.0);
                            let vertices = &row.visuals.mesh.vertices;
                            let mut selection = Rect::NOTHING;
                            for vertex in vertices {
                                if vertex.color == ui.visuals().selection.bg_fill {
                                    selection.extend_with(vertex.pos);
                                }
                            }
                            assert_eq!(selection.y_range(), Rangef::new(0.0, row.size.y));
                            for glyph in &vertices[row.visuals.glyph_vertex_range.clone()] {
                                assert!(
                                    (selection.top()..=selection.bottom()).contains(&glyph.pos.y)
                                );
                            }
                        }
                    });
                },
            );
        }
    }

    #[test]
    fn ctrl_click_on_sql_opens_the_reference_under_the_mouse() {
        let ctx = Context::default();
        let mut q = query("SELECT '中文'\nFROM `仓库`.items;");
        let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 480.0)));
        let mut pos = Pos2::ZERO;
        let _ = ctx.run(
            RawInput {
                screen_rect,
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    let mut buffer = q.sql.as_str();
                    let out = code_view(
                        ui,
                        id(1),
                        &mut buffer,
                        None,
                        false,
                        false,
                        &EditorSettings::default(),
                    );
                    let index = q.sql[..q.sql.find("items").unwrap()].chars().count();
                    let caret = out.galley.pos_from_cursor(CCursor::new(index));
                    pos = out.galley_pos + vec2(caret.left() + 2.0, caret.center().y);
                });
            },
        );
        let mut actions = Vec::new();
        for pressed in [true, false] {
            let input = RawInput {
                screen_rect,
                modifiers: Modifiers::CTRL,
                events: vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::CTRL,
                    },
                ],
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    show(
                        ui,
                        1,
                        &mut q,
                        false,
                        None,
                        &mut actions,
                        &EditorSettings::default(),
                    )
                });
            });
        }
        let [Action::LookupDefinition(1, object)] = actions.as_slice() else {
            panic!("expected one source lookup")
        };
        assert_eq!(object.schema.as_deref(), Some("仓库"));
        assert_eq!(object.name, "items");
        assert!(!q.dirty);
    }
}
