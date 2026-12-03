use super::locale::{msg, tr};
use super::{Action, Session, style::*};
use crate::{db, preferences::Preferences, profiles::Profile};
use eframe::egui::{self, *};
use std::time::Duration;

const MAX_CELL_DISPLAY_WIDTH: usize = 120;
const MAX_TRANSCRIPT_BYTES: usize = 512 * 1024;

pub(super) struct Console {
    pub transcript: String,
    pub input: String,
    pub schema: Option<String>,
    pub history: Vec<String>,
    pub history_index: Option<usize>,
    pub draft_before_history: String,
    pub pending_vertical: bool,
    pub pending_schema: Option<String>,
    pub scroll_to_bottom: bool,
    pub focus_input: bool,
}

#[derive(Debug, Eq, PartialEq)]
pub(super) enum ParsedCommand {
    Empty,
    Help,
    Clear,
    Status,
    Exit,
    Use(String),
    Sql { sql: String, vertical: bool },
}

impl Console {
    pub(super) fn new(
        profile: &Profile,
        info: Option<&db::SessionInfo>,
        schema: Option<String>,
    ) -> Self {
        let version = info.map_or("unknown", |i| i.version.as_str());
        let mut transcript = format!("Dockline SQL · {}\n", tr("MySQL Command-Line Console"));
        transcript.push_str(&msg!(
            "Connected to {} ({}:{}) · MySQL {version}\n",
            "已连接 {} ({}:{}) · MySQL {version}\n",
            profile.name,
            profile.host,
            profile.port
        ));
        if let Some(db_name) = schema.as_deref().filter(|s| !s.is_empty()) {
            transcript.push_str(&msg!(
                "Active schema: {db_name}\n",
                "当前数据库：{db_name}\n"
            ));
        }
        transcript.push_str(tr(
            "Enter SQL statements (end with ; or \\G) and press Enter. Type 'help' for CLI commands.\n\n",
        ));
        Self {
            transcript,
            input: String::new(),
            schema: schema.filter(|s| !s.is_empty()),
            history: Vec::new(),
            history_index: None,
            draft_before_history: String::new(),
            pending_vertical: false,
            pending_schema: None,
            scroll_to_bottom: true,
            focus_input: true,
        }
    }

    pub(super) fn prompt(&self) -> String {
        match self.schema.as_deref().filter(|s| !s.is_empty()) {
            Some(db_name) => format!("mysql [{db_name}]>"),
            None => "mysql>".into(),
        }
    }

    pub(super) fn append(&mut self, text: &str) {
        self.transcript.push_str(text);
        if self.transcript.len() > MAX_TRANSCRIPT_BYTES {
            let mut cut = self.transcript.len() - MAX_TRANSCRIPT_BYTES;
            while cut < self.transcript.len() && !self.transcript.is_char_boundary(cut) {
                cut += 1;
            }
            let boundary = self.transcript[cut..]
                .find('\n')
                .map_or(cut, |off| cut + off + 1);
            if boundary <= self.transcript.len() && self.transcript.is_char_boundary(boundary) {
                self.transcript.drain(..boundary);
            }
        }
        self.scroll_to_bottom = true;
    }

    pub(super) fn append_report(&mut self, report: &db::RunReport) {
        let vertical = std::mem::take(&mut self.pending_vertical);
        let pending_schema = self.pending_schema.take();
        if report.failure.is_none()
            && let Some(schema) = pending_schema
        {
            self.schema = Some(schema);
        }
        let formatted = format_report(report, vertical);
        self.append(&formatted);
        self.focus_input = true;
    }

    pub(super) fn record_history(&mut self, raw: &str) {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return;
        }
        if self.history.last().is_none_or(|last| last != trimmed) {
            self.history.push(trimmed.to_owned());
            if self.history.len() > 200 {
                self.history.remove(0);
            }
        }
        self.history_index = None;
        self.draft_before_history.clear();
    }

    fn history_prev(&mut self) {
        if self.history.is_empty() {
            return;
        }
        let next = match self.history_index {
            None => {
                self.draft_before_history = self.input.clone();
                self.history.len() - 1
            }
            Some(0) => 0,
            Some(i) => i - 1,
        };
        self.history_index = Some(next);
        self.input = self.history[next].clone();
    }

    fn history_next(&mut self) {
        let Some(idx) = self.history_index else {
            return;
        };
        if idx + 1 >= self.history.len() {
            self.history_index = None;
            self.input = std::mem::take(&mut self.draft_before_history);
        } else {
            let next = idx + 1;
            self.history_index = Some(next);
            self.input = self.history[next].clone();
        }
    }
}

pub(super) fn parse_command(raw: &str) -> ParsedCommand {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return ParsedCommand::Empty;
    }
    let lowered = trimmed.trim_end_matches(';').trim().to_ascii_lowercase();
    match lowered.as_str() {
        "help" | "\\h" | "?" => return ParsedCommand::Help,
        "clear" | "cls" | "\\c" => return ParsedCommand::Clear,
        "status" | "\\s" => return ParsedCommand::Status,
        "exit" | "quit" | "\\q" => return ParsedCommand::Exit,
        _ => {}
    }
    if let Some(rest) = trimmed
        .strip_prefix("USE ")
        .or_else(|| trimmed.strip_prefix("use "))
        .or_else(|| trimmed.strip_prefix("Use "))
    {
        let db_name = rest
            .trim()
            .trim_end_matches(';')
            .trim()
            .trim_matches('`')
            .replace("``", "`");
        if !db_name.is_empty() && !db_name.contains([' ', '\t', '\n', '\r', ';']) {
            return ParsedCommand::Use(db_name);
        }
    }
    if let Some(body) = trimmed.strip_suffix("\\G") {
        let sql = body.trim().trim_end_matches(';').trim();
        if sql.is_empty() {
            return ParsedCommand::Empty;
        }
        return ParsedCommand::Sql {
            sql: format!("{sql};"),
            vertical: true,
        };
    }
    if let Some(body) = trimmed.strip_suffix("\\g") {
        let sql = body.trim().trim_end_matches(';').trim();
        if sql.is_empty() {
            return ParsedCommand::Empty;
        }
        return ParsedCommand::Sql {
            sql: format!("{sql};"),
            vertical: false,
        };
    }
    let sql = if trimmed.ends_with(';') {
        trimmed.to_owned()
    } else {
        format!("{trimmed};")
    };
    ParsedCommand::Sql {
        sql,
        vertical: false,
    }
}

pub(super) fn help_text() -> String {
    msg!(
        "Built-in CLI commands:\n\
         \x20 help | \\h | ?     Show this help\n\
         \x20 clear | cls | \\c  Clear console output\n\
         \x20 status | \\s       Show current connection status\n\
         \x20 use <schema>      Switch active schema\n\
         \x20 <sql>;            Execute SQL and print ASCII table\n\
         \x20 <sql>\\G           Execute SQL and print vertical rows\n\
         \x20 exit | quit | \\q  Close console tab\n\
         \x20 Up / Down         Cycle command history\n\n",
        "内置命令行指令：\n\
         \x20 help | \\h | ?     显示帮助信息\n\
         \x20 clear | cls | \\c  清空控制台输出\n\
         \x20 status | \\s       查看当前连接与会话状态\n\
         \x20 use <数据库>       切换当前活动数据库\n\
         \x20 <SQL>;            执行 SQL 并以表格形式输出\n\
         \x20 <SQL>\\G           执行 SQL 并以纵向键值形式输出\n\
         \x20 exit | quit | \\q  关闭命令行标签页\n\
         \x20 上 / 下方向键      切换历史命令\n\n"
    )
}

pub(super) fn status_text(
    profile: Option<&Profile>,
    session: Option<&Session>,
    schema: Option<&str>,
) -> String {
    let mut out = String::new();
    if let Some(p) = profile {
        out.push_str(&format!(
            "{:<17}{} ({}:{})\n",
            tr("Connection:"),
            p.name,
            p.host,
            p.port
        ));
        out.push_str(&format!("{:<17}{}\n", tr("User:"), p.user));
        out.push_str(&format!(
            "{:<17}{} / {}\n",
            tr("TLS / SSH:"),
            tr(p.tls_mode().label()),
            if p.ssh.as_ref().is_some_and(|s| s.enabled) {
                tr("SSH tunnel")
            } else {
                tr("Direct")
            }
        ));
    }
    if let Some(info) = session.and_then(|s| s.info.as_ref()) {
        out.push_str(&format!(
            "{:<17}MySQL {}\n",
            tr("Server version:"),
            info.version
        ));
        out.push_str(&format!("{:<17}{}\n", tr("Connection ID:"), info.id));
    } else {
        out.push_str(&format!(
            "{:<17}{}\n",
            tr("Session state:"),
            tr("Disconnected")
        ));
    }
    out.push_str(&format!(
        "{:<17}{}\n\n",
        tr("Active schema:"),
        schema.filter(|s| !s.is_empty()).unwrap_or(tr("(none)"))
    ));
    out
}

pub(super) fn format_report(report: &db::RunReport, vertical: bool) -> String {
    let mut out = String::new();
    for output in &report.outputs {
        match output {
            db::Output::Grid(grid) => {
                if vertical {
                    out.push_str(&format_grid_vertical(grid, report.elapsed));
                } else {
                    out.push_str(&format_grid_table(grid, report.elapsed));
                }
            }
            db::Output::Status {
                affected,
                warnings,
                insert_id,
                info,
            } => {
                let row_word = if *affected == 1 { "row" } else { "rows" };
                out.push_str(&format!(
                    "Query OK, {affected} {row_word} affected ({:.2} sec)\n",
                    report.elapsed.as_secs_f64()
                ));
                if *warnings > 0 {
                    out.push_str(&format!("Warnings: {warnings}\n"));
                }
                if let Some(id) = insert_id {
                    out.push_str(&format!("Last insert ID: {id}\n"));
                }
                if !info.is_empty() {
                    out.push_str(info);
                    out.push('\n');
                }
            }
        }
        out.push('\n');
    }
    if let Some(failure) = &report.failure {
        out.push_str(&format!("{}\n\n", failure.display_text()));
    } else if report.outputs.is_empty() {
        out.push_str(&format!(
            "Query OK ({:.2} sec)\n\n",
            report.elapsed.as_secs_f64()
        ));
    }
    out
}

fn char_display_width(c: char) -> usize {
    if c.is_ascii() {
        1
    } else {
        // CJK, Fullwidth forms, and wide symbols occupy 2 columns in monospace terminals.
        let cp = c as u32;
        if (0x1100..=0x115F).contains(&cp)
            || (0x2E80..=0xA4CF).contains(&cp)
            || (0xAC00..=0xD7A3).contains(&cp)
            || (0xF900..=0xFAFF).contains(&cp)
            || (0xFE10..=0xFE6F).contains(&cp)
            || (0xFF00..=0xFF60).contains(&cp)
            || (0xFFE0..=0xFFE6).contains(&cp)
            || (0x20000..=0x2FFFD).contains(&cp)
        {
            2
        } else {
            1
        }
    }
}

fn display_width(s: &str) -> usize {
    s.chars().map(char_display_width).sum()
}

fn sanitize_cell(cell: &db::Cell) -> String {
    match cell {
        db::Cell::Null => "NULL".into(),
        _ => {
            let single = cell.text().replace(['\r', '\n', '\t'], " ");
            let mut out = String::new();
            let mut width = 0usize;
            for ch in single.chars() {
                let w = char_display_width(ch);
                if width + w > MAX_CELL_DISPLAY_WIDTH {
                    out.push('…');
                    break;
                }
                out.push(ch);
                width += w;
            }
            out
        }
    }
}

fn pad_cell(s: &str, target_width: usize) -> String {
    let w = display_width(s);
    if w >= target_width {
        s.to_owned()
    } else {
        format!("{s}{}", " ".repeat(target_width - w))
    }
}

fn format_grid_table(grid: &db::Grid, elapsed: Duration) -> String {
    if grid.rows.is_empty() {
        return format!("Empty set ({:.2} sec)\n", elapsed.as_secs_f64());
    }
    let cols = grid.columns.len();
    let mut widths: Vec<usize> = grid
        .columns
        .iter()
        .map(|name| display_width(name).max(1))
        .collect();
    let cells: Vec<Vec<String>> = grid
        .rows
        .iter()
        .map(|row| {
            (0..cols)
                .map(|c| {
                    let text = row.get(c).map_or_else(|| "NULL".to_owned(), sanitize_cell);
                    widths[c] = widths[c].max(display_width(&text));
                    text
                })
                .collect()
        })
        .collect();

    let mut sep = String::from("+");
    for &w in &widths {
        sep.push_str(&"-".repeat(w + 2));
        sep.push('+');
    }
    sep.push('\n');

    let mut out = String::new();
    out.push_str(&sep);
    out.push('|');
    for (c, name) in grid.columns.iter().enumerate() {
        out.push(' ');
        out.push_str(&pad_cell(name, widths[c]));
        out.push_str(" |");
    }
    out.push('\n');
    out.push_str(&sep);
    for row in &cells {
        out.push('|');
        for (c, val) in row.iter().enumerate() {
            out.push(' ');
            out.push_str(&pad_cell(val, widths[c]));
            out.push_str(" |");
        }
        out.push('\n');
    }
    out.push_str(&sep);
    let row_word = if grid.rows.len() == 1 { "row" } else { "rows" };
    let suffix = if grid.more_rows { " (truncated)" } else { "" };
    out.push_str(&format!(
        "{} {row_word} in set{suffix} ({:.2} sec)\n",
        grid.rows.len(),
        elapsed.as_secs_f64()
    ));
    out
}

fn format_grid_vertical(grid: &db::Grid, elapsed: Duration) -> String {
    if grid.rows.is_empty() {
        return format!("Empty set ({:.2} sec)\n", elapsed.as_secs_f64());
    }
    let label_width = grid
        .columns
        .iter()
        .map(|c| display_width(c))
        .max()
        .unwrap_or(1);
    let mut out = String::new();
    for (idx, row) in grid.rows.iter().enumerate() {
        out.push_str(&format!(
            "*************************** {}. row ***************************\n",
            idx + 1
        ));
        for (c, col) in grid.columns.iter().enumerate() {
            const MAX_VERTICAL_CELL_CHARS: usize = 2000;
            let raw = match row.get(c) {
                None | Some(db::Cell::Null) => "NULL",
                Some(cell) => cell.text(),
            };
            let cleaned = raw.replace('\t', "    ").replace('\r', "");
            let val: std::borrow::Cow<'_, str> = if cleaned.chars().count()
                > MAX_VERTICAL_CELL_CHARS
            {
                let mut truncated: String = cleaned.chars().take(MAX_VERTICAL_CELL_CHARS).collect();
                truncated.push('…');
                std::borrow::Cow::Owned(truncated)
            } else {
                std::borrow::Cow::Borrowed(&cleaned)
            };
            let pad = " ".repeat(label_width.saturating_sub(display_width(col)));
            out.push_str(&format!("{pad}{col}: {val}\n"));
        }
    }
    let row_word = if grid.rows.len() == 1 { "row" } else { "rows" };
    out.push_str(&format!(
        "{} {row_word} in set ({:.2} sec)\n",
        grid.rows.len(),
        elapsed.as_secs_f64()
    ));
    out
}

#[allow(clippy::too_many_arguments)]
pub(super) fn show(
    ui: &mut Ui,
    tab: u64,
    console: &mut Console,
    profile: Option<&Profile>,
    session: Option<&Session>,
    actions: &mut Vec<Action>,
    settings: &Preferences,
) {
    let connected = session.and_then(|s| s.info.as_ref()).is_some();
    let running = session.is_some_and(|s| s.running == Some(tab));
    let busy = session.is_some_and(|s| s.running.is_some() || s.cancelling);
    let cancelling = session.is_some_and(|s| s.cancelling);

    let header = frame(palette().canvas, 12, 5).show(ui, |ui| {
        ui.horizontal(|ui| {
            icon(ui, Icon::Terminal, 15.0, palette().accent);
            let conn_name = profile.map_or(tr("Disconnected"), |p| p.name.as_str());
            ui.label(text(conn_name, 13.5, palette().ink).strong());
            if let Some(schema) = console.schema.as_deref() {
                pill(ui, schema, palette().soft, palette().accent);
            }
            if running {
                ui.spinner();
                ui.label(text(tr("Running…"), 12.0, palette().accent));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, Some(Icon::Copy), tr("Copy output"), ButtonKind::Ghost).clicked() {
                    ui.ctx().copy_text(console.transcript.clone());
                }
                if button(ui, None, tr("Clear"), ButtonKind::Ghost).clicked() {
                    console.transcript.clear();
                    console.focus_input = true;
                }
                if (running || cancelling)
                    && let Some(p) = profile
                {
                    let can_cancel = !cancelling
                        && session
                            .and_then(|s| s.info.as_ref())
                            .is_some_and(db::SessionInfo::can_cancel);
                    if ui
                        .add_enabled_ui(can_cancel, |ui| {
                            button(
                                ui,
                                Some(Icon::Stop),
                                tr("Cancel query"),
                                ButtonKind::Outline,
                            )
                        })
                        .inner
                        .clicked()
                    {
                        actions.push(Action::Cancel(p.id.clone()));
                    }
                }
            });
        });
    });
    ui.painter().hline(
        header.response.rect.x_range(),
        header.response.rect.bottom() - 0.5,
        Stroke::new(1.0_f32, palette().border),
    );

    let term_bg = rgb(0x111720);
    let term_fg = rgb(0xE2E8F0);
    let term_prompt = rgb(0x5EEAD4);
    let term_muted = rgb(0x7C8DA1);
    let font = console_font_id(ui.ctx(), f32::from(settings.editor.font_size));

    let mut submit = false;
    let input_id = Id::new(("console-input", tab));
    let output_id = Id::new(("console-output", tab));

    CentralPanel::default()
        .frame(frame(term_bg, 14, 10))
        .show_inside(ui, |ui| {
            let scroll_rect = ui.available_rect_before_wrap();
            let stick = std::mem::take(&mut console.scroll_to_bottom);
            let input_focused = ui.ctx().memory(|m| m.has_focus(input_id));

            // Handle shell-style keybindings before the inline TextEdit consumes them.
            let mut move_cursor_end = false;
            if input_focused && !busy {
                let single_line = !console.input.contains('\n');
                let plain_enter = ui.ctx().input_mut(|i| {
                    !i.modifiers.shift
                        && !i.modifiers.ctrl
                        && !i.modifiers.alt
                        && !i.modifiers.command
                        && i.consume_key(Modifiers::NONE, Key::Enter)
                });
                if plain_enter {
                    submit = true;
                } else if ui
                    .ctx()
                    .input_mut(|i| i.consume_key(Modifiers::CTRL, Key::L))
                {
                    console.transcript.clear();
                    console.scroll_to_bottom = true;
                } else if single_line
                    && ui.ctx().input_mut(|i| {
                        !i.modifiers.shift
                            && !i.modifiers.ctrl
                            && !i.modifiers.alt
                            && i.consume_key(Modifiers::NONE, Key::ArrowUp)
                    })
                {
                    console.history_prev();
                    move_cursor_end = true;
                } else if single_line
                    && ui.ctx().input_mut(|i| {
                        !i.modifiers.shift
                            && !i.modifiers.ctrl
                            && !i.modifiers.alt
                            && i.consume_key(Modifiers::NONE, Key::ArrowDown)
                    })
                {
                    console.history_next();
                    move_cursor_end = true;
                }
            }

            let mut request_input_focus = std::mem::take(&mut console.focus_input);
            ScrollArea::both()
                .id_salt(("console-scroll", tab))
                .auto_shrink([false, false])
                .animated(false)
                .stick_to_bottom(true)
                .scroll_source(
                    egui::scroll_area::ScrollSource::SCROLL_BAR
                        | egui::scroll_area::ScrollSource::MOUSE_WHEEL,
                )
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let content_w = scroll_rect.width().max(260.0);

                    // 1. Historical transcript (selectable & copyable, zero artificial padding).
                    if !console.transcript.is_empty() {
                        let mut text_view = console.transcript.trim_end_matches('\n');
                        let out = TextEdit::multiline(&mut text_view)
                            .id(output_id)
                            .font(font.clone())
                            .text_color(term_fg)
                            .frame(false)
                            .code_editor()
                            .desired_rows(1)
                            .desired_width(content_w)
                            .show(ui);
                        if ui.ctx().is_being_dragged(out.response.id)
                            && ui.input(|i| i.pointer.primary_down())
                        {
                            let wheel = ui.input(|i| i.smooth_scroll_delta);
                            if wheel != Vec2::ZERO {
                                ui.ctx().input_mut(|i| i.smooth_scroll_delta = Vec2::ZERO);
                                ui.scroll_with_delta_animation(
                                    wheel,
                                    egui::style::ScrollAnimation::none(),
                                );
                                ui.ctx().request_repaint();
                            }
                        }
                    }

                    // 2. Inline active prompt directly below the last output line.
                    let prompt_row = ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let prompt_text = console.prompt();
                        let prompt_resp = ui.label(
                            RichText::new(&prompt_text)
                                .font(font.clone())
                                .color(term_prompt)
                                .strong(),
                        );
                        if running {
                            ui.add(Spinner::new().size(13.0).color(term_prompt));
                            ui.label(
                                RichText::new(tr("Executing…"))
                                    .font(font.clone())
                                    .color(term_muted),
                            );
                            None
                        } else {
                            let edit_w = (content_w - prompt_resp.rect.width() - 10.0).max(160.0);
                            let mut output = TextEdit::multiline(&mut console.input)
                                .id(input_id)
                                .font(font.clone())
                                .text_color(term_fg)
                                .frame(false)
                                .code_editor()
                                .desired_rows(1)
                                .desired_width(edit_w)
                                .hint_text(
                                    RichText::new(if connected {
                                        tr("Type SQL or 'help' (Enter to run, Shift+Enter newline)")
                                    } else {
                                        tr("Connection is offline")
                                    })
                                    .font(font.clone())
                                    .color(term_muted),
                                )
                                .show(ui);
                            if move_cursor_end {
                                let end = egui::text::CCursor::new(console.input.chars().count());
                                output
                                    .state
                                    .cursor
                                    .set_char_range(Some(egui::text::CCursorRange::one(end)));
                                output.state.store(ui.ctx(), input_id);
                            }
                            if output.response.changed() {
                                console.scroll_to_bottom = true;
                            }
                            Some(output.response)
                        }
                    });

                    // 3. Clicking empty dark canvas below the prompt focuses the inline cursor.
                    let remaining_h = (scroll_rect.height() - ui.min_rect().height()).max(64.0);
                    let (_, filler) =
                        ui.allocate_exact_size(vec2(content_w, remaining_h), Sense::click());
                    if filler.clicked() {
                        request_input_focus = true;
                    }

                    if let Some(edit_resp) = prompt_row.inner {
                        if request_input_focus && !busy {
                            edit_resp.request_focus();
                        }
                        if stick {
                            edit_resp.scroll_to_me(Some(Align::BOTTOM));
                        }
                    } else if stick {
                        prompt_row.response.scroll_to_me(Some(Align::BOTTOM));
                    }
                });
        });

    if submit {
        actions.push(Action::ConsoleSubmit(tab));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_builtin_cli_commands_and_sql_terminators() {
        assert_eq!(parse_command("  "), ParsedCommand::Empty);
        assert_eq!(parse_command("help"), ParsedCommand::Help);
        assert_eq!(parse_command("\\h"), ParsedCommand::Help);
        assert_eq!(parse_command("CLS;"), ParsedCommand::Clear);
        assert_eq!(parse_command("\\s"), ParsedCommand::Status);
        assert_eq!(parse_command("quit"), ParsedCommand::Exit);
        assert_eq!(
            parse_command("USE `erow_biz`;"),
            ParsedCommand::Use("erow_biz".into())
        );
        assert_eq!(
            parse_command("SELECT 1 \\G"),
            ParsedCommand::Sql {
                sql: "SELECT 1;".into(),
                vertical: true
            }
        );
        assert_eq!(
            parse_command("SHOW TABLES"),
            ParsedCommand::Sql {
                sql: "SHOW TABLES;".into(),
                vertical: false
            }
        );
    }

    #[test]
    fn formats_ascii_table_and_vertical_output_with_cjk_alignment() {
        let grid = db::Grid {
            columns: vec!["id".into(), "name".into()],
            column_meta: vec![],
            rows: vec![
                vec![db::Cell::Text("1".into()), db::Cell::Text("测试".into())],
                vec![db::Cell::Text("2".into()), db::Cell::Null],
            ],
            total_rows: 2,
            truncated_cells: false,
            more_rows: false,
        };
        let report = db::RunReport {
            outputs: vec![db::Output::Grid(grid)],
            elapsed: Duration::from_millis(12),
            failure: None,
            omitted_sets: 0,
            server_page: None,
            in_transaction: None,
            no_backslash_escapes: false,
        };

        let table = format_report(&report, false);
        let lines: Vec<&str> = table.lines().collect();
        // Border lines and row lines must all share identical visual column width.
        let border_w = display_width(lines[0]);
        for line in &lines[..5] {
            assert_eq!(display_width(line), border_w, "misaligned line: {line}");
        }
        assert!(table.contains("2 rows in set"));

        let vertical = format_report(&report, true);
        assert!(vertical.contains("1. row"));
        assert!(vertical.contains("name: 测试"));
        assert!(vertical.contains("name: NULL"));
    }

    #[test]
    fn append_truncates_large_multibyte_transcript_on_char_boundary() {
        let profile = Profile::default();
        let mut console = Console::new(&profile, None, None);
        // Append > 512 KiB of 3-byte Chinese characters so truncation hits inside a multi-byte char
        let chunk = "中文测试行数据记录\n".repeat(4_000);
        for _ in 0..8 {
            console.append(&chunk);
        }
        assert!(console.transcript.len() <= 512 * 1024 + 64);
        assert!(console.transcript.contains("中文测试行数据记录"));
    }
}
