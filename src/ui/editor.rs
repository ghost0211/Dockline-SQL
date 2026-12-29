use super::locale::{msg, tr};
use super::{Action, Query, SQL_FILE_LIMIT, Session, style::*, suggestions};
use crate::preferences::Editor as EditorSettings;
use crate::sql::{
    self, Check, Kind,
    completion::{Choice, CompletionOptions, Context as Completion},
};
use eframe::egui::{
    self,
    text::{CCursor, CCursorRange},
    *,
};
use std::{
    ops::Range,
    sync::{Arc, OnceLock, mpsc},
    time::{Duration, Instant},
};

/// Scripts at or above 512 KiB open in the virtualized read-only viewer by default
/// and activate large-file safeguards (no soft wrap, bounded undo history) in edit mode.
pub const LARGE_SCRIPT_THRESHOLD: usize = 512 * 1024;
/// Maximum characters laid out per visual line in the virtualized viewer so
/// multi-megabyte single-line dump statements still paint in sub-millisecond time.
const VIEWER_MAX_LINE_CHARS: usize = 4096;
/// Maximum undo snapshots kept by egui's TextEdit in large-file edit mode.
const LARGE_FILE_MAX_UNDOS: usize = 8;
/// Cap overview-ruler tick scan work when a search term matches tens of thousands of places.
const MAX_OVERVIEW_TICKS: usize = 1024;

struct CheckJob {
    rev: u64,
    sql: String,
    reply: mpsc::Sender<(u64, Check)>,
    ctx: Context,
}

fn syntax_worker() -> &'static mpsc::Sender<CheckJob> {
    static WORKER: OnceLock<mpsc::Sender<CheckJob>> = OnceLock::new();
    WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<CheckJob>();
        std::thread::spawn(move || {
            while let Ok(job) = rx.recv() {
                let check = sql::check(&job.sql);
                let _ = job.reply.send((job.rev, check));
                job.ctx.request_repaint();
            }
        });
        tx
    })
}

const TOP: f32 = 14.0;

struct Menu {
    choices: Vec<Choice>,
    selection: usize,
    range: Range<usize>,
    caret: usize,
    rect: Rect,
}

#[derive(Default)]
pub(super) struct FindBar {
    pub open: bool,
    pub show_replace: bool,
    pub term: String,
    pub replacement: String,
    pub match_case: bool,
    pub focus_find: bool,
    cached_rev: u64,
    cached_len: usize,
    cached_term: String,
    cached_match_case: bool,
    cached_matches: Arc<Vec<Range<usize>>>,
}

impl FindBar {
    fn matches(&mut self, rev: u64, sql: &str) -> &[Range<usize>] {
        self.ensure_matches(rev, sql);
        &self.cached_matches
    }

    fn matches_arc(&mut self, rev: u64, sql: &str) -> Arc<Vec<Range<usize>>> {
        self.ensure_matches(rev, sql);
        Arc::clone(&self.cached_matches)
    }

    fn ensure_matches(&mut self, rev: u64, sql: &str) {
        if self.term.is_empty() {
            if !self.cached_matches.is_empty() {
                self.cached_matches = Arc::new(Vec::new());
            }
            self.cached_term.clear();
            return;
        }
        if self.cached_rev != rev
            || self.cached_len != sql.len()
            || self.cached_term != self.term
            || self.cached_match_case != self.match_case
        {
            self.cached_matches = Arc::new(find_all_matches(sql, &self.term, self.match_case));
            self.cached_rev = rev;
            self.cached_len = sql.len();
            self.cached_term = self.term.clone();
            self.cached_match_case = self.match_case;
        }
    }
}

#[derive(Clone)]
struct CachedGalley {
    galley: Arc<Galley>,
    /// 1-based logical line number for each visual row in `galley.rows`.
    row_lines: Arc<Vec<usize>>,
    font_size: u8,
    syntax_colors: bool,
    dark: bool,
    use_named: bool,
    font_gen: u64,
    wrap_width_bits: u32,
    pixels_per_point_bits: u32,
    issues: Arc<[usize]>,
    ink_color: Color32,
    error_color: Color32,
}

#[derive(Default)]
struct GalleyCache {
    entry: Option<CachedGalley>,
}

impl GalleyCache {
    #[allow(clippy::too_many_arguments)]
    fn get_or_layout(
        &mut self,
        ui: &Ui,
        text: &str,
        offsets: &[usize],
        font_size: u8,
        syntax_colors: bool,
        dark: bool,
        use_named: bool,
        font_gen: u64,
        wrap_width: Option<f32>,
    ) -> (Arc<Galley>, Arc<Vec<usize>>) {
        let wrap_width_bits = wrap_width.unwrap_or(f32::INFINITY).to_bits();
        let ppp_bits = ui.ctx().pixels_per_point().to_bits();
        let pal = palette();
        if let Some(cached) = &self.entry
            && cached.font_size == font_size
            && cached.syntax_colors == syntax_colors
            && cached.dark == dark
            && cached.use_named == use_named
            && cached.font_gen == font_gen
            && cached.wrap_width_bits == wrap_width_bits
            && cached.pixels_per_point_bits == ppp_bits
            && cached.ink_color == pal.ink
            && cached.error_color == pal.error
            && cached.issues.as_ref() == offsets
            && cached.galley.text().len() == text.len()
            && cached.galley.text() == text
        {
            return (Arc::clone(&cached.galley), Arc::clone(&cached.row_lines));
        }
        let mut job = highlight(text, offsets, font_size, syntax_colors, dark, use_named);
        if let Some(max_w) = wrap_width {
            job.wrap.max_width = max_w;
        }
        if text.len() >= LARGE_SCRIPT_THRESHOLD {
            // Avoid epaint's per-paragraph HashMap splitting (which inserts tens of thousands
            // of cache entries and causes multi-second flush_cache() stalls on eviction).
            job.wrap.max_rows = usize::MAX - 1;
        }
        let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
        let row_lines = Arc::new(build_row_lines(&galley));
        self.entry = Some(CachedGalley {
            galley: Arc::clone(&galley),
            row_lines: Arc::clone(&row_lines),
            font_size,
            syntax_colors,
            dark,
            use_named,
            font_gen,
            wrap_width_bits,
            pixels_per_point_bits: ppp_bits,
            issues: Arc::from(offsets),
            ink_color: pal.ink,
            error_color: pal.error,
        });
        (galley, row_lines)
    }

    fn clear(&mut self) {
        self.entry = None;
    }
}

fn build_row_lines(galley: &Galley) -> Vec<usize> {
    let mut row_lines = Vec::with_capacity(galley.rows.len());
    let mut line = 1usize;
    for row in &galley.rows {
        row_lines.push(line);
        if row.ends_with_newline {
            line += 1;
        }
    }
    row_lines
}

#[derive(Default)]
struct CursorPosCache {
    rev: u64,
    sql_len: usize,
    char_idx: usize,
    line: usize,
    col: usize,
    valid: bool,
}

#[derive(Default)]
struct LineIndex {
    rev: u64,
    len: usize,
    /// Byte start offset for each 0-based line.
    starts: Vec<usize>,
    /// Upper-bound visible character estimate across lines for horizontal scroll width.
    max_display_chars: usize,
    has_truncated_lines: bool,
}

impl LineIndex {
    fn ensure(&mut self, rev: u64, sql: &str) {
        if self.rev == rev && self.len == sql.len() && !self.starts.is_empty() {
            return;
        }
        self.starts.clear();
        self.starts.push(0);
        let bytes = sql.as_bytes();
        let mut line_start = 0usize;
        let mut max_est = 0usize;
        let mut has_truncated = false;
        for (i, &b) in bytes.iter().enumerate() {
            if b == b'\n' {
                let line_bytes = i.saturating_sub(line_start);
                if line_bytes > VIEWER_MAX_LINE_CHARS {
                    has_truncated = true;
                    max_est = VIEWER_MAX_LINE_CHARS;
                } else if line_bytes > max_est {
                    max_est = line_bytes;
                }
                line_start = i + 1;
                self.starts.push(line_start);
            }
        }
        let tail_bytes = bytes.len().saturating_sub(line_start);
        if tail_bytes > VIEWER_MAX_LINE_CHARS {
            has_truncated = true;
            max_est = VIEWER_MAX_LINE_CHARS;
        } else if tail_bytes > max_est {
            max_est = tail_bytes;
        }
        self.rev = rev;
        self.len = sql.len();
        self.max_display_chars = max_est;
        self.has_truncated_lines = has_truncated;
    }

    fn line_count(&self) -> usize {
        self.starts.len().max(1)
    }

    fn line_byte_range(&self, sql: &str, line_idx: usize) -> Range<usize> {
        let Some(&start) = self.starts.get(line_idx) else {
            return sql.len()..sql.len();
        };
        let mut end = self
            .starts
            .get(line_idx + 1)
            .copied()
            .unwrap_or(sql.len())
            .min(sql.len());
        if end > start && sql.as_bytes()[end - 1] == b'\n' {
            end -= 1;
        }
        if end > start && sql.as_bytes()[end - 1] == b'\r' {
            end -= 1;
        }
        start..end
    }

    fn line_for_byte(&self, byte_offset: usize) -> usize {
        self.starts
            .partition_point(|&s| s <= byte_offset)
            .saturating_sub(1)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum AiApplyMode {
    InsertAtCursor,
    ReplaceSelection,
    ReplaceAll,
}

#[derive(Default)]
pub(super) struct InlineAiBar {
    pub open: bool,
    pub prompt: String,
    pub focus_prompt: bool,
    pub running: bool,
    pub streaming: String,
    pub preview_sql: Option<String>,
    pub error: Option<String>,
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
    context_selection: Option<CCursorRange>,
    context_menu_open: bool,
    large_readonly: bool,
    large_undoer_applied: bool,
    viewer_selected_line: Option<usize>,
    viewer_top_line: usize,
    viewer_scroll_to_line: Option<usize>,
    viewer_active_match: Option<usize>,
    line_index: LineIndex,
    galley_cache: GalleyCache,
    cursor_pos: CursorPosCache,
    pub find: FindBar,
    pub ai: InlineAiBar,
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
            context_selection: None,
            context_menu_open: false,
            large_readonly: false,
            large_undoer_applied: false,
            viewer_selected_line: None,
            viewer_top_line: 0,
            viewer_scroll_to_line: None,
            viewer_active_match: None,
            line_index: LineIndex::default(),
            galley_cache: GalleyCache::default(),
            cursor_pos: CursorPosCache::default(),
            find: FindBar::default(),
            ai: InlineAiBar::default(),
        }
    }
}

impl Assist {
    pub(super) fn for_sql(sql: &str) -> Self {
        Self {
            large_readonly: sql.len() >= LARGE_SCRIPT_THRESHOLD,
            ..Self::default()
        }
    }

    pub(super) fn is_large_readonly(&self) -> bool {
        self.large_readonly
    }

    pub(super) fn set_large_readonly(&mut self, enabled: bool) {
        if self.large_readonly == enabled {
            return;
        }
        self.large_readonly = enabled;
        self.feedback = None;
        self.menu = None;
        if enabled {
            // Release full-document Galley memory immediately when returning to viewer mode.
            self.galley_cache.clear();
            self.find.show_replace = false;
            self.ai.open = false;
        }
    }

    pub(super) fn sync_large_mode(&mut self, sql_len: usize) {
        self.set_large_readonly(sql_len >= LARGE_SCRIPT_THRESHOLD);
    }

    pub(super) fn viewer_selected_line_text<'a>(&mut self, sql: &'a str) -> Option<&'a str> {
        let line_idx = self.viewer_selected_line?;
        self.line_index.ensure(self.revision, sql);
        let range = self.line_index.line_byte_range(sql, line_idx);
        let slice = &sql[range];
        (!slice.trim().is_empty()).then_some(slice)
    }

    pub(super) fn viewer_selected_line_slice<'a>(&self, sql: &'a str) -> Option<&'a str> {
        let line_idx = self.viewer_selected_line?;
        if self.line_index.rev != self.revision || self.line_index.len != sql.len() {
            return None;
        }
        let range = self.line_index.line_byte_range(sql, line_idx);
        let slice = &sql[range];
        (!slice.trim().is_empty()).then_some(slice)
    }

    pub(super) fn changed(&mut self) {
        self.revision += 1;
        self.due = Instant::now() + Duration::from_millis(300);
        self.check = None;
        self.feedback = None;
        self.issue = 0;
        self.menu = None;
        self.cursor_pos.valid = false;
        self.viewer_active_match = None;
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
        let rev = self.revision;
        self.pending = Some(rx);
        let _ = syntax_worker().send(CheckJob {
            rev,
            sql: sql.to_owned(),
            reply: tx,
            ctx: ctx.clone(),
        });
    }
}

pub(super) const SECONDARY_TAB_MASK: u64 = 1u64 << 63;

pub(super) fn pane_editor_id(tab: u64, pane: super::EditorPane) -> u64 {
    match pane {
        super::EditorPane::Primary => tab & !SECONDARY_TAB_MASK,
        super::EditorPane::Secondary => tab | SECONDARY_TAB_MASK,
    }
}

fn real_tab(editor_tab: u64) -> u64 {
    editor_tab & !SECONDARY_TAB_MASK
}

pub(super) fn has_focus(ctx: &Context, editor_tab: u64) -> bool {
    ctx.memory(|m| m.has_focus(id(editor_tab)))
}

pub(super) fn with_secondary_pane<R>(query: &mut Query, f: impl FnOnce(&mut Query) -> R) -> R {
    let mut secondary_assist = query
        .secondary_assist
        .take()
        .unwrap_or_else(|| Box::new(Assist::default()));
    std::mem::swap(&mut query.sql, &mut query.secondary_sql);
    std::mem::swap(&mut query.assist, &mut secondary_assist);
    let was_dirty = query.dirty;
    let out = f(query);
    query.dirty = was_dirty;
    std::mem::swap(&mut query.sql, &mut query.secondary_sql);
    std::mem::swap(&mut query.assist, &mut secondary_assist);
    query.secondary_assist = Some(secondary_assist);
    out
}

pub(super) fn with_active_pane<R>(
    tab: u64,
    query: &mut Query,
    f: impl FnOnce(u64, &mut Query) -> R,
) -> R {
    if query.split_mode != super::EditorSplit::None
        && query.active_pane == super::EditorPane::Secondary
    {
        let sec_tab = pane_editor_id(tab, super::EditorPane::Secondary);
        with_secondary_pane(query, |q| f(sec_tab, q))
    } else {
        f(tab, query)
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

#[cfg(test)]
pub fn selection(ctx: &Context, tab: u64, sql: &str) -> String {
    sql[selected_bytes(ctx, tab, sql)].into()
}

pub fn active_sql(ctx: &Context, tab: u64, sql: &str, run_all: bool) -> String {
    if run_all {
        return sql.to_owned();
    }
    let range = cursor_range(ctx, tab);
    let chars = range.as_sorted_char_range();
    if !chars.is_empty() {
        let start = sql::byte_at_char(sql, chars.start);
        let end = sql::byte_at_char(sql, chars.end);
        return sql[start..end].to_owned();
    }
    let caret_byte = sql::byte_at_char(sql, range.primary.index);
    sql::statement_at(sql, caret_byte).map_or_else(|| sql.to_owned(), |r| sql[r].to_owned())
}

pub(super) fn selected_text(ctx: &Context, tab: u64, sql: &str) -> String {
    let chars = cursor_range(ctx, tab).as_sorted_char_range();
    if chars.is_empty() {
        return String::new();
    }
    let start = sql::byte_at_char(sql, chars.start);
    let end = sql::byte_at_char(sql, chars.end);
    sql[start..end].to_owned()
}

fn reject_readonly_edit(query: &mut Query) -> bool {
    if !query.assist.large_readonly {
        return false;
    }
    query.assist.feedback =
        Some(tr("Read-only large script viewer: switch to edit mode first.").to_owned());
    true
}

pub(super) fn open_inline_ai(query: &mut Query) {
    if reject_readonly_edit(query) {
        return;
    }
    query.assist.ai.open = true;
    query.assist.ai.focus_prompt = true;
    query.assist.ai.error = None;
    query.assist.menu = None;
}

pub(super) fn apply_ai_sql(
    ctx: &Context,
    tab: u64,
    query: &mut Query,
    sql: &str,
    mode: AiApplyMode,
) {
    if reject_readonly_edit(query) {
        return;
    }
    let clean = sql.trim();
    if clean.is_empty() {
        return;
    }
    let range = cursor_range(ctx, tab);
    let chars = range.as_sorted_char_range();
    match mode {
        AiApplyMode::ReplaceAll => {
            let mut next = clean.to_owned();
            if !next.ends_with('\n') {
                next.push('\n');
            }
            let full = 0..query.sql.len();
            replace(
                ctx,
                tab,
                query,
                full,
                &next,
                CCursorRange::one(CCursor::new(0)),
            );
        }
        AiApplyMode::ReplaceSelection if !chars.is_empty() => {
            let start_b = sql::byte_at_char(&query.sql, chars.start);
            let end_b = sql::byte_at_char(&query.sql, chars.end);
            let start_c = chars.start;
            let end_c = start_c + clean.chars().count();
            replace(
                ctx,
                tab,
                query,
                start_b..end_b,
                clean,
                CCursorRange::two(CCursor::new(start_c), CCursor::new(end_c)),
            );
        }
        AiApplyMode::InsertAtCursor | AiApplyMode::ReplaceSelection => {
            let caret_c = range.primary.index.min(query.sql.chars().count());
            let byte = sql::byte_at_char(&query.sql, caret_c);
            let need_leading_nl = byte > 0
                && !query.sql[..byte].ends_with('\n')
                && (clean.contains('\n') || !query.sql[..byte].trim_end().is_empty());
            let need_trailing_nl = byte < query.sql.len() && !query.sql[byte..].starts_with('\n');
            let mut insertion = String::new();
            if need_leading_nl {
                insertion.push('\n');
            }
            let sql_start_offset = insertion.chars().count();
            insertion.push_str(clean);
            let sql_end_offset = insertion.chars().count();
            if need_trailing_nl {
                insertion.push('\n');
            }
            let sel_start = caret_c + sql_start_offset;
            let sel_end = caret_c + sql_end_offset;
            replace(
                ctx,
                tab,
                query,
                byte..byte,
                &insertion,
                CCursorRange::two(CCursor::new(sel_start), CCursor::new(sel_end)),
            );
        }
    }
}

pub(super) fn open_find(ctx: &Context, tab: u64, query: &mut Query, replace: bool) {
    if !query.assist.large_readonly {
        let chars = cursor_range(ctx, tab).as_sorted_char_range();
        if !chars.is_empty() && chars.end - chars.start <= 120 {
            let selected = &query.sql[sql::byte_at_char(&query.sql, chars.start)
                ..sql::byte_at_char(&query.sql, chars.end)];
            if !selected.contains('\n') {
                query.assist.find.term = selected.to_owned();
            }
        }
    }
    query.assist.find.open = true;
    query.assist.find.show_replace = if query.assist.large_readonly {
        false
    } else {
        query.assist.find.show_replace || replace
    };
    query.assist.find.focus_find = true;
    query.assist.menu = None;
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

#[cfg(windows)]
fn read_clipboard_text() -> Option<String> {
    use core::ffi::c_void;
    const CF_UNICODETEXT: u32 = 13;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn OpenClipboard(hwnd_new_owner: *mut c_void) -> i32;
        fn CloseClipboard() -> i32;
        fn GetClipboardData(format: u32) -> *mut c_void;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalLock(hmem: *mut c_void) -> *const u16;
        fn GlobalUnlock(hmem: *mut c_void) -> i32;
    }
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return None;
        }
        let result = (|| {
            let handle = GetClipboardData(CF_UNICODETEXT);
            if handle.is_null() {
                return None;
            }
            let ptr = GlobalLock(handle);
            if ptr.is_null() {
                return None;
            }
            let mut len = 0usize;
            // Cap clipboard read to 4 MiB of UTF-16 units (~8 MiB) to protect UI responsiveness.
            while len < 4 * 1024 * 1024 && *ptr.add(len) != 0 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(ptr, len);
            let text = String::from_utf16_lossy(slice);
            GlobalUnlock(handle);
            Some(text.replace("\r\n", "\n").replace('\r', "\n"))
        })();
        CloseClipboard();
        result
    }
}

#[cfg(not(windows))]
fn read_clipboard_text() -> Option<String> {
    None
}

fn restore_cursor_range(ctx: &Context, tab: u64, range: CCursorRange) {
    let mut state = TextEdit::load_state(ctx, id(tab)).unwrap_or_default();
    state.cursor.set_char_range(Some(range));
    state.store(ctx, id(tab));
}

fn copy_selection(ctx: &Context, query: &Query, range: CCursorRange) -> bool {
    let chars = range.as_sorted_char_range();
    if chars.is_empty() {
        return false;
    }
    let start_b = sql::byte_at_char(&query.sql, chars.start);
    let end_b = sql::byte_at_char(&query.sql, chars.end);
    ctx.copy_text(query.sql[start_b..end_b].to_owned());
    true
}

fn cut_selection(ctx: &Context, tab: u64, query: &mut Query, range: CCursorRange) -> bool {
    if !copy_selection(ctx, query, range) {
        return false;
    }
    delete_selection(ctx, tab, query, range)
}

fn delete_selection(ctx: &Context, tab: u64, query: &mut Query, range: CCursorRange) -> bool {
    let chars = range.as_sorted_char_range();
    if chars.is_empty() {
        return false;
    }
    let start_b = sql::byte_at_char(&query.sql, chars.start);
    let end_b = sql::byte_at_char(&query.sql, chars.end);
    replace(
        ctx,
        tab,
        query,
        start_b..end_b,
        "",
        CCursorRange::one(CCursor::new(chars.start)),
    );
    true
}

fn paste_at_range(ctx: &Context, tab: u64, query: &mut Query, range: CCursorRange) -> bool {
    let Some(text) = read_clipboard_text() else {
        ctx.memory_mut(|mem| mem.request_focus(id(tab)));
        ctx.send_viewport_cmd(ViewportCommand::RequestPaste);
        return false;
    };
    let chars = range.as_sorted_char_range();
    let start_b = sql::byte_at_char(&query.sql, chars.start);
    let end_b = sql::byte_at_char(&query.sql, chars.end);
    let new_caret = chars.start + text.chars().count();
    replace(
        ctx,
        tab,
        query,
        start_b..end_b,
        &text,
        CCursorRange::one(CCursor::new(new_caret)),
    );
    true
}

#[derive(Clone, Copy)]
pub(super) enum Command {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
    Format,
    Complete,
    ToggleComment,
    Uppercase,
    Lowercase,
}

pub(super) fn command(
    ctx: &Context,
    tab: u64,
    query: &mut Query,
    command: Command,
    settings: &EditorSettings,
) {
    if query.assist.large_readonly {
        match command {
            Command::Copy => {
                if let Some(line) = query.assist.viewer_selected_line_text(&query.sql) {
                    ctx.copy_text(line.to_owned());
                }
            }
            Command::SelectAll => {}
            _ => {
                reject_readonly_edit(query);
            }
        }
        ctx.request_repaint();
        return;
    }
    ctx.memory_mut(|mem| mem.request_focus(id(tab)));
    ctx.request_repaint();
    query.assist.menu = None;
    let current_range = cursor_range(ctx, tab);
    match command {
        Command::Cut => {
            if !cut_selection(ctx, tab, query, current_range) {
                ctx.send_viewport_cmd(ViewportCommand::RequestCut);
            }
        }
        Command::Copy => {
            if !copy_selection(ctx, query, current_range) {
                ctx.send_viewport_cmd(ViewportCommand::RequestCopy);
            }
        }
        Command::Paste => {
            paste_at_range(ctx, tab, query, current_range);
        }
        Command::Format => format(ctx, tab, query, settings),
        Command::Complete => query.assist.request_menu = true,
        Command::ToggleComment => toggle_comment(ctx, tab, query),
        Command::Uppercase => transform_case(ctx, tab, query, true),
        Command::Lowercase => transform_case(ctx, tab, query, false),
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

fn line_span_bytes(sql: &str, start_byte: usize, end_byte: usize) -> Range<usize> {
    let line_start = sql[..start_byte].rfind('\n').map_or(0, |i| i + 1);
    let end_probe = if end_byte > start_byte && sql.as_bytes().get(end_byte - 1) == Some(&b'\n') {
        end_byte - 1
    } else {
        end_byte
    };
    let line_end = sql[end_probe..]
        .find('\n')
        .map_or(sql.len(), |i| end_probe + i);
    line_start..line_end
}

pub(super) fn toggle_comment(ctx: &Context, tab: u64, query: &mut Query) {
    if reject_readonly_edit(query) {
        return;
    }
    let chars = cursor_range(ctx, tab).as_sorted_char_range();
    let start_b = sql::byte_at_char(&query.sql, chars.start);
    let end_b = sql::byte_at_char(&query.sql, chars.end);
    let span = line_span_bytes(&query.sql, start_b, end_b);
    let slice = &query.sql[span.clone()];
    let lines: Vec<&str> = slice.split('\n').collect();
    let all_commented = lines.iter().filter(|l| !l.trim().is_empty()).all(|l| {
        let trimmed = l.trim_start();
        trimmed.starts_with("--") || trimmed.starts_with('#')
    });
    let updated: Vec<String> = lines
        .into_iter()
        .map(|line| {
            if line.trim().is_empty() {
                line.to_owned()
            } else if all_commented {
                let indent = line.len() - line.trim_start().len();
                let rest = &line[indent..];
                let stripped = rest
                    .strip_prefix("-- ")
                    .or_else(|| rest.strip_prefix("--"))
                    .or_else(|| rest.strip_prefix("# "))
                    .or_else(|| rest.strip_prefix('#'))
                    .unwrap_or(rest);
                format!("{}{stripped}", &line[..indent])
            } else {
                format!("-- {line}")
            }
        })
        .collect();
    let replacement = updated.join("\n");
    let start_char = query.sql[..span.start].chars().count();
    let end_char = start_char + replacement.chars().count();
    let new_cursor = if chars.is_empty() {
        CCursorRange::one(CCursor::new(end_char))
    } else {
        CCursorRange::two(CCursor::new(start_char), CCursor::new(end_char))
    };
    replace(ctx, tab, query, span, &replacement, new_cursor);
}

fn indent_selection(ctx: &Context, tab: u64, query: &mut Query, outdent: bool, tab_size: u8) {
    let width = usize::from(tab_size.clamp(2, 8));
    let pad = " ".repeat(width);
    let chars = cursor_range(ctx, tab).as_sorted_char_range();
    let start_b = sql::byte_at_char(&query.sql, chars.start);
    let end_b = sql::byte_at_char(&query.sql, chars.end);
    if !outdent && (chars.is_empty() || !query.sql[start_b..end_b].contains('\n')) {
        let pos = chars.start + width;
        replace(
            ctx,
            tab,
            query,
            start_b..end_b,
            &pad,
            CCursorRange::one(CCursor::new(pos)),
        );
        return;
    }
    let span = line_span_bytes(&query.sql, start_b, end_b);
    let updated: Vec<String> = query.sql[span.clone()]
        .split('\n')
        .map(|line| {
            if outdent {
                if let Some(rest) = line.strip_prefix(&pad) {
                    rest.to_owned()
                } else if let Some(rest) = line.strip_prefix('\t') {
                    rest.to_owned()
                } else {
                    let spaces = line.bytes().take(width).take_while(|&b| b == b' ').count();
                    line[spaces..].to_owned()
                }
            } else {
                format!("{pad}{line}")
            }
        })
        .collect();
    let replacement = updated.join("\n");
    if replacement == query.sql[span.clone()] {
        return;
    }
    let start_char = query.sql[..span.start].chars().count();
    let end_char = start_char + replacement.chars().count();
    let new_cursor = if chars.is_empty() {
        CCursorRange::one(CCursor::new(end_char))
    } else {
        CCursorRange::two(CCursor::new(start_char), CCursor::new(end_char))
    };
    replace(ctx, tab, query, span, &replacement, new_cursor);
}

fn auto_indent_enter(ctx: &Context, tab: u64, query: &mut Query) {
    let chars = cursor_range(ctx, tab).as_sorted_char_range();
    let start_b = sql::byte_at_char(&query.sql, chars.start);
    let end_b = sql::byte_at_char(&query.sql, chars.end);
    let line_start = query.sql[..start_b].rfind('\n').map_or(0, |i| i + 1);
    let indent: String = query.sql[line_start..start_b]
        .chars()
        .take_while(|&c| c == ' ' || c == '\t')
        .collect();
    let insert = format!("\n{indent}");
    let new_pos = chars.start + insert.chars().count();
    replace(
        ctx,
        tab,
        query,
        start_b..end_b,
        &insert,
        CCursorRange::one(CCursor::new(new_pos)),
    );
}

fn find_all_matches(sql: &str, term: &str, match_case: bool) -> Vec<Range<usize>> {
    if term.is_empty() {
        return Vec::new();
    }
    let mut matches = Vec::new();
    // Fast exact path when case-sensitive or when the term has no cased characters (e.g. CJK/symbols).
    let has_cased = term.chars().any(|c| c.is_lowercase() || c.is_uppercase());
    if match_case || !has_cased {
        let mut offset = 0;
        while let Some(pos) = sql[offset..].find(term) {
            let start = offset + pos;
            let end = start + term.len();
            matches.push(start..end);
            offset = end;
        }
        return matches;
    }
    if term.is_ascii() {
        let needle = term.as_bytes();
        let hay = sql.as_bytes();
        if needle.is_empty() || needle.len() > hay.len() {
            return matches;
        }
        let first_lo = needle[0].to_ascii_lowercase();
        let first_hi = needle[0].to_ascii_uppercase();
        let limit = hay.len() - needle.len();
        let mut i = 0;
        while i <= limit {
            let b = hay[i];
            if (b == first_lo || b == first_hi)
                && hay[i..i + needle.len()].eq_ignore_ascii_case(needle)
            {
                matches.push(i..i + needle.len());
                i += needle.len();
            } else {
                i += 1;
            }
        }
        return matches;
    }
    let needle: Vec<char> = term.chars().flat_map(char::to_lowercase).collect();
    if needle.is_empty() {
        return matches;
    }
    let mut lowered = Vec::with_capacity(sql.len());
    for (byte_idx, ch) in sql.char_indices() {
        let end = byte_idx + ch.len_utf8();
        for lc in ch.to_lowercase() {
            lowered.push((byte_idx, end, lc));
        }
    }
    let mut i = 0;
    while i + needle.len() <= lowered.len() {
        let ok = needle
            .iter()
            .enumerate()
            .all(|(k, &target)| lowered[i + k].2 == target);
        if ok {
            let start = lowered[i].0;
            let end = lowered[i + needle.len() - 1].1;
            matches.push(start..end);
            i += needle.len();
        } else {
            i += 1;
        }
    }
    matches
}

fn find_step(ctx: &Context, tab: u64, query: &mut Query, forward: bool) -> bool {
    let rev = query.assist.revision;
    let matches = query.assist.find.matches_arc(rev, &query.sql);
    if matches.is_empty() {
        return false;
    }
    let chars = cursor_range(ctx, tab).as_sorted_char_range();
    let start_b = sql::byte_at_char(&query.sql, chars.start);
    let end_b = sql::byte_at_char(&query.sql, chars.end);
    let target = if forward {
        let pos = matches.partition_point(|r| r.start < end_b);
        matches.get(pos).or_else(|| matches.first())
    } else {
        let pos = matches.partition_point(|r| r.end <= start_b);
        if pos > 0 {
            matches.get(pos - 1)
        } else {
            matches.last()
        }
    };
    let Some(range) = target.cloned() else {
        return false;
    };
    let c_start = query.sql[..range.start].chars().count();
    let c_end = c_start + query.sql[range.start..range.end].chars().count();
    select_range(ctx, tab, query, c_start..c_end);
    true
}

fn find_step_viewer(query: &mut Query, forward: bool) -> bool {
    let rev = query.assist.revision;
    let matches = query.assist.find.matches_arc(rev, &query.sql);
    if matches.is_empty() {
        query.assist.viewer_active_match = None;
        return false;
    }
    let next_idx = match query.assist.viewer_active_match {
        Some(idx) if idx < matches.len() => {
            if forward {
                (idx + 1) % matches.len()
            } else {
                (idx + matches.len() - 1) % matches.len()
            }
        }
        _ => {
            if forward {
                0
            } else {
                matches.len() - 1
            }
        }
    };
    query.assist.viewer_active_match = Some(next_idx);
    query.assist.line_index.ensure(rev, &query.sql);
    let line = query
        .assist
        .line_index
        .line_for_byte(matches[next_idx].start);
    query.assist.viewer_selected_line = Some(line);
    query.assist.viewer_scroll_to_line = Some(line);
    true
}

fn replace_current(ctx: &Context, tab: u64, query: &mut Query) {
    let matches = find_all_matches(
        &query.sql,
        &query.assist.find.term,
        query.assist.find.match_case,
    );
    if matches.is_empty() {
        return;
    }
    let chars = cursor_range(ctx, tab).as_sorted_char_range();
    let start_b = sql::byte_at_char(&query.sql, chars.start);
    let end_b = sql::byte_at_char(&query.sql, chars.end);
    let exact = matches
        .iter()
        .find(|r| r.start == start_b && r.end == end_b);
    if let Some(range) = exact.cloned() {
        let repl = query.assist.find.replacement.clone();
        let c_start = query.sql[..range.start].chars().count();
        let c_end = c_start + repl.chars().count();
        replace(
            ctx,
            tab,
            query,
            range,
            &repl,
            CCursorRange::two(CCursor::new(c_start), CCursor::new(c_end)),
        );
        find_step(ctx, tab, query, true);
    } else {
        find_step(ctx, tab, query, true);
    }
}

fn replace_all(ctx: &Context, tab: u64, query: &mut Query) {
    let matches = find_all_matches(
        &query.sql,
        &query.assist.find.term,
        query.assist.find.match_case,
    );
    if matches.is_empty() {
        return;
    }
    let repl = query.assist.find.replacement.clone();
    let mut out = String::with_capacity(query.sql.len());
    let mut last = 0;
    for r in matches {
        out.push_str(&query.sql[last..r.start]);
        out.push_str(&repl);
        last = r.end;
    }
    out.push_str(&query.sql[last..]);
    let full = 0..query.sql.len();
    replace(
        ctx,
        tab,
        query,
        full,
        &out,
        CCursorRange::one(CCursor::new(0)),
    );
}

pub(super) fn transform_case(ctx: &Context, tab: u64, query: &mut Query, uppercase: bool) {
    if reject_readonly_edit(query) {
        return;
    }
    let range = cursor_range(ctx, tab);
    let chars = range.as_sorted_char_range();
    let (byte_range, keep_selection) = if !chars.is_empty() {
        (
            sql::byte_at_char(&query.sql, chars.start)..sql::byte_at_char(&query.sql, chars.end),
            true,
        )
    } else {
        let caret_byte = sql::byte_at_char(&query.sql, range.primary.index);
        let is_word = |c: char| c.is_alphanumeric() || c == '_';
        let mut start = caret_byte;
        while start > 0 {
            let Some((idx, ch)) = query.sql[..start].char_indices().next_back() else {
                break;
            };
            if is_word(ch) {
                start = idx;
            } else {
                break;
            }
        }
        let mut end = caret_byte;
        while end < query.sql.len() {
            let Some(ch) = query.sql[end..].chars().next() else {
                break;
            };
            if is_word(ch) {
                end += ch.len_utf8();
            } else {
                break;
            }
        }
        if start < end {
            (start..end, false)
        } else if let Some(stmt) = sql::statement_at(&query.sql, caret_byte) {
            (stmt, false)
        } else {
            return;
        }
    };
    let original = &query.sql[byte_range.clone()];
    let converted = sql::transform_case_range(&query.sql, byte_range.clone(), uppercase);
    if converted == original {
        ctx.memory_mut(|m| m.request_focus(id(tab)));
        return;
    }
    let start_char = query.sql[..byte_range.start].chars().count();
    let end_char = start_char + converted.chars().count();
    let new_cursor = if keep_selection {
        CCursorRange::two(CCursor::new(start_char), CCursor::new(end_char))
    } else {
        CCursorRange::one(CCursor::new(
            range.primary.index.clamp(start_char, end_char),
        ))
    };
    replace(ctx, tab, query, byte_range, &converted, new_cursor);
}

pub(super) fn format(ctx: &Context, tab: u64, query: &mut Query, settings: &EditorSettings) {
    if reject_readonly_edit(query) {
        return;
    }
    let selection = cursor_range(ctx, tab);
    let range = selected_bytes(ctx, tab, &query.sql);
    let formatted = match sql::format_range_with_config(
        &query.sql,
        range.clone(),
        usize::from(settings.tab_size),
        &settings.format,
    ) {
        Ok(text) => text,
        Err(message) => {
            query.assist.feedback = Some(tr(message).to_owned());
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
    let followed_by_ident = query.sql[menu.range.end..]
        .chars()
        .next()
        .is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '$' | '`'));
    query.assist.request_menu = choice.insert.ends_with('.') && !followed_by_ident;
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
    if query.assist.large_readonly {
        ui.label(text(tr("Large script viewer"), 12.0, palette().warn))
            .on_hover_text(tr(
                "Virtualized read-only mode enabled for scripts >= 512 KiB to keep scrolling smooth.",
            ));
        return;
    }
    if query.sql.len() >= LARGE_SCRIPT_THRESHOLD {
        ui.label(text(tr("Large file mode"), 12.0, palette().warn))
            .on_hover_text(tr(
                "Large-file edit protections active: syntax highlighting, soft wrap, and syntax checking are paused, and undo history is capped.",
            ));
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
    let issue_msg = tr(&i.message);
    let label = msg!(
        "{} · Ln {}, Col {} · {}",
        "{} · 第 {} 行，第 {} 列 · {}",
        check.issues.len(),
        i.line,
        i.column,
        issue_msg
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
        let mut safe_byte = i.byte.min(query.sql.len());
        while safe_byte > 0 && !query.sql.is_char_boundary(safe_byte) {
            safe_byte -= 1;
        }
        let mut state = TextEdit::load_state(ui.ctx(), id(tab)).unwrap_or_default();
        state
            .cursor
            .set_char_range(Some(CCursorRange::one(CCursor::new(
                query.sql[..safe_byte].chars().count(),
            ))));
        state.store(ui.ctx(), id(tab));
        ui.memory_mut(|m| m.request_focus(id(tab)));
        query.assist.scroll_to_caret = true;
        query.assist.issue = (query.assist.issue + 1) % check.issues.len();
    }
}

#[allow(clippy::too_many_arguments)]
pub fn show(
    ui: &mut Ui,
    tab: u64,
    query: &mut Query,
    focus: bool,
    connection: Option<(&str, &Session)>,
    snippets: &[crate::snippets::SavedSnippet],
    actions: &mut Vec<Action>,
    settings: &EditorSettings,
) {
    let ctx = ui.ctx().clone();
    if query.sql.len() < LARGE_SCRIPT_THRESHOLD && query.assist.large_readonly {
        query.assist.set_large_readonly(false);
    }
    let is_large_readonly = query.assist.large_readonly;
    let is_large_edit = !is_large_readonly && query.sql.len() >= LARGE_SCRIPT_THRESHOLD;
    let focused = ctx.memory(|m| m.has_focus(id(tab)));
    if !is_large_readonly
        && let Some(composing) = ctx.input(|i| {
            i.events.iter().rev().find_map(|e| match e {
                Event::Ime(event) => {
                    Some(matches!(event, ImeEvent::Enabled | ImeEvent::Preedit(_)))
                }
                _ => None,
            })
        })
    {
        query.assist.composing = composing;
        query.assist.menu = None;
    }
    let key = |mods, key| ctx.input_mut(|i| i.consume_key(mods, key));
    if query.assist.find.open {
        let mut find_action = None;
        let bar = frame(palette().canvas, 10, 4).show(ui, |ui| {
            ui.horizontal(|ui| {
                if !is_large_readonly {
                    let arrow = if query.assist.find.show_replace {
                        Icon::Down
                    } else {
                        Icon::Chevron
                    };
                    if button(ui, Some(arrow), "", ButtonKind::Ghost)
                        .on_hover_text(tr("Toggle replace"))
                        .clicked()
                    {
                        query.assist.find.show_replace = !query.assist.find.show_replace;
                    }
                }
                let find_id = id(tab).with("inline-find");
                let input = ui.add(
                    TextEdit::singleline(&mut query.assist.find.term)
                        .id(find_id)
                        .hint_text(tr("Find…"))
                        .desired_width(190.0),
                );
                if std::mem::take(&mut query.assist.find.focus_find) {
                    input.request_focus();
                }
                let rev = query.assist.revision;
                let term_empty = query.assist.find.term.is_empty();
                let (match_count, current_idx) = if is_large_readonly {
                    let matches = query.assist.find.matches(rev, &query.sql);
                    if let Some(idx) = query.assist.viewer_active_match
                        && idx >= matches.len()
                    {
                        query.assist.viewer_active_match = None;
                    }
                    (
                        matches.len(),
                        query.assist.viewer_active_match.map(|i| i + 1),
                    )
                } else {
                    let chars = cursor_range(&ctx, tab).as_sorted_char_range();
                    let cur_start = sql::byte_at_char(&query.sql, chars.start);
                    let cur_end = sql::byte_at_char(&query.sql, chars.end);
                    let matches = query.assist.find.matches(rev, &query.sql);
                    let idx = matches
                        .binary_search_by_key(&cur_start, |r| r.start)
                        .ok()
                        .filter(|&i| matches[i].end == cur_end)
                        .map(|i| i + 1);
                    (matches.len(), idx)
                };
                let count_text = if term_empty {
                    String::new()
                } else if match_count == 0 {
                    tr("No matches").to_owned()
                } else if let Some(idx) = current_idx {
                    format!("{idx} / {match_count}")
                } else {
                    format!("{match_count}")
                };
                if !count_text.is_empty() {
                    ui.label(text(
                        count_text,
                        11.5,
                        if match_count == 0 {
                            palette().error
                        } else {
                            palette().muted
                        },
                    ));
                }
                let case_btn = pill(
                    ui,
                    "Aa",
                    if query.assist.find.match_case {
                        palette().selection
                    } else {
                        palette().surface
                    },
                    if query.assist.find.match_case {
                        palette().accent
                    } else {
                        palette().muted
                    },
                )
                .on_hover_text(tr("Match case"));
                if case_btn.clicked() {
                    query.assist.find.match_case = !query.assist.find.match_case;
                    query.assist.viewer_active_match = None;
                }
                if button(ui, None, tr("Prev"), ButtonKind::Ghost)
                    .on_hover_text("Shift+Enter")
                    .clicked()
                {
                    find_action = Some(1);
                }
                if button(ui, None, tr("Next"), ButtonKind::Ghost)
                    .on_hover_text("Enter")
                    .clicked()
                {
                    find_action = Some(2);
                }
                if input.has_focus() || input.lost_focus() {
                    if ui.input(|i| i.key_pressed(Key::Escape)) {
                        find_action = Some(5);
                    } else if ui.input(|i| i.key_pressed(Key::Enter)) {
                        let shift = ui.input(|i| i.modifiers.shift);
                        find_action = Some(if shift { 1 } else { 2 });
                        input.request_focus();
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, Some(Icon::Close), "", ButtonKind::Ghost)
                        .on_hover_text(tr("Close"))
                        .clicked()
                    {
                        find_action = Some(5);
                    }
                });
            });
            if !is_large_readonly && query.assist.find.show_replace {
                ui.add_space(3.0);
                ui.horizontal(|ui| {
                    ui.add_space(ICON_BUTTON_WIDTH + 6.0);
                    let repl_input = ui.add(
                        TextEdit::singleline(&mut query.assist.find.replacement)
                            .id(id(tab).with("inline-replace"))
                            .hint_text(tr("Replace with…"))
                            .desired_width(190.0),
                    );
                    if repl_input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        find_action = Some(3);
                        repl_input.request_focus();
                    }
                    if button(ui, None, tr("Replace"), ButtonKind::Outline).clicked() {
                        find_action = Some(3);
                    }
                    if button(ui, None, tr("Replace all"), ButtonKind::Outline).clicked() {
                        find_action = Some(4);
                    }
                });
            }
        });
        ui.painter().hline(
            bar.response.rect.x_range(),
            bar.response.rect.bottom() - 0.5,
            Stroke::new(1.0_f32, palette().border),
        );
        match find_action {
            Some(1) => {
                if is_large_readonly {
                    find_step_viewer(query, false);
                } else {
                    find_step(&ctx, tab, query, false);
                }
            }
            Some(2) => {
                if is_large_readonly {
                    find_step_viewer(query, true);
                } else {
                    find_step(&ctx, tab, query, true);
                }
            }
            Some(3) if !is_large_readonly => {
                replace_current(&ctx, tab, query);
            }
            Some(4) if !is_large_readonly => {
                replace_all(&ctx, tab, query);
            }
            Some(5) => {
                query.assist.find.open = false;
                ctx.memory_mut(|m| m.request_focus(id(tab)));
            }
            _ => {}
        }
    }

    if is_large_readonly {
        large_readonly_view(ui, tab, query, focus, actions, settings);
        return;
    }

    if is_large_edit {
        if !query.assist.large_undoer_applied {
            let mut st = TextEdit::load_state(&ctx, id(tab)).unwrap_or_default();
            st.set_undoer(egui::util::undoer::Undoer::with_settings(
                egui::util::undoer::Settings {
                    max_undos: LARGE_FILE_MAX_UNDOS,
                    stable_time: 2.0,
                    auto_save_interval: 60.0,
                },
            ));
            st.store(&ctx, id(tab));
            query.assist.large_undoer_applied = true;
        }
        let mut back_to_viewer = false;
        let bar = frame(palette().canvas, 10, 5).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                icon(ui, Icon::Shield, 14.0, palette().warn);
                ui.label(
                    text(
                        msg!(
                            "Large file edit mode · {} (highlighting, soft wrap and syntax check paused; max {} undo steps)",
                            "大文件编辑模式 · {}（已暂停高亮、自动换行和语法检查，撤销上限 {} 步）",
                            format_byte_size(query.sql.len()),
                            LARGE_FILE_MAX_UNDOS,
                        ),
                        11.5,
                        palette().muted,
                    ),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, None, tr("Read-only viewer"), ButtonKind::Outline)
                        .on_hover_text(tr(
                            "Switch back to the virtualized read-only viewer for smoother scrolling",
                        ))
                        .clicked()
                    {
                        back_to_viewer = true;
                    }
                    if button(
                        ui,
                        Some(Icon::Play),
                        tr("Run large SQL script"),
                        ButtonKind::Ghost,
                    )
                    .on_hover_text(tr(
                        "Stream this SQL script directly to MySQL using the Large Script Runner",
                    ))
                    .clicked()
                    {
                        actions.push(Action::StreamRunTabScript(real_tab(tab)));
                    }
                });
            });
        });
        ui.painter().hline(
            bar.response.rect.x_range(),
            bar.response.rect.bottom() - 0.5,
            Stroke::new(1.0_f32, palette().border),
        );
        if back_to_viewer {
            query.assist.set_large_readonly(true);
            ctx.request_repaint();
            return;
        }
    } else if query.assist.large_undoer_applied {
        let mut st = TextEdit::load_state(&ctx, id(tab)).unwrap_or_default();
        st.clear_undoer();
        st.store(&ctx, id(tab));
        query.assist.large_undoer_applied = false;
    }

    if query.assist.ai.open {
        let mut close_ai = false;
        let mut submit_prompt: Option<String> = None;
        let has_selection = !cursor_range(&ctx, tab).as_sorted_char_range().is_empty();
        let bar = frame(palette().canvas, 10, 6).show(ui, |ui| {
            ui.horizontal(|ui| {
                icon(ui, Icon::Sparkles, 15.0, palette().accent);
                let input_id = id(tab).with("inline-ai-prompt");
                let input_w = (ui.available_width() - 205.0).max(150.0);
                let input = ui.add_enabled(
                    !query.assist.ai.running,
                    TextEdit::singleline(&mut query.assist.ai.prompt)
                        .id(input_id)
                        .hint_text(tr(
                            "Describe the SQL you want to generate (Enter to run, Esc to close)…",
                        ))
                        .desired_width(input_w),
                );
                if std::mem::take(&mut query.assist.ai.focus_prompt) {
                    input.request_focus();
                }
                if (input.has_focus() || input.lost_focus())
                    && ui.input(|i| i.key_pressed(Key::Escape))
                {
                    close_ai = true;
                }
                if (input.has_focus() || input.lost_focus())
                    && ui.input(|i| i.key_pressed(Key::Enter))
                    && !query.assist.ai.running
                    && !query.assist.ai.prompt.trim().is_empty()
                {
                    submit_prompt = Some(query.assist.ai.prompt.trim().to_owned());
                }
                if query.assist.ai.running {
                    ui.spinner();
                    if button(ui, Some(Icon::Stop), tr("Stop"), ButtonKind::Outline).clicked() {
                        actions.push(Action::AiCancel);
                    }
                } else {
                    let can_send = !query.assist.ai.prompt.trim().is_empty();
                    if ui
                        .add_enabled_ui(can_send, |ui| {
                            button(
                                ui,
                                Some(Icon::Sparkles),
                                tr("Generate"),
                                ButtonKind::Primary,
                            )
                        })
                        .inner
                        .clicked()
                    {
                        submit_prompt = Some(query.assist.ai.prompt.trim().to_owned());
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, Some(Icon::Close), "", ButtonKind::Ghost)
                        .on_hover_text(tr("Close"))
                        .clicked()
                    {
                        close_ai = true;
                    }
                    if button(ui, Some(Icon::Sliders), "", ButtonKind::Ghost)
                        .on_hover_text(tr("AI settings"))
                        .clicked()
                    {
                        actions.push(Action::OpenAiSettings);
                    }
                });
            });

            if let Some(err) = &query.assist.ai.error {
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(text(err, 12.0, palette().error));
                    if button(ui, None, tr("AI settings"), ButtonKind::Ghost).clicked() {
                        actions.push(Action::OpenAiSettings);
                    }
                });
            }

            let preview_text = if query.assist.ai.running && !query.assist.ai.streaming.is_empty() {
                Some((query.assist.ai.streaming.clone(), false))
            } else {
                query
                    .assist
                    .ai
                    .preview_sql
                    .as_ref()
                    .map(|sql| (sql.clone(), true))
            };
            if let Some((sql, ready)) = preview_text {
                ui.add_space(5.0);
                frame(palette().surface, 8, 6)
                    .corner_radius(6)
                    .stroke(Stroke::new(1.0_f32, palette().border))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ScrollArea::vertical()
                            .id_salt(("inline-ai-preview", tab))
                            .max_height(130.0)
                            .show(ui, |ui| {
                                ui.add(
                                    Label::new(
                                        RichText::new(&sql)
                                            .font(results_font_id(ui.ctx(), 12.0))
                                            .color(palette().ink),
                                    )
                                    .selectable(true)
                                    .wrap(),
                                );
                            });
                        if ready {
                            ui.add_space(5.0);
                            ui.horizontal_wrapped(|ui| {
                                if button(ui, None, tr("Insert at cursor"), ButtonKind::Primary)
                                    .clicked()
                                {
                                    actions.push(Action::AiApplySql {
                                        tab: real_tab(tab),
                                        sql: sql.clone(),
                                        mode: AiApplyMode::InsertAtCursor,
                                        close_inline: true,
                                    });
                                }
                                if has_selection
                                    && button(
                                        ui,
                                        None,
                                        tr("Replace selection"),
                                        ButtonKind::Outline,
                                    )
                                    .clicked()
                                {
                                    actions.push(Action::AiApplySql {
                                        tab: real_tab(tab),
                                        sql: sql.clone(),
                                        mode: AiApplyMode::ReplaceSelection,
                                        close_inline: true,
                                    });
                                }
                                if button(ui, None, tr("Overwrite tab"), ButtonKind::Outline)
                                    .clicked()
                                {
                                    actions.push(Action::AiApplySql {
                                        tab: real_tab(tab),
                                        sql: sql.clone(),
                                        mode: AiApplyMode::ReplaceAll,
                                        close_inline: true,
                                    });
                                }
                                if button(ui, Some(Icon::Copy), tr("Copy"), ButtonKind::Ghost)
                                    .clicked()
                                {
                                    ctx.copy_text(sql.clone());
                                }
                            });
                        }
                    });
            }
        });
        ui.painter().hline(
            bar.response.rect.x_range(),
            bar.response.rect.bottom() - 0.5,
            Stroke::new(1.0_f32, palette().border),
        );
        if let Some(prompt) = submit_prompt {
            actions.push(Action::AiInlineGenerate {
                tab: real_tab(tab),
                prompt,
            });
        }
        if close_ai {
            if query.assist.ai.running {
                actions.push(Action::AiCancel);
            }
            query.assist.ai.open = false;
            ctx.memory_mut(|m| m.request_focus(id(tab)));
        }
    }

    let manual = std::mem::take(&mut query.assist.request_menu)
        || (focused && !query.assist.composing && key(Modifiers::CTRL, Key::Space));
    if focused && !query.assist.composing {
        if key(Modifiers::CTRL | Modifiers::SHIFT, Key::F) {
            format(&ctx, tab, query, settings);
        } else if key(Modifiers::CTRL | Modifiers::SHIFT, Key::U) {
            transform_case(&ctx, tab, query, true);
        } else if key(Modifiers::CTRL | Modifiers::SHIFT, Key::L) {
            transform_case(&ctx, tab, query, false);
        } else if key(Modifiers::CTRL, Key::Slash) {
            toggle_comment(&ctx, tab, query);
        } else if key(Modifiers::CTRL, Key::K) {
            open_inline_ai(query);
        }
    }
    let no_mod = |k| {
        ctx.input_mut(|i| {
            !i.modifiers.shift
                && !i.modifiers.ctrl
                && !i.modifiers.alt
                && !i.modifiers.command
                && i.consume_key(Modifiers::NONE, k)
        })
    };
    let mut moved = false;
    let menu_active = query.assist.menu.is_some();
    if let Some(menu) = &mut query.assist.menu
        && focused
    {
        if no_mod(Key::Escape) {
            query.assist.menu = None;
        } else if !menu.choices.is_empty() {
            if no_mod(Key::ArrowDown) {
                menu.selection = (menu.selection + 1) % menu.choices.len();
                moved = true;
            } else if no_mod(Key::ArrowUp) {
                menu.selection = (menu.selection + menu.choices.len() - 1) % menu.choices.len();
                moved = true;
            } else if no_mod(Key::Tab) || no_mod(Key::Enter) {
                let index = menu.selection;
                accept(&ctx, tab, query, index);
            }
        }
    } else if focused && !query.assist.composing && !menu_active {
        if key(Modifiers::SHIFT, Key::Tab) {
            indent_selection(&ctx, tab, query, true, settings.tab_size);
        } else if no_mod(Key::Tab) {
            indent_selection(&ctx, tab, query, false, settings.tab_size);
        } else if no_mod(Key::Enter) {
            auto_indent_enter(&ctx, tab, query);
        } else if query.assist.find.open && no_mod(Key::Escape) {
            query.assist.find.open = false;
        }
    }
    let scroll = std::mem::take(&mut query.assist.scroll_to_caret);
    let rev = query.assist.revision;
    let find_highlights: Arc<Vec<Range<usize>>> =
        if query.assist.find.open && !query.assist.find.term.is_empty() {
            query.assist.find.matches_arc(rev, &query.sql)
        } else {
            Arc::new(Vec::new())
        };
    let find_query = (query.assist.find.open && !query.assist.find.term.is_empty()).then_some((
        query.assist.find.term.as_str(),
        query.assist.find.match_case,
    ));
    let typed_char = if settings.auto_close_pairs && focused && !query.assist.composing {
        ctx.input(|i| {
            let mut texts = i.events.iter().filter_map(|e| match e {
                Event::Text(s) => Some(s.as_str()),
                _ => None,
            });
            let first = texts.next()?;
            if texts.next().is_some() {
                return None;
            }
            let mut chars = first.chars();
            let ch = chars.next()?;
            chars.next().is_none().then_some(ch)
        })
    } else {
        None
    };
    let pre_range = TextEdit::load_state(&ctx, id(tab)).and_then(|s| s.cursor.char_range());
    let secondary_pressed = ctx.input(|i| i.pointer.button_pressed(PointerButton::Secondary));
    let preserved_selection = if !focused && query.assist.context_menu_open {
        query.assist.context_selection
    } else if !focused && query.assist.find.open {
        TextEdit::load_state(&ctx, id(tab)).and_then(|s| s.cursor.char_range())
    } else {
        None
    };
    let out = {
        let check = query
            .assist
            .check
            .as_ref()
            .filter(|_| settings.syntax_check);
        code_view(
            ui,
            id(tab),
            &mut query.sql,
            check,
            Some(&mut query.assist.galley_cache),
            &find_highlights,
            find_query,
            preserved_selection,
            focus,
            scroll,
            is_large_edit,
            settings,
        )
    };
    let active_schema = query
        .schema
        .as_deref()
        .or_else(|| connection.and_then(|(_, s)| s.default_schema.as_deref()));
    if handle_ctrl_click(ui, &ctx, tab, &out, &query.sql, active_schema, actions) {
        query.assist.menu = None;
        return;
    }
    let changed = out.response.changed();
    // Preserve active text selection on right-click (egui's TextEdit clears/hides selection on focus loss/secondary click).
    if (secondary_pressed || out.response.secondary_clicked())
        && out
            .response
            .hover_pos()
            .or_else(|| out.response.interact_pointer_pos())
            .is_some_and(|p| out.response.rect.contains(p))
    {
        let chosen = pre_range
            .filter(|r| !r.is_empty())
            .or_else(|| out.state.cursor.char_range())
            .or(pre_range);
        if let Some(range) = chosen {
            query.assist.context_selection = Some(range);
            if out.state.cursor.char_range() != Some(range) {
                restore_cursor_range(&ctx, tab, range);
            }
        }
    } else if out.response.has_focus()
        && let Some(range) = out.state.cursor.char_range()
    {
        query.assist.context_selection = Some(range);
    }
    let mut menu_rendered = false;
    let menu_range = query
        .assist
        .context_selection
        .or_else(|| out.state.cursor.char_range())
        .unwrap_or_default();
    let has_selection = !menu_range.is_empty();
    let has_sql = !query.sql.is_empty();
    context_menu(&out.response, |ui| {
        menu_rendered = true;
        if ui
            .add_enabled(has_selection, Button::new(tr("Cut  ·  Ctrl+X")))
            .clicked()
        {
            ui.close();
            cut_selection(&ctx, tab, query, menu_range);
        }
        if ui
            .add_enabled(has_selection, Button::new(tr("Copy  ·  Ctrl+C")))
            .clicked()
        {
            ui.close();
            copy_selection(&ctx, query, menu_range);
            restore_cursor_range(&ctx, tab, menu_range);
            out.response.request_focus();
        }
        if ui.button(tr("Paste  ·  Ctrl+V")).clicked() {
            ui.close();
            paste_at_range(&ctx, tab, query, menu_range);
        }
        if ui
            .add_enabled(has_selection, Button::new(tr("Delete")))
            .clicked()
        {
            ui.close();
            delete_selection(&ctx, tab, query, menu_range);
        }
        if ui
            .add_enabled(has_sql, Button::new(tr("Select all  ·  Ctrl+A")))
            .clicked()
        {
            ui.close();
            select_range(&ctx, tab, query, 0..query.sql.chars().count());
        }
        ui.separator();
        if ui.button(tr("Undo  ·  Ctrl+Z")).clicked() {
            ui.close();
            command(&ctx, tab, query, Command::Undo, settings);
        }
        if ui.button(tr("Redo  ·  Ctrl+Y")).clicked() {
            ui.close();
            command(&ctx, tab, query, Command::Redo, settings);
        }
        ui.separator();
        let run_label = if has_selection {
            tr("Run selected SQL  ·  Ctrl+Enter")
        } else {
            tr("Run current statement  ·  Ctrl+Enter")
        };
        if ui.button(run_label).clicked() {
            ui.close();
            restore_cursor_range(&ctx, tab, menu_range);
            actions.push(Action::Run);
        }
        if ui.button(tr("EXPLAIN statement  ·  Ctrl+E")).clicked() {
            ui.close();
            restore_cursor_range(&ctx, tab, menu_range);
            actions.push(Action::Explain);
        }
        if ui.button(tr("Visual EXPLAIN (JSON)")).clicked() {
            ui.close();
            restore_cursor_range(&ctx, tab, menu_range);
            actions.push(Action::VisualExplain {
                tab: real_tab(tab),
                analyze: false,
            });
        }
        if ui.button(tr("Ask AI  ·  Ctrl+K")).clicked() {
            ui.close();
            restore_cursor_range(&ctx, tab, menu_range);
            open_inline_ai(query);
        }
        if ui
            .add_enabled(has_sql, Button::new(tr("Save as snippet…")))
            .clicked()
        {
            ui.close();
            restore_cursor_range(&ctx, tab, menu_range);
            let snippet_sql = if has_selection {
                let chars = menu_range.as_sorted_char_range();
                let s = sql::byte_at_char(&query.sql, chars.start);
                let e = sql::byte_at_char(&query.sql, chars.end);
                query.sql[s..e].to_owned()
            } else {
                active_sql(&ctx, tab, &query.sql, false)
            };
            actions.push(Action::SaveSelectionAsSnippet(snippet_sql));
        }
        ui.separator();
        if ui.button(tr("Complete SQL  ·  Ctrl+Space")).clicked() {
            restore_cursor_range(&ctx, tab, menu_range);
            query.assist.request_menu = true;
            ui.close();
            out.response.request_focus();
        }
        if ui.button(tr("Format SQL  ·  Ctrl+Shift+F")).clicked() {
            ui.close();
            restore_cursor_range(&ctx, tab, menu_range);
            format(&ctx, tab, query, settings);
        }
        if ui
            .button(tr("Convert to UPPERCASE  ·  Ctrl+Shift+U"))
            .clicked()
        {
            ui.close();
            restore_cursor_range(&ctx, tab, menu_range);
            transform_case(&ctx, tab, query, true);
        }
        if ui
            .button(tr("Convert to lowercase  ·  Ctrl+Shift+L"))
            .clicked()
        {
            ui.close();
            restore_cursor_range(&ctx, tab, menu_range);
            transform_case(&ctx, tab, query, false);
        }
        if ui.button(tr("Toggle comment  ·  Ctrl+/")).clicked() {
            ui.close();
            restore_cursor_range(&ctx, tab, menu_range);
            toggle_comment(&ctx, tab, query);
        }
    });
    query.assist.context_menu_open = menu_rendered;
    if changed {
        if let Some(ch) = typed_char
            && let Some(range) = out.state.cursor.char_range().filter(|r| r.is_empty())
        {
            let byte = sql::byte_at_char(&query.sql, range.primary.index);
            let prev_ok = query.sql[..byte].ends_with(ch);
            let next_char = query.sql[byte..].chars().next();
            let line_start = query.sql[..byte].rfind('\n').map_or(0, |i| i + 1);
            let line_end = query.sql[byte..]
                .find('\n')
                .map_or(query.sql.len(), |i| byte + i);

            // Overtype/skip an existing closing delimiter when typing the matching closer.
            let should_skip_closer = prev_ok
                && next_char == Some(ch)
                && match ch {
                    ')' => {
                        let line = &query.sql[line_start..line_end];
                        let opens = line.chars().filter(|&c| c == '(').count();
                        let closes = line.chars().filter(|&c| c == ')').count();
                        closes > opens
                    }
                    '\'' | '"' | '`' => {
                        let before_count = query.sql[line_start..byte]
                            .chars()
                            .filter(|&c| c == ch)
                            .count();
                        let total_count = query.sql[line_start..line_end]
                            .chars()
                            .filter(|&c| c == ch)
                            .count();
                        before_count >= 2 && before_count % 2 == 0 && total_count % 2 == 1
                    }
                    _ => false,
                };

            if should_skip_closer {
                query.sql.remove(byte);
                out.state.clone().store(&ctx, id(tab));
            } else if let Some(close) = match ch {
                '(' => Some(')'),
                '\'' => Some('\''),
                '"' => Some('"'),
                '`' => Some('`'),
                _ => None,
            } {
                let next_ok = next_char.is_none_or(|c| {
                    c.is_whitespace() || matches!(c, ',' | ')' | ';' | '.' | '\n' | '\r')
                });
                let quote_balance_ok = if ch == close {
                    query.sql[line_start..byte]
                        .chars()
                        .filter(|&c| c == ch)
                        .count()
                        % 2
                        == 1
                } else {
                    true
                };
                if prev_ok && next_ok && quote_balance_ok {
                    query.sql.insert(byte, close);
                    out.state.clone().store(&ctx, id(tab));
                }
            }
        }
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
    let min_chars = usize::from(settings.completion_min_chars.clamp(1, 4));
    if !manual
        && !was_open
        && context.prefix.chars().count() < min_chars
        && context.qualifier.is_none()
    {
        query.assist.menu = None;
        return;
    }
    let completion_options = CompletionOptions {
        uppercase_keywords: settings.completion_uppercase_keywords,
        quote_identifiers: settings.completion_quote_identifiers,
        auto_parens: settings.completion_auto_parens,
    };
    let mut found = suggestions::complete(
        &context,
        connection.map(|(_, s)| s),
        query.schema.as_deref(),
        completion_options,
    );
    if context.qualifier.is_none() && !snippets.is_empty() {
        let prefix_lower = context.prefix.to_ascii_lowercase();
        for snip in snippets.iter().filter(|s| s.is_snippet) {
            if prefix_lower.is_empty()
                || snip.title.to_ascii_lowercase().contains(&prefix_lower)
                || snip
                    .tags
                    .iter()
                    .any(|t| t.to_ascii_lowercase().contains(&prefix_lower))
            {
                found.items.push(Choice {
                    label: snip.title.clone(),
                    kind: crate::sql::completion::ChoiceKind::Snippet,
                    insert: snip.sql.clone(),
                    back: 0,
                });
            }
        }
    }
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
    let popup_width = 290.0_f32;
    let height = (found.items.len().clamp(1, 7) as f32 * 26.0 + 28.0).min(236.0);
    let anchor_x = caret_rect.left().clamp(
        screen.left() + 4.0,
        (screen.right() - popup_width - 8.0).max(screen.left() + 4.0),
    );
    let anchor_y = if caret_rect.bottom() + height > screen.bottom() {
        (caret_rect.top() - height).max(screen.top() + 4.0)
    } else {
        caret_rect.bottom() + 3.0
    };
    let anchor = pos2(anchor_x, anchor_y);
    let mut clicked = None;
    let area = Area::new(id(tab).with("suggestions"))
        .order(Order::Foreground)
        .movable(false)
        .fixed_pos(anchor)
        .show(&ctx, |ui| {
            Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(popup_width);
                ScrollArea::vertical().max_height(192.0).show(ui, |ui| {
                    for (i, choice) in found.items.iter().enumerate() {
                        let (row_rect, row) = ui
                            .allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
                        if ui.is_rect_visible(row_rect) {
                            let painter = ui.painter_at(row_rect);
                            if i == selected {
                                painter.rect_filled(row_rect, 4, palette().selection);
                            } else if row.hovered() {
                                painter.rect_filled(row_rect, 4, palette().soft);
                            }
                            let tag_rect = Rect::from_min_size(
                                pos2(row_rect.left() + 4.0, row_rect.center().y - 8.0),
                                vec2(30.0, 16.0),
                            );
                            painter.rect_filled(tag_rect, 3, palette().soft);
                            painter.text(
                                tag_rect.center(),
                                Align2::CENTER_CENTER,
                                choice.kind.tag(),
                                FontId::monospace(9.5),
                                palette().accent,
                            );
                            let kind_label = tr(choice.kind.label());
                            let kind_galley = painter.layout_no_wrap(
                                kind_label.to_owned(),
                                FontId::proportional(11.0),
                                palette().muted,
                            );
                            let kind_x = row_rect.right() - kind_galley.size().x - 6.0;
                            let name_clip = Rect::from_min_max(
                                pos2(tag_rect.right() + 6.0, row_rect.top()),
                                pos2(
                                    (kind_x - 6.0).max(tag_rect.right() + 6.0),
                                    row_rect.bottom(),
                                ),
                            );
                            painter
                                .with_clip_rect(name_clip.intersect(ui.clip_rect()))
                                .text(
                                    pos2(tag_rect.right() + 6.0, row_rect.center().y),
                                    Align2::LEFT_CENTER,
                                    &choice.label,
                                    FontId::monospace(12.5),
                                    palette().ink,
                                );
                            painter.galley(
                                pos2(kind_x, row_rect.center().y - kind_galley.size().y * 0.5),
                                kind_galley,
                                palette().muted,
                            );
                        }
                        if moved && i == selected {
                            row.scroll_to_me(None);
                        }
                        if row.on_hover_cursor(CursorIcon::PointingHand).clicked() {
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

fn definition_editor_id(tab: u64) -> Id {
    Id::new(("definition", tab))
}

pub(super) fn open_definition_find(ctx: &Context, tab: u64, sql: &str, find: &mut FindBar) {
    let editor_id = definition_editor_id(tab);
    let chars = TextEdit::load_state(ctx, editor_id)
        .and_then(|s| s.cursor.char_range())
        .unwrap_or_default()
        .as_sorted_char_range();
    if !chars.is_empty() && chars.end - chars.start <= 120 {
        let selected = &sql[sql::byte_at_char(sql, chars.start)..sql::byte_at_char(sql, chars.end)];
        if !selected.contains('\n') {
            find.term = selected.to_owned();
        }
    }
    find.open = true;
    find.show_replace = false;
    find.focus_find = true;
}

fn find_step_readonly(
    ctx: &Context,
    editor_id: Id,
    sql: &str,
    find: &mut FindBar,
    scroll_to_caret: &mut bool,
    forward: bool,
) -> bool {
    let matches = find.matches(0, sql);
    if matches.is_empty() {
        return false;
    }
    let chars = TextEdit::load_state(ctx, editor_id)
        .and_then(|s| s.cursor.char_range())
        .unwrap_or_default()
        .as_sorted_char_range();
    let start_b = sql::byte_at_char(sql, chars.start);
    let end_b = sql::byte_at_char(sql, chars.end);
    let target = if forward {
        matches
            .iter()
            .find(|r| r.start >= end_b)
            .or_else(|| matches.first())
    } else {
        matches
            .iter()
            .rfind(|r| r.end <= start_b)
            .or_else(|| matches.last())
    };
    let Some(range) = target.cloned() else {
        return false;
    };
    let c_start = sql[..range.start].chars().count();
    let c_end = sql[..range.end].chars().count();
    let mut state = TextEdit::load_state(ctx, editor_id).unwrap_or_default();
    state.cursor.set_char_range(Some(CCursorRange::two(
        CCursor::new(c_start),
        CCursor::new(c_end),
    )));
    state.store(ctx, editor_id);
    *scroll_to_caret = true;
    ctx.request_repaint();
    true
}

#[allow(clippy::too_many_arguments)]
pub(super) fn show_definition(
    ui: &mut Ui,
    tab: u64,
    mut sql: &str,
    default_schema: Option<&str>,
    find: &mut FindBar,
    scroll_to_caret: &mut bool,
    actions: &mut Vec<Action>,
    settings: &EditorSettings,
) {
    let ctx = ui.ctx().clone();
    let editor_id = definition_editor_id(tab);
    if find.open {
        let mut find_action = None;
        let bar = frame(palette().canvas, 10, 4).show(ui, |ui| {
            ui.horizontal(|ui| {
                let find_id = editor_id.with("inline-find");
                let input = ui.add(
                    TextEdit::singleline(&mut find.term)
                        .id(find_id)
                        .hint_text(tr("Find…"))
                        .desired_width(190.0),
                );
                if std::mem::take(&mut find.focus_find) {
                    input.request_focus();
                }
                let term_empty = find.term.is_empty();
                let chars = TextEdit::load_state(&ctx, editor_id)
                    .and_then(|s| s.cursor.char_range())
                    .unwrap_or_default()
                    .as_sorted_char_range();
                let cur_start = sql::byte_at_char(sql, chars.start);
                let cur_end = sql::byte_at_char(sql, chars.end);
                let (match_count, current_idx) = {
                    let matches = find.matches(0, sql);
                    let idx = matches
                        .iter()
                        .position(|r| r.start == cur_start && r.end == cur_end)
                        .map(|i| i + 1);
                    (matches.len(), idx)
                };
                let count_text = if term_empty {
                    String::new()
                } else if match_count == 0 {
                    tr("No matches").to_owned()
                } else if let Some(idx) = current_idx {
                    format!("{idx} / {match_count}")
                } else {
                    format!("{match_count}")
                };
                if !count_text.is_empty() {
                    ui.label(text(
                        count_text,
                        11.5,
                        if match_count == 0 {
                            palette().error
                        } else {
                            palette().muted
                        },
                    ));
                }
                let case_btn = pill(
                    ui,
                    "Aa",
                    if find.match_case {
                        palette().selection
                    } else {
                        palette().surface
                    },
                    if find.match_case {
                        palette().accent
                    } else {
                        palette().muted
                    },
                )
                .on_hover_text(tr("Match case"));
                if case_btn.clicked() {
                    find.match_case = !find.match_case;
                }
                if button(ui, None, tr("Prev"), ButtonKind::Ghost)
                    .on_hover_text("Shift+Enter")
                    .clicked()
                {
                    find_action = Some(1);
                }
                if button(ui, None, tr("Next"), ButtonKind::Ghost)
                    .on_hover_text("Enter")
                    .clicked()
                {
                    find_action = Some(2);
                }
                if input.has_focus() || input.lost_focus() {
                    if ui.input(|i| i.key_pressed(Key::Escape)) {
                        find_action = Some(5);
                    } else if ui.input(|i| i.key_pressed(Key::Enter)) {
                        let shift = ui.input(|i| i.modifiers.shift);
                        find_action = Some(if shift { 1 } else { 2 });
                        input.request_focus();
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, Some(Icon::Close), "", ButtonKind::Ghost)
                        .on_hover_text(tr("Close"))
                        .clicked()
                    {
                        find_action = Some(5);
                    }
                });
            });
        });
        ui.painter().hline(
            bar.response.rect.x_range(),
            bar.response.rect.bottom() - 0.5,
            Stroke::new(1.0_f32, palette().border),
        );
        match find_action {
            Some(1) => {
                find_step_readonly(&ctx, editor_id, sql, find, scroll_to_caret, false);
            }
            Some(2) => {
                find_step_readonly(&ctx, editor_id, sql, find, scroll_to_caret, true);
            }
            Some(5) => {
                find.open = false;
                ctx.memory_mut(|m| m.request_focus(editor_id));
            }
            _ => {}
        }
    }
    if find.open
        && ctx.memory(|m| m.focused() == Some(editor_id))
        && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
    {
        find.open = false;
    }
    let find_highlights: Arc<Vec<Range<usize>>> = if find.open && !find.term.is_empty() {
        find.matches_arc(0, sql)
    } else {
        Arc::new(Vec::new())
    };
    let find_query =
        (find.open && !find.term.is_empty()).then_some((find.term.as_str(), find.match_case));
    let preserved_selection = if find.open && ctx.memory(|m| m.focused() != Some(editor_id)) {
        TextEdit::load_state(&ctx, editor_id).and_then(|s| s.cursor.char_range())
    } else {
        None
    };
    let scroll = std::mem::take(scroll_to_caret);
    let force_no_wrap = sql.len() >= LARGE_SCRIPT_THRESHOLD;
    let out = code_view(
        ui,
        editor_id,
        &mut sql,
        None,
        None,
        &find_highlights,
        find_query,
        preserved_selection,
        false,
        scroll,
        force_no_wrap,
        settings,
    );
    handle_ctrl_click(ui, &ctx, tab, &out, sql, default_schema, actions);
}

fn handle_ctrl_click(
    ui: &Ui,
    ctx: &Context,
    tab: u64,
    out: &egui::text_edit::TextEditOutput,
    sql: &str,
    default_schema: Option<&str>,
    actions: &mut Vec<Action>,
) -> bool {
    if sql.len() > sql::INTERACTIVE_LIMIT
        || !ctx.input(|i| i.modifiers.ctrl)
        || !(out.response.hovered() || out.response.clicked_by(PointerButton::Primary))
    {
        return false;
    }
    let pointer = out
        .response
        .interact_pointer_pos()
        .or_else(|| out.response.hover_pos());
    let Some(pointer) = pointer else {
        return false;
    };
    let Some((mut object, span)) = definition_span_at(out, sql, pointer) else {
        return false;
    };
    if object.schema.is_none()
        && let Some(schema) = default_schema
    {
        object.schema = Some(schema.to_owned());
        object.fallback_all_schemas = true;
    }
    let start_c = sql[..span.start].chars().count();
    let end_c = sql[..span.end].chars().count();
    let a = out
        .galley
        .pos_from_cursor(CCursor::new(start_c))
        .translate(out.galley_pos.to_vec2());
    let b = out
        .galley
        .pos_from_cursor(CCursor::new(end_c))
        .translate(out.galley_pos.to_vec2());
    if (a.top() - b.top()).abs() < 1.0 {
        let painter = ui.painter_at(out.text_clip_rect);
        painter.hline(
            a.left()..=b.left().max(a.left() + 4.0),
            a.bottom() - 1.0,
            Stroke::new(1.25_f32, palette().accent),
        );
    }
    ctx.set_cursor_icon(CursorIcon::PointingHand);
    if out.response.clicked_by(PointerButton::Primary) {
        actions.push(Action::LookupDefinition(real_tab(tab), object));
        return true;
    }
    false
}

fn definition_span_at(
    out: &egui::text_edit::TextEditOutput,
    sql: &str,
    pointer: Pos2,
) -> Option<(crate::db::ObjectLookup, Range<usize>)> {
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
    sql::navigation::object_span_at(sql, sql::byte_at_char(sql, index))
}

fn format_byte_size(bytes: usize) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.2} MiB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

fn truncate_viewer_line(line: &str, max_chars: usize) -> (&str, Option<usize>) {
    if line.len() <= max_chars {
        return (line, None);
    }
    let mut byte_end = line.len();
    for (count, (idx, _)) in line.char_indices().enumerate() {
        if count == max_chars {
            byte_end = idx;
            break;
        }
    }
    if byte_end < line.len() {
        (&line[..byte_end], Some(line.len() - byte_end))
    } else {
        (line, None)
    }
}

fn large_readonly_view(
    ui: &mut Ui,
    tab: u64,
    query: &mut Query,
    focus: bool,
    actions: &mut Vec<Action>,
    settings: &EditorSettings,
) {
    let ctx = ui.ctx().clone();
    let editor_id = id(tab);
    let rev = query.assist.revision;
    query.assist.line_index.ensure(rev, &query.sql);
    let total_lines = query.assist.line_index.line_count();
    let can_edit = query.sql.len() <= SQL_FILE_LIMIT as usize;

    let mut switch_to_edit = false;
    let banner = frame(palette().warn_bg, 10, 6).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            icon(ui, Icon::Shield, 15.0, palette().warn);
            ui.label(
                text(
                    msg!(
                        "Large script read-only viewer · {} · {} lines (auto-enabled at >= 512 KiB)",
                        "大脚本只读预览 · {} · {} 行（>= 512 KiB 自动启用，避免编辑器卡顿）",
                        format_byte_size(query.sql.len()),
                        total_lines,
                    ),
                    12.0,
                    palette().ink,
                )
                .strong(),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let edit_btn = ui
                    .add_enabled_ui(can_edit, |ui| {
                        button(ui, None, tr("Switch to edit mode"), ButtonKind::Outline)
                    })
                    .inner
                    .on_hover_text(if can_edit {
                        tr("Open in editable mode (syntax highlighting and soft wrap will stay paused)")
                    } else {
                        tr("Scripts larger than 4 MiB are read-only here; use the Large Script Runner to execute them.")
                    });
                if edit_btn.clicked() {
                    switch_to_edit = true;
                }
                if button(
                    ui,
                    Some(Icon::Play),
                    tr("Run large SQL script"),
                    ButtonKind::Primary,
                )
                .on_hover_text(tr(
                    "Stream this SQL script directly to MySQL without loading full editor state",
                ))
                .clicked()
                {
                    actions.push(Action::StreamRunTabScript(real_tab(tab)));
                }
            });
        });
    });
    ui.painter().hline(
        banner.response.rect.x_range(),
        banner.response.rect.bottom() - 0.5,
        Stroke::new(1.0_f32, palette().border),
    );
    if switch_to_edit {
        query.assist.set_large_readonly(false);
        ctx.memory_mut(|m| m.request_focus(editor_id));
        ctx.request_repaint();
        return;
    }

    let font = editor_font_id(&ctx, f32::from(settings.font_size));
    let row_height = ui.fonts_mut(|fonts| fonts.row_height(&font)).max(16.0);
    let char_width = ui
        .fonts_mut(|fonts| fonts.glyph_width(&font, '0'))
        .max(f32::from(settings.font_size) * 0.6);
    let digits = total_lines.to_string().len();
    let gutter_width = if settings.line_numbers {
        (digits as f32 * 8.0 + 24.0).max(51.0)
    } else {
        0.0
    };
    let scroll_rect = ui.available_rect_before_wrap();
    let viewport_size = scroll_rect.size();
    let extra_cols = if query.assist.line_index.has_truncated_lines {
        32
    } else {
        8
    };
    let content_width = (gutter_width
        + 30.0
        + (query.assist.line_index.max_display_chars + extra_cols) as f32 * char_width)
        .max(viewport_size.x.max(120.0));
    let total_height = (total_lines as f32 * row_height + TOP * 2.0).max(viewport_size.y);

    let find_matches: Arc<Vec<Range<usize>>> =
        if query.assist.find.open && !query.assist.find.term.is_empty() {
            query.assist.find.matches_arc(rev, &query.sql)
        } else {
            Arc::new(Vec::new())
        };
    let active_match_range = query
        .assist
        .viewer_active_match
        .and_then(|idx| find_matches.get(idx))
        .cloned();

    // Handle keyboard navigation when the viewer canvas has focus.
    let viewer_focused = ctx.memory(|m| m.has_focus(editor_id));
    if viewer_focused {
        let page_lines = ((viewport_size.y / row_height).floor() as usize)
            .saturating_sub(2)
            .max(1);
        let move_sel = |query: &mut Query, next: usize| {
            let clamped = next.min(total_lines.saturating_sub(1));
            query.assist.viewer_selected_line = Some(clamped);
            query.assist.viewer_scroll_to_line = Some(clamped);
        };
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowDown)) {
            let cur = query
                .assist
                .viewer_selected_line
                .unwrap_or(query.assist.viewer_top_line);
            move_sel(query, cur.saturating_add(1));
        } else if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowUp)) {
            let cur = query
                .assist
                .viewer_selected_line
                .unwrap_or(query.assist.viewer_top_line);
            move_sel(query, cur.saturating_sub(1));
        } else if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::PageDown)) {
            let cur = query
                .assist
                .viewer_selected_line
                .unwrap_or(query.assist.viewer_top_line);
            move_sel(query, cur.saturating_add(page_lines));
        } else if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::PageUp)) {
            let cur = query
                .assist
                .viewer_selected_line
                .unwrap_or(query.assist.viewer_top_line);
            move_sel(query, cur.saturating_sub(page_lines));
        } else if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::C)) {
            if let Some(line_text) = query.assist.viewer_selected_line_text(&query.sql) {
                ctx.copy_text(line_text.to_owned());
            }
        } else if query.assist.find.open
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            query.assist.find.open = false;
        }
    }

    let mut scroll = ScrollArea::both()
        .id_salt(editor_id.with("large_scroll"))
        .auto_shrink([false, false])
        .animated(false);
    if let Some(target_line) = query.assist.viewer_scroll_to_line.take() {
        let target_y = (target_line as f32 * row_height + TOP - viewport_size.y * 0.35).max(0.0);
        scroll = scroll.vertical_scroll_offset(target_y);
    }

    let pal = palette();
    let hl_fill = Color32::from_rgba_unmultiplied(pal.warn.r(), pal.warn.g(), pal.warn.b(), 65);
    let active_hl_fill =
        Color32::from_rgba_unmultiplied(pal.warn.r(), pal.warn.g(), pal.warn.b(), 145);
    let active_line_tint = if pal.dark {
        Color32::from_white_alpha(14)
    } else {
        Color32::from_black_alpha(10)
    };
    let mut menu_edit_clicked = false;
    let mut menu_find_clicked = false;

    scroll.show_viewport(ui, |ui, viewport| {
        let (canvas_rect, _) =
            ui.allocate_exact_size(vec2(content_width, total_height), Sense::hover());
        let clip_rect = ui.clip_rect();
        let hit_rect = canvas_rect.intersect(clip_rect);
        let response = ui.interact(hit_rect, editor_id, Sense::click());
        if focus {
            response.request_focus();
        }
        if response.clicked() || response.secondary_clicked() {
            response.request_focus();
            if let Some(pos) = response.interact_pointer_pos() {
                let rel_y = (pos.y - canvas_rect.top() - TOP).max(0.0);
                let clicked_line =
                    ((rel_y / row_height).floor() as usize).min(total_lines.saturating_sub(1));
                query.assist.viewer_selected_line = Some(clicked_line);
            }
        }

        let first_line =
            (((viewport.min.y - TOP) / row_height).floor().max(0.0) as usize).min(total_lines);
        let last_line =
            ((((viewport.max.y - TOP) / row_height).ceil().max(0.0) as usize) + 1).min(total_lines);
        query.assist.viewer_top_line = first_line;

        let code_clip = Rect::from_min_max(
            pos2(
                (canvas_rect.left() + viewport.min.x + gutter_width).max(clip_rect.left()),
                clip_rect.top(),
            ),
            clip_rect.max,
        );
        let code_painter = ui.painter_at(code_clip);
        let text_x = canvas_rect.left() + gutter_width + 15.0;

        for line_idx in first_line..last_line {
            let y = canvas_rect.top() + TOP + line_idx as f32 * row_height;
            if query.assist.viewer_selected_line == Some(line_idx) {
                let band = Rect::from_min_max(
                    pos2(code_clip.left(), y),
                    pos2(code_clip.right(), y + row_height),
                );
                code_painter.rect_filled(band, 0.0, active_line_tint);
            }
            let byte_range = query
                .assist
                .line_index
                .line_byte_range(&query.sql, line_idx);
            let raw_line = &query.sql[byte_range.clone()];
            if raw_line.is_empty() {
                continue;
            }
            let (visible_slice, truncated_bytes) =
                truncate_viewer_line(raw_line, VIEWER_MAX_LINE_CHARS);
            let visible_end_byte = byte_range.start + visible_slice.len();

            let mut job = egui::text::LayoutJob::default();
            let base_fmt = egui::TextFormat {
                font_id: font.clone(),
                color: pal.ink,
                valign: Align::Center,
                ..Default::default()
            };
            if find_matches.is_empty() {
                job.append(visible_slice, 0.0, base_fmt.clone());
            } else {
                let first_m = find_matches.partition_point(|m| m.end <= byte_range.start);
                let mut cursor_b = byte_range.start;
                for m in &find_matches[first_m..] {
                    if m.start >= visible_end_byte {
                        break;
                    }
                    let seg_start = m.start.max(cursor_b);
                    let seg_end = m.end.min(visible_end_byte);
                    if seg_start > cursor_b {
                        job.append(&query.sql[cursor_b..seg_start], 0.0, base_fmt.clone());
                    }
                    if seg_end > seg_start {
                        let is_active = active_match_range.as_ref() == Some(m);
                        let mut hl_fmt = base_fmt.clone();
                        hl_fmt.background = if is_active { active_hl_fill } else { hl_fill };
                        job.append(&query.sql[seg_start..seg_end], 0.0, hl_fmt);
                    }
                    cursor_b = seg_end.max(cursor_b);
                }
                if cursor_b < visible_end_byte {
                    job.append(
                        &query.sql[cursor_b..visible_end_byte],
                        0.0,
                        base_fmt.clone(),
                    );
                }
            }
            if let Some(rem) = truncated_bytes {
                let mut hint_fmt = base_fmt;
                hint_fmt.color = pal.muted;
                job.append(
                    &msg!(
                        "  … (+{} omitted in viewer)",
                        "  …（预览已省略后续 {}）",
                        format_byte_size(rem)
                    ),
                    0.0,
                    hint_fmt,
                );
            }
            let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
            code_painter.galley(pos2(text_x, y), galley, pal.ink);
        }

        if settings.line_numbers {
            let gutter_x = canvas_rect.left() + viewport.min.x;
            let gutter = Rect::from_min_max(
                pos2(gutter_x, clip_rect.top()),
                pos2(gutter_x + gutter_width, clip_rect.bottom()),
            );
            let gp = ui.painter_at(gutter);
            gp.rect_filled(gutter, 0.0, pal.canvas);
            gp.vline(
                gutter.right() - 0.5,
                gutter.y_range(),
                Stroke::new(1.0_f32, pal.border),
            );
            for line_idx in first_line..last_line {
                let y = canvas_rect.top() + TOP + line_idx as f32 * row_height + row_height * 0.5;
                let is_sel = query.assist.viewer_selected_line == Some(line_idx);
                gp.text(
                    pos2(gutter.right() - 12.0, y),
                    Align2::RIGHT_CENTER,
                    (line_idx + 1).to_string(),
                    FontId::monospace(12.0),
                    if is_sel { pal.accent } else { pal.muted },
                );
            }
        }

        let selected_line = query.assist.viewer_selected_line;
        context_menu(&response, |ui| {
            if let Some(line_idx) = selected_line
                && ui.button(tr("Copy line  ·  Ctrl+C")).clicked()
            {
                let range = query
                    .assist
                    .line_index
                    .line_byte_range(&query.sql, line_idx);
                ctx.copy_text(query.sql[range].to_owned());
                ui.close();
            }
            if ui.button(tr("Find  ·  Ctrl+F")).clicked() {
                menu_find_clicked = true;
                ui.close();
            }
            ui.separator();
            if ui.button(tr("Run large SQL script")).clicked() {
                actions.push(Action::StreamRunTabScript(real_tab(tab)));
                ui.close();
            }
            if ui
                .add_enabled(can_edit, Button::new(tr("Switch to edit mode")))
                .clicked()
            {
                menu_edit_clicked = true;
                ui.close();
            }
        });
    });

    if menu_find_clicked {
        open_find(&ctx, tab, query, false);
    }
    if menu_edit_clicked && can_edit {
        query.assist.set_large_readonly(false);
        ctx.memory_mut(|m| m.request_focus(editor_id));
        ctx.request_repaint();
    }

    if !find_matches.is_empty()
        && total_height > scroll_rect.height() + 4.0
        && scroll_rect.height() > 24.0
    {
        let tick_color =
            Color32::from_rgba_unmultiplied(pal.warn.r(), pal.warn.g(), pal.warn.b(), 205);
        let ruler = ui.painter_at(scroll_rect);
        let track_top = scroll_rect.top() + 4.0;
        let track_h = (scroll_rect.height() - 8.0).max(1.0);
        let step = (find_matches.len() / MAX_OVERVIEW_TICKS).max(1);
        let mut last_y: Option<f32> = None;
        for m in find_matches.iter().step_by(step) {
            let line = query.assist.line_index.line_for_byte(m.start);
            let ratio = (line as f32 + 0.5) / total_lines as f32;
            let y = track_top + ratio.clamp(0.0, 1.0) * track_h;
            if last_y.is_some_and(|py| (y - py).abs() < 2.5) {
                continue;
            }
            last_y = Some(y);
            let tick = Rect::from_min_max(
                pos2(scroll_rect.right() - 6.0, y - 1.25),
                pos2(scroll_rect.right() - 1.0, y + 1.25),
            );
            ruler.rect_filled(tick, 1.0, tick_color);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn code_view(
    ui: &mut Ui,
    editor_id: Id,
    buffer: &mut dyn TextBuffer,
    check: Option<&Check>,
    mut galley_cache: Option<&mut GalleyCache>,
    find_matches: &[Range<usize>],
    find_query: Option<(&str, bool)>,
    preserved_selection: Option<CCursorRange>,
    focus: bool,
    scroll_to_caret: bool,
    force_no_wrap: bool,
    settings: &EditorSettings,
) -> egui::text_edit::TextEditOutput {
    let font = editor_font_id(ui.ctx(), f32::from(settings.font_size));
    let use_named = matches!(font.family, FontFamily::Name(_));
    let font_gen = font_generation(ui.ctx());
    let row_height = ui.fonts_mut(|fonts| fonts.row_height(&font));
    let scroll_rect = ui.available_rect_before_wrap();
    let viewport = scroll_rect.size();
    let effective_wrap = settings.wrap && !force_no_wrap;
    let gutter_width = if settings.line_numbers {
        let approx_lines = (buffer.as_str().len() / 48).max(1);
        if approx_lines >= 10_000 { 64.0 } else { 51.0 }
    } else {
        0.0
    };
    let code_width = (viewport.x - gutter_width - 30.0).max(72.0);
    let offsets: Vec<_> = check
        .iter()
        .flat_map(|c| c.issues.iter().map(|issue| issue.byte))
        .collect();
    let fallback_cache_key = editor_id.with("galley_cache");
    let (out, overview_ticks, content_height) = ScrollArea::both()
        .id_salt(editor_id.with("scroll"))
        .auto_shrink([false, false])
        .animated(false)
        .scroll_source(
            egui::scroll_area::ScrollSource::SCROLL_BAR
                | egui::scroll_area::ScrollSource::MOUSE_WHEEL,
        )
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.horizontal_top(|ui| {
                let gutter_pos = ui.cursor().min;
                if settings.line_numbers {
                    ui.allocate_exact_size(vec2(gutter_width, 0.0), Sense::hover());
                }
                let wrap_width = effective_wrap.then_some(code_width);
                let mut latest_row_lines: Option<Arc<Vec<usize>>> = None;
                let mut layouter = |ui: &Ui, buffer: &dyn TextBuffer, _width: f32| {
                    let text = buffer.as_str();
                    let (galley, row_lines) = if let Some(cache) = galley_cache.as_deref_mut() {
                        cache.get_or_layout(
                            ui,
                            text,
                            offsets.as_slice(),
                            settings.font_size,
                            settings.syntax_colors,
                            palette().dark,
                            use_named,
                            font_gen,
                            wrap_width,
                        )
                    } else {
                        let mut temp = GalleyCache {
                            entry: ui
                                .ctx()
                                .data(|d| d.get_temp::<CachedGalley>(fallback_cache_key)),
                        };
                        let res = temp.get_or_layout(
                            ui,
                            text,
                            offsets.as_slice(),
                            settings.font_size,
                            settings.syntax_colors,
                            palette().dark,
                            use_named,
                            font_gen,
                            wrap_width,
                        );
                        if let Some(entry) = temp.entry {
                            ui.ctx()
                                .data_mut(|d| d.insert_temp(fallback_cache_key, entry));
                        }
                        res
                    };
                    latest_row_lines = Some(row_lines);
                    galley
                };
                // Reserve a paint slot behind TextEdit so background highlights (active line,
                // find matches, and unfocused preserved selection) always render underneath glyphs.
                let bg_slot = ui.painter().add(Shape::Noop);
                let mut out = TextEdit::multiline(buffer)
                    .id(editor_id)
                    .font(font)
                    .code_editor()
                    .frame(false)
                    .margin(Margin::symmetric(15, TOP as i8))
                    .desired_rows(((viewport.y - TOP * 2.0) / row_height).floor().max(1.0) as usize)
                    .desired_width(code_width)
                    .layouter(&mut layouter)
                    .show(ui);

                // Subtle active-line indicator, matching parentheses, matching symbol occurrences,
                // preserved selection, and find match highlights.
                let text_painter = ui.painter_at(out.text_clip_rect);
                let visible_clip = text_painter.clip_rect();
                let mut bg_shapes: Vec<Shape> = Vec::new();
                let recomputed_matches;
                let active_matches: &[Range<usize>] = if out.response.changed() {
                    if let Some((term, match_case)) = find_query {
                        recomputed_matches = find_all_matches(buffer.as_str(), term, match_case);
                        &recomputed_matches
                    } else {
                        &[]
                    }
                } else {
                    find_matches
                };
                let mut overview_ticks: Vec<(f32, Color32)> = Vec::new();
                let sql_str = buffer.as_str();
                if let Some(cursor_r) = out.cursor_range {
                    if settings.highlight_active_line
                        && cursor_r.is_empty()
                        && out.response.has_focus()
                    {
                        let caret_box = out
                            .galley
                            .pos_from_cursor(cursor_r.primary)
                            .translate(out.galley_pos.to_vec2());
                        let line_band = Rect::from_min_max(
                            pos2(out.text_clip_rect.left(), caret_box.top()),
                            pos2(out.text_clip_rect.right(), caret_box.bottom()),
                        );
                        let tint = if palette().dark {
                            Color32::from_white_alpha(9)
                        } else {
                            Color32::from_black_alpha(7)
                        };
                        bg_shapes.push(Shape::rect_filled(line_band, 0.0, tint));
                    }
                    if settings.highlight_matching_brackets
                        && sql_str.len() <= sql::INTERACTIVE_LIMIT
                    {
                        let caret_byte = sql::byte_at_char(sql_str, cursor_r.primary.index);
                        if let Some((open_b, close_b)) = sql::matching_paren(sql_str, caret_byte) {
                            for b in [open_b, close_b] {
                                let ci = sql_str[..b].chars().count();
                                let a = out
                                    .galley
                                    .pos_from_cursor(CCursor::new(ci))
                                    .translate(out.galley_pos.to_vec2());
                                let b_rect = out
                                    .galley
                                    .pos_from_cursor(CCursor::new(ci + 1))
                                    .translate(out.galley_pos.to_vec2());
                                let paren_rect = Rect::from_min_max(
                                    pos2(a.left(), a.top()),
                                    pos2(b_rect.left().max(a.left() + 7.0), a.bottom()),
                                );
                                text_painter.rect_stroke(
                                    paren_rect,
                                    2,
                                    Stroke::new(1.0_f32, palette().accent),
                                    StrokeKind::Inside,
                                );
                            }
                        }
                    }
                }
                let occ_cursor = if out.response.has_focus() {
                    out.cursor_range
                } else if active_matches.is_empty() {
                    preserved_selection
                } else {
                    None
                };
                if settings.highlight_occurrences
                    && sql_str.len() <= sql::INTERACTIVE_LIMIT
                    && let Some(cursor_r) = occ_cursor
                {
                    let sorted = cursor_r.as_sorted_char_range();
                    let sel_start = sql::byte_at_char(sql_str, sorted.start);
                    let sel_end = sql::byte_at_char(sql_str, sorted.end);
                    let occurrences = ui.ctx().memory_mut(|m| {
                        m.caches
                            .cache::<egui::cache::FrameCache<Vec<Range<usize>>, OccurrenceMatcher>>(
                            )
                            .get((sql_str, sel_start, sel_end))
                    });
                    if !occurrences.is_empty() {
                        let accent = palette().accent;
                        let fill = Color32::from_rgba_unmultiplied(
                            accent.r(),
                            accent.g(),
                            accent.b(),
                            if palette().dark { 46 } else { 34 },
                        );
                        let stroke = Stroke::new(
                            1.0_f32,
                            Color32::from_rgba_unmultiplied(
                                accent.r(),
                                accent.g(),
                                accent.b(),
                                if palette().dark { 145 } else { 115 },
                            ),
                        );
                        let skip_sel = (sel_start < sel_end).then_some(sel_start..sel_end);
                        paint_byte_ranges(
                            &text_painter,
                            &out,
                            sql_str,
                            &occurrences,
                            skip_sel,
                            active_matches,
                            fill,
                            Some(stroke),
                        );
                        let tick_color = Color32::from_rgba_unmultiplied(
                            accent.r(),
                            accent.g(),
                            accent.b(),
                            if palette().dark { 200 } else { 180 },
                        );
                        collect_overview_ticks(
                            sql_str,
                            &occurrences,
                            tick_color,
                            &mut overview_ticks,
                        );
                    }
                }
                if !active_matches.is_empty() {
                    let hl_color = Color32::from_rgba_unmultiplied(
                        palette().warn.r(),
                        palette().warn.g(),
                        palette().warn.b(),
                        55,
                    );
                    for_each_byte_range_rect(
                        &out,
                        visible_clip,
                        sql_str,
                        active_matches,
                        None,
                        &[],
                        |r| bg_shapes.push(Shape::rect_filled(r, 2.0, hl_color)),
                    );
                    let tick_color = Color32::from_rgba_unmultiplied(
                        palette().warn.r(),
                        palette().warn.g(),
                        palette().warn.b(),
                        205,
                    );
                    collect_overview_ticks(
                        sql_str,
                        active_matches,
                        tick_color,
                        &mut overview_ticks,
                    );
                }
                if !out.response.has_focus()
                    && !out.galley.rows.is_empty()
                    && let Some(sel) = preserved_selection.filter(|r| !r.is_empty())
                {
                    let sorted = sel.as_sorted_char_range();
                    let min_c = out.galley.layout_from_cursor(CCursor::new(sorted.start));
                    let max_c = out.galley.layout_from_cursor(CCursor::new(sorted.end));
                    let sel_color = palette().selection;
                    let last_row = max_c.row.min(out.galley.rows.len() - 1);
                    for ri in min_c.row..=last_row {
                        let row = &out.galley.rows[ri];
                        let top = out.galley_pos.y + row.rect().top();
                        let bottom = out.galley_pos.y + row.rect().bottom();
                        if bottom < visible_clip.top() {
                            continue;
                        }
                        if top > visible_clip.bottom() {
                            break;
                        }
                        let left = if ri == min_c.row {
                            row.x_offset(min_c.column)
                        } else {
                            0.0
                        };
                        let right = if ri == max_c.row {
                            row.x_offset(max_c.column)
                        } else {
                            row.size.x.max(left + 6.0)
                        };
                        if right > left {
                            let r = Rect::from_min_max(
                                pos2(out.galley_pos.x + left, top),
                                pos2(out.galley_pos.x + right, bottom),
                            );
                            bg_shapes.push(Shape::rect_filled(r, 2.0, sel_color));
                        }
                    }
                }
                if !bg_shapes.is_empty() {
                    text_painter.set(bg_slot, Shape::Vec(bg_shapes));
                }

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
                    let mut line = latest_row_lines
                        .as_deref()
                        .and_then(|rl| rl.get(first).copied())
                        .unwrap_or_else(|| {
                            rows[..first]
                                .iter()
                                .filter(|row| row.ends_with_newline)
                                .count()
                                + 1
                        });
                    let mut first_in_line = first == 0 || rows[first - 1].ends_with_newline;
                    for row in &rows[first..] {
                        if row.pos.y + out.galley_pos.y > painter.clip_rect().bottom() {
                            break;
                        }
                        if first_in_line {
                            let y = row.rect().center().y + out.galley_pos.y;
                            if let Some(issue) =
                                check.and_then(|c| c.issues.iter().find(|issue| issue.line == line))
                            {
                                painter.circle_filled(
                                    pos2(gutter.left() + 9.0, y),
                                    3.2,
                                    palette().error,
                                );
                                let hit_rect = Rect::from_min_max(
                                    pos2(gutter.left(), row.rect().top() + out.galley_pos.y),
                                    pos2(gutter.right(), row.rect().bottom() + out.galley_pos.y),
                                );
                                ui.interact(
                                    hit_rect,
                                    editor_id.with(("issue", line)),
                                    Sense::hover(),
                                )
                                .on_hover_text(tr(&issue.message));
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
                if scroll_to_caret
                    && let Some(cursor) = out.cursor_range.or_else(|| out.state.cursor.char_range())
                {
                    ui.scroll_to_rect(
                        out.galley
                            .pos_from_cursor(cursor.primary)
                            .translate(out.galley_pos.to_vec2()),
                        None,
                    );
                }
                // ScrollArea ignores mouse-wheel events whenever any widget is dragged; forward
                // wheel and viewport-edge scroll while primary-button selecting text.
                let select_key = editor_id.with("drag_select");
                let primary_down = ui.input(|i| i.pointer.primary_down());
                let primary_pressed = ui.input(|i| i.pointer.primary_pressed());
                let active_drag = ui.ctx().is_being_dragged(out.response.id);
                let (mut selecting, mut wheel_scrolled) = if !primary_down {
                    (false, false)
                } else {
                    ui.ctx()
                        .data(|d| d.get_temp::<(bool, bool)>(select_key))
                        .unwrap_or((false, false))
                };
                if primary_pressed && out.response.hovered() {
                    selecting = true;
                    wheel_scrolled = false;
                }
                if active_drag && primary_down {
                    selecting = true;
                }
                if selecting && primary_down {
                    let wheel = ui.input(|i| i.smooth_scroll_delta);
                    if wheel != Vec2::ZERO {
                        ui.ctx().input_mut(|i| i.smooth_scroll_delta = Vec2::ZERO);
                        ui.scroll_with_delta_animation(wheel, egui::style::ScrollAnimation::none());
                        wheel_scrolled = true;
                        ui.ctx().request_repaint();
                    } else if active_drag
                        && let Some(pos) = ui.input(|i| i.pointer.latest_pos())
                        && scroll_rect.is_positive()
                    {
                        let clamped = scroll_rect.shrink(4.0).clamp(pos);
                        let edge = (clamped - pos).clamp(vec2(-18.0, -18.0), vec2(18.0, 18.0));
                        if edge != Vec2::ZERO {
                            ui.scroll_with_delta_animation(
                                edge,
                                egui::style::ScrollAnimation::none(),
                            );
                            ui.ctx().request_repaint_after(Duration::from_millis(16));
                        }
                    }
                    if wheel_scrolled
                        && !active_drag
                        && let Some(pos) = ui.input(|i| i.pointer.latest_pos())
                        && let Some(mut range) = out.state.cursor.char_range()
                    {
                        let target = out.galley.cursor_from_pos(pos - out.galley_pos);
                        if range.primary != target {
                            range.primary = target;
                            out.state.cursor.set_char_range(Some(range));
                            out.state.clone().store(ui.ctx(), editor_id);
                            out.cursor_range = Some(range);
                            ui.ctx().request_repaint();
                        }
                    }
                }
                ui.ctx()
                    .data_mut(|d| d.insert_temp(select_key, (selecting, wheel_scrolled)));
                let content_height = out.galley.size().y + TOP * 2.0;
                (out, overview_ticks, content_height)
            })
            .inner
        })
        .inner;
    if !overview_ticks.is_empty()
        && content_height > scroll_rect.height() + 4.0
        && scroll_rect.height() > 24.0
    {
        let ruler = ui.painter_at(scroll_rect);
        let track_top = scroll_rect.top() + 4.0;
        let track_h = (scroll_rect.height() - 8.0).max(1.0);
        let mut last_y: Option<(f32, Color32)> = None;
        for (ratio, color) in overview_ticks {
            let y = track_top + ratio.clamp(0.0, 1.0) * track_h;
            if last_y.is_some_and(|(py, pc)| pc == color && (y - py).abs() < 2.5) {
                continue;
            }
            last_y = Some((y, color));
            let tick = Rect::from_min_max(
                pos2(scroll_rect.right() - 6.0, y - 1.25),
                pos2(scroll_rect.right() - 1.0, y + 1.25),
            );
            ruler.rect_filled(tick, 1.0, color);
        }
    }
    out
}

fn for_each_byte_range_rect(
    out: &egui::text_edit::TextEditOutput,
    visible_clip: Rect,
    sql_str: &str,
    ranges: &[Range<usize>],
    skip_range: Option<Range<usize>>,
    skip_overlaps: &[Range<usize>],
    mut emit: impl FnMut(Rect),
) {
    let mut byte_cursor = 0usize;
    let mut char_cursor = 0usize;
    let mut painted = 0usize;
    for m in ranges {
        if m.start > m.end
            || m.end > sql_str.len()
            || !sql_str.is_char_boundary(m.start)
            || !sql_str.is_char_boundary(m.end)
        {
            continue;
        }
        if m.start < byte_cursor {
            byte_cursor = 0;
            char_cursor = 0;
        }
        char_cursor += sql_str[byte_cursor..m.start].chars().count();
        let start_c = char_cursor;
        char_cursor += sql_str[m.start..m.end].chars().count();
        let end_c = char_cursor;
        byte_cursor = m.end;
        if let Some(skip) = &skip_range
            && m.start < skip.end
            && skip.start < m.end
        {
            continue;
        }
        if !skip_overlaps.is_empty()
            && skip_overlaps
                .iter()
                .any(|o| m.start < o.end && o.start < m.end)
        {
            continue;
        }
        let a = out
            .galley
            .pos_from_cursor(CCursor::new(start_c))
            .translate(out.galley_pos.to_vec2());
        if a.bottom() < visible_clip.top() {
            continue;
        }
        if a.top() > visible_clip.bottom() {
            break;
        }
        let b = out
            .galley
            .pos_from_cursor(CCursor::new(end_c))
            .translate(out.galley_pos.to_vec2());
        if (a.top() - b.top()).abs() < 1.0 {
            let r = Rect::from_min_max(pos2(a.left(), a.top()), pos2(b.left(), b.bottom()));
            emit(r);
            painted += 1;
            if painted >= 256 {
                break;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_byte_ranges(
    text_painter: &Painter,
    out: &egui::text_edit::TextEditOutput,
    sql_str: &str,
    ranges: &[Range<usize>],
    skip_range: Option<Range<usize>>,
    skip_overlaps: &[Range<usize>],
    fill: Color32,
    stroke: Option<Stroke>,
) {
    for_each_byte_range_rect(
        out,
        text_painter.clip_rect(),
        sql_str,
        ranges,
        skip_range,
        skip_overlaps,
        |r| {
            text_painter.rect_filled(r, 2, fill);
            if let Some(st) = stroke {
                text_painter.rect_stroke(r, 2, st, StrokeKind::Inside);
            }
        },
    );
}

fn collect_overview_ticks(
    sql: &str,
    ranges: &[Range<usize>],
    color: Color32,
    out_ticks: &mut Vec<(f32, Color32)>,
) {
    if ranges.is_empty() {
        return;
    }
    let total_lines = (sql.bytes().filter(|&b| b == b'\n').count() + 1) as f32;
    let step = (ranges.len() / MAX_OVERVIEW_TICKS).max(1);
    let mut scan_byte = 0usize;
    let mut cur_line = 0usize;
    let mut last_line: Option<usize> = None;
    for m in ranges.iter().step_by(step) {
        if m.start > sql.len() || !sql.is_char_boundary(m.start) {
            continue;
        }
        if m.start < scan_byte {
            scan_byte = 0;
            cur_line = 0;
        }
        cur_line += sql.as_bytes()[scan_byte..m.start]
            .iter()
            .filter(|&&b| b == b'\n')
            .count();
        scan_byte = m.start;
        if last_line == Some(cur_line) {
            continue;
        }
        last_line = Some(cur_line);
        out_ticks.push(((cur_line as f32 + 0.5) / total_lines, color));
    }
}

pub fn cursor_cached(ctx: &Context, tab: u64, query: &mut Query) -> (usize, usize) {
    if query.assist.large_readonly {
        let line = query
            .assist
            .viewer_selected_line
            .unwrap_or(query.assist.viewer_top_line)
            + 1;
        return (line, 1);
    }
    let char_idx = cursor_range(ctx, tab).primary.index;
    let rev = query.assist.revision;
    let sql_len = query.sql.len();
    let cache = &query.assist.cursor_pos;
    if cache.valid && cache.rev == rev && cache.sql_len == sql_len && cache.char_idx == char_idx {
        return (cache.line, cache.col);
    }
    let (line, col) = if let Some(entry) = &query.assist.galley_cache.entry
        && entry.wrap_width_bits == f32::INFINITY.to_bits()
        && entry.galley.text().len() == sql_len
        && entry.galley.text() == query.sql
    {
        let lc = entry.galley.layout_from_cursor(CCursor::new(char_idx));
        (lc.row + 1, lc.column + 1)
    } else {
        query
            .sql
            .chars()
            .take(char_idx)
            .fold((1, 1), |(line, column), c| {
                if c == '\n' {
                    (line + 1, 1)
                } else {
                    (line, column + 1)
                }
            })
    };
    query.assist.cursor_pos = CursorPosCache {
        rev,
        sql_len,
        char_idx,
        line,
        col,
        valid: true,
    };
    (line, col)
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
struct OccurrenceMatcher;

impl egui::cache::ComputerMut<(&str, usize, usize), Vec<Range<usize>>> for OccurrenceMatcher {
    fn compute(&mut self, (sql, start, end): (&str, usize, usize)) -> Vec<Range<usize>> {
        sql::symbol_occurrences(sql, start..end)
    }
}

fn highlight(
    sql: &str,
    issues: &[usize],
    size: u8,
    colored: bool,
    dark: bool,
    use_named: bool,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let font_id = if use_named {
        FontId::new(
            f32::from(size),
            FontFamily::Name(std::sync::Arc::from("editor")),
        )
    } else {
        FontId::monospace(f32::from(size))
    };
    let fmt = |color| egui::TextFormat {
        font_id: font_id.clone(),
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
                if sql::in_words(t.text, sql::KEYWORDS) || sql::is_routine_keyword(t.text) =>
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
            schema: None,
            sql: sql.into(),
            last_executed_sql: None,
            assist: Box::default(),
            path: None,
            crlf: false,
            has_bom: false,
            dirty: false,
            report: None,
            selected_output: 0,
            history: false,
            result_fraction: None,
            server_page: 0,
            server_page_size: None,
            total_row_count: None,
            counting_rows: false,
            page_jump: String::new(),
            dedicated: None,
            explain: Default::default(),
            result_view_mode: Default::default(),
            chart: Default::default(),
            form_filter: String::new(),
            split_mode: Default::default(),
            split_ratio: 0.5,
            active_pane: Default::default(),
            secondary_sql: String::new(),
            secondary_assist: None,
            pinned_results: Vec::new(),
            active_pinned: None,
            next_pin_id: 1,
            timeout_override_secs: None,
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
                    &[],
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
            q.sql.starts_with("SELECT '前'; SELECT\n    a,\n    b")
                && q.sql.ends_with("; SELECT '后';"),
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
    fn accepting_schema_or_alias_prefix_preserves_following_table_and_closes_menu() {
        let ctx = Context::default();
        let mut q = query("SELECT menu_id\nFROM erowscr_menu\nWHERE delete_flag = 0");
        frame(&ctx, &mut q, vec![], true);
        let start = q.sql.find("erow").unwrap();
        let caret_byte = q.sql.find("scr_menu").unwrap();
        let caret_char = q.sql[..caret_byte].chars().count();
        q.assist.menu = Some(Menu {
            choices: vec![Choice {
                label: "erow_biz".into(),
                kind: crate::sql::completion::ChoiceKind::Schema,
                insert: "erow_biz.".into(),
                back: 0,
            }],
            selection: 0,
            range: start..caret_byte,
            caret: caret_char,
            rect: Rect::NOTHING,
        });
        accept(&ctx, 1, &mut q, 0);
        assert_eq!(
            q.sql,
            "SELECT menu_id\nFROM erow_biz.scr_menu\nWHERE delete_flag = 0"
        );
        assert!(
            !q.assist.request_menu,
            "should not auto-reopen completion popup when table name already follows dot"
        );

        // When nothing follows the typed prefix, accepting `schema.` still requests table menu.
        let mut q2 = query("SELECT menu_id FROM erow");
        frame(&ctx, &mut q2, vec![], true);
        let start2 = q2.sql.find("erow").unwrap();
        let end2 = q2.sql.len();
        q2.assist.menu = Some(Menu {
            choices: vec![Choice {
                label: "erow_biz".into(),
                kind: crate::sql::completion::ChoiceKind::Schema,
                insert: "erow_biz.".into(),
                back: 0,
            }],
            selection: 0,
            range: start2..end2,
            caret: q2.sql.chars().count(),
            rect: Rect::NOTHING,
        });
        accept(&ctx, 1, &mut q2, 0);
        assert_eq!(q2.sql, "SELECT menu_id FROM erow_biz.");
        assert!(
            q2.assist.request_menu,
            "accepting schema prefix at end of token should still open table completion"
        );
    }

    #[test]
    fn highlight_preserves_unicode_and_styles_functions_and_errors() {
        let sql = "SELECT SUM(`金额`), @v, '中文', 12 # foo";
        let offset = sql.find("SUM").unwrap();
        let job = highlight(sql, &[offset], 15, true, false, false);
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
                        let out = code_view(
                            ui,
                            editor,
                            &mut buffer,
                            None,
                            None,
                            &[],
                            None,
                            None,
                            false,
                            false,
                            false,
                            &settings,
                        );
                        let font = editor_font_id(ui.ctx(), f32::from(font_size));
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
                        None,
                        &[],
                        None,
                        None,
                        false,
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
                        &[],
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

    #[test]
    fn drag_select_supports_mouse_wheel_scrolling_and_extends_selection() {
        let ctx = Context::default();
        let sql: String = (1..=60)
            .map(|n| format!("SELECT {n} AS line_{n:02};\n"))
            .collect();
        let q = query(&sql);
        let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(520.0, 180.0)));
        let settings = EditorSettings::default();
        let mut time = 0.0_f64;

        let mut run_frame = |events: Vec<Event>| -> (Pos2, Option<CCursorRange>) {
            time += 0.03;
            let mut galley_pos = Pos2::ZERO;
            let mut range = None;
            let _ = ctx.run(
                RawInput {
                    screen_rect,
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        let mut buffer = q.sql.as_str();
                        let out = code_view(
                            ui,
                            id(9),
                            &mut buffer,
                            None,
                            None,
                            &[],
                            None,
                            None,
                            false,
                            false,
                            false,
                            &settings,
                        );
                        galley_pos = out.galley_pos;
                        range = out.cursor_range;
                    });
                },
            );
            (galley_pos, range)
        };

        let (initial_galley, _) = run_frame(vec![]);
        let start = initial_galley + vec2(8.0, 6.0);
        let drag_pos = initial_galley + vec2(40.0, 48.0);

        // Press on line 1, then drag down to begin selection.
        run_frame(vec![
            Event::PointerMoved(start),
            Event::PointerButton {
                pos: start,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
        ]);
        let (_, after_drag) = run_frame(vec![Event::PointerMoved(drag_pos)]);
        let before_wheel = after_drag.expect("expected active selection after drag");
        assert!(
            before_wheel.primary.index > before_wheel.secondary.index,
            "expected forward selection before wheel: {before_wheel:?}"
        );

        // Scroll downward with mouse wheel while still holding the primary button.
        let mut scrolled_galley = initial_galley;
        let mut after_wheel = before_wheel;
        for step in 0..8 {
            let mut events = Vec::new();
            if step == 0 || step == 2 {
                events.push(Event::MouseWheel {
                    unit: MouseWheelUnit::Point,
                    delta: vec2(0.0, -140.0),
                    modifiers: Modifiers::NONE,
                });
            }
            let (gp, r) = run_frame(events);
            scrolled_galley = gp;
            if let Some(r) = r {
                after_wheel = r;
            }
        }

        assert!(
            scrolled_galley.y < initial_galley.y - 60.0,
            "expected editor viewport to scroll down during drag select: initial={}, after={}",
            initial_galley.y,
            scrolled_galley.y
        );
        assert_eq!(
            after_wheel.secondary.index, before_wheel.secondary.index,
            "selection anchor should stay fixed while wheel-scrolling"
        );
        assert!(
            after_wheel.primary.index > before_wheel.primary.index + 80,
            "expected selection to extend across newly scrolled lines: before={}, after={}",
            before_wheel.primary.index,
            after_wheel.primary.index
        );

        // Releasing mouse keeps the extended selection intact.
        let (_, after_release) = run_frame(vec![Event::PointerButton {
            pos: drag_pos,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }]);
        assert_eq!(after_release, Some(after_wheel));
    }

    #[test]
    fn ctrl_click_in_definition_viewer_jumps_to_nested_routine() {
        let ctx = Context::default();
        let ddl = "CREATE PROCEDURE `sp_outer`()\nBEGIN\n    CALL sp_inner(1);\n    SET @v = fn_helper(2);\nEND";
        let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 480.0)));
        let settings = EditorSettings::default();
        let mut proc_pos = Pos2::ZERO;
        let mut fn_pos = Pos2::ZERO;
        let _ = ctx.run(
            RawInput {
                screen_rect,
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    let mut buf = ddl;
                    let out = code_view(
                        ui,
                        Id::new(("definition", 7u64)),
                        &mut buf,
                        None,
                        None,
                        &[],
                        None,
                        None,
                        false,
                        false,
                        false,
                        &settings,
                    );
                    for (needle, slot) in [("sp_inner", &mut proc_pos), ("fn_helper", &mut fn_pos)]
                    {
                        let idx = ddl[..ddl.find(needle).unwrap()].chars().count();
                        let caret = out.galley.pos_from_cursor(CCursor::new(idx));
                        *slot = out.galley_pos + vec2(caret.left() + 4.0, caret.center().y);
                    }
                });
            },
        );
        for (pos, expected_name, expected_kind) in [
            (proc_pos, "sp_inner", crate::db::ObjectKind::Procedure),
            (fn_pos, "fn_helper", crate::db::ObjectKind::Function),
        ] {
            let mut actions = Vec::new();
            let mut find = FindBar::default();
            let mut scroll = false;
            for pressed in [true, false] {
                let _ = ctx.run(
                    RawInput {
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
                    },
                    |ctx| {
                        CentralPanel::default().show(ctx, |ui| {
                            show_definition(
                                ui,
                                7,
                                ddl,
                                Some("erow_biz"),
                                &mut find,
                                &mut scroll,
                                &mut actions,
                                &settings,
                            );
                        });
                    },
                );
            }
            let [Action::LookupDefinition(7, object)] = actions.as_slice() else {
                panic!(
                    "expected LookupDefinition for {expected_name}, got len={}",
                    actions.len()
                );
            };
            assert_eq!(object.schema.as_deref(), Some("erow_biz"));
            assert_eq!(object.name, expected_name);
            assert_eq!(object.kind, crate::db::LookupKind::Exact(expected_kind));
        }
    }

    #[test]
    fn transform_case_converts_selection_and_word_at_caret() {
        let ctx = Context::default();
        let mut q = query("select user_name from users;");
        let mut state = TextEdit::load_state(&ctx, id(3)).unwrap_or_default();
        state
            .cursor
            .set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(16))));
        state.store(&ctx, id(3));
        transform_case(&ctx, 3, &mut q, true);
        assert_eq!(q.sql, "SELECT USER_NAME from users;");
        assert!(q.dirty);

        transform_case(&ctx, 3, &mut q, false);
        assert_eq!(q.sql, "select user_name from users;");

        // With empty selection inside a word, converts that word only.
        let mut state = TextEdit::load_state(&ctx, id(3)).unwrap_or_default();
        state
            .cursor
            .set_char_range(Some(CCursorRange::one(CCursor::new(24))));
        state.store(&ctx, id(3));
        transform_case(&ctx, 3, &mut q, true);
        assert_eq!(q.sql, "select user_name from USERS;");

        // Preserves SQL string literals, comments, and numbers during case conversion.
        let mut q2 = query(
            "select name from users where status = 'ActiveUser' and code = \"Abc\" and val > 1.3e-4 -- KeepNote\n;",
        );
        let mut state2 = TextEdit::load_state(&ctx, id(4)).unwrap_or_default();
        state2.cursor.set_char_range(Some(CCursorRange::two(
            CCursor::new(0),
            CCursor::new(q2.sql.chars().count()),
        )));
        state2.store(&ctx, id(4));
        transform_case(&ctx, 4, &mut q2, true);
        assert_eq!(
            q2.sql,
            "SELECT NAME FROM USERS WHERE STATUS = 'ActiveUser' AND CODE = \"Abc\" AND VAL > 1.3e-4 -- KeepNote\n;"
        );
        transform_case(&ctx, 4, &mut q2, false);
        assert_eq!(
            q2.sql,
            "select name from users where status = 'ActiveUser' and code = \"Abc\" and val > 1.3e-4 -- KeepNote\n;"
        );
    }

    #[test]
    fn apply_ai_sql_supports_insert_replace_and_overwrite_with_undo() {
        let ctx = Context::default();
        let mut q = query("SELECT 1;\n");
        let mut state = TextEdit::load_state(&ctx, id(9)).unwrap_or_default();
        state
            .cursor
            .set_char_range(Some(CCursorRange::one(CCursor::new(q.sql.chars().count()))));
        state.store(&ctx, id(9));

        apply_ai_sql(
            &ctx,
            9,
            &mut q,
            "SELECT * FROM users;",
            AiApplyMode::InsertAtCursor,
        );
        assert_eq!(q.sql, "SELECT 1;\nSELECT * FROM users;");
        assert!(q.dirty);

        // Replace currently selected newly inserted SQL
        apply_ai_sql(
            &ctx,
            9,
            &mut q,
            "SELECT id, name FROM users LIMIT 10;",
            AiApplyMode::ReplaceSelection,
        );
        assert_eq!(q.sql, "SELECT 1;\nSELECT id, name FROM users LIMIT 10;");

        // Overwrite entire tab
        apply_ai_sql(&ctx, 9, &mut q, "SELECT NOW();", AiApplyMode::ReplaceAll);
        assert_eq!(q.sql, "SELECT NOW();\n");

        // Verify undo history was recorded in TextEditState
        let stored = TextEdit::load_state(&ctx, id(9)).unwrap();
        assert!(stored.undoer().has_undo(&(
            stored.cursor.char_range().unwrap_or_default(),
            q.sql.clone()
        )));
    }

    #[test]
    fn editing_with_open_find_bar_does_not_panic_and_toggle_comment_handles_hash() {
        let ctx = Context::default();
        let mut q = query("SELECT '测试中文搜索词' FROM users;");
        q.assist.find.open = true;
        q.assist.find.term = "搜索词".into();
        // First render caches matches for the Chinese term
        frame(&ctx, &mut q, vec![], true);
        // Now shrink the buffer via Backspace while Find bar is open (regression for stale match panic)
        q.sql = "SELECT '测'".into();
        frame(&ctx, &mut q, vec![], true);

        // toggle_comment must also uncomment `#` comments
        let mut q_hash = query("# SELECT 1;\n# SELECT 2;");
        let mut st = TextEdit::load_state(&ctx, id(12)).unwrap_or_default();
        st.cursor.set_char_range(Some(CCursorRange::two(
            CCursor::new(0),
            CCursor::new(q_hash.sql.chars().count()),
        )));
        st.store(&ctx, id(12));
        toggle_comment(&ctx, 12, &mut q_hash);
        assert_eq!(q_hash.sql, "SELECT 1;\nSELECT 2;");
    }

    #[test]
    fn right_click_preserves_selection_and_context_edit_helpers_work() {
        let ctx = Context::default();
        let mut q = query("SELECT id, name\nFROM users\nWHERE id = 1;");
        let mut st = TextEdit::load_state(&ctx, id(15)).unwrap_or_default();
        let sel = CCursorRange::two(CCursor::new(7), CCursor::new(15)); // "id, name"
        st.cursor.set_char_range(Some(sel));
        st.store(&ctx, id(15));
        assert_eq!(selected_text(&ctx, 15, &q.sql), "id, name");

        // Context-menu Cut removes exact selected span and marks buffer dirty
        assert!(cut_selection(&ctx, 15, &mut q, sel));
        assert_eq!(q.sql, "SELECT \nFROM users\nWHERE id = 1;");
        assert!(q.dirty);

        // Delete removes exact span too
        let del_sel = CCursorRange::two(CCursor::new(8), CCursor::new(18)); // "FROM users"
        assert!(delete_selection(&ctx, 15, &mut q, del_sel));
        assert_eq!(q.sql, "SELECT \n\nWHERE id = 1;");

        // Restoring cursor range preserves selection across secondary click
        let target_sel = CCursorRange::two(CCursor::new(0), CCursor::new(6));
        restore_cursor_range(&ctx, 15, target_sel);
        assert_eq!(cursor_range(&ctx, 15), target_sel);
    }

    #[test]
    fn definition_viewer_highlights_selected_variable_and_supports_find() {
        let ctx = Context::default();
        let ddl = "\
CREATE PROCEDURE `BatchSetGeographyEnable`(IN v_enable_flag TINYINT)
BEGIN
    DECLARE v_sync_cnt INT DEFAULT 0;
    SELECT COUNT(1) INTO v_sync_cnt FROM dual;
    IF v_sync_cnt > 0 THEN
        SET v_sync_cnt = v_enable_flag;
    END IF;
END";
        let editor_id = definition_editor_id(42);
        let sel_byte = ddl.find("IF v_sync_cnt").unwrap() + 3;
        let sel_start_c = ddl[..sel_byte].chars().count();
        let sel_end_c = sel_start_c + "v_sync_cnt".chars().count();
        let mut st = TextEdit::load_state(&ctx, editor_id).unwrap_or_default();
        st.cursor.set_char_range(Some(CCursorRange::two(
            CCursor::new(sel_start_c),
            CCursor::new(sel_end_c),
        )));
        st.store(&ctx, editor_id);
        ctx.memory_mut(|m| m.request_focus(editor_id));

        let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 480.0)));
        let settings = EditorSettings::default();
        let mut find = FindBar::default();
        let mut scroll = false;
        let mut actions = Vec::new();
        let out = ctx.run(
            RawInput {
                screen_rect,
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    show_definition(
                        ui,
                        42,
                        ddl,
                        Some("dbo"),
                        &mut find,
                        &mut scroll,
                        &mut actions,
                        &settings,
                    );
                });
            },
        );
        // Occurrence highlighter paints translucent accent boxes for the other 3 occurrences of `v_sync_cnt`.
        let occ_fill = Color32::from_rgba_unmultiplied(
            palette().accent.r(),
            palette().accent.g(),
            palette().accent.b(),
            34,
        );
        let painted_occ_rects = out
            .shapes
            .iter()
            .filter(|cs| matches!(&cs.shape, epaint::Shape::Rect(r) if r.fill == occ_fill))
            .count();
        assert_eq!(painted_occ_rects, 3);

        // Opening Find pre-populates `v_sync_cnt` from the active selection and steps cleanly.
        open_definition_find(&ctx, 42, ddl, &mut find);
        assert!(find.open);
        assert_eq!(find.term, "v_sync_cnt");
        assert!(find_step_readonly(
            &ctx,
            editor_id,
            ddl,
            &mut find,
            &mut scroll,
            true
        ));
        assert!(scroll);
        let stepped = TextEdit::load_state(&ctx, editor_id)
            .and_then(|s| s.cursor.char_range())
            .unwrap()
            .as_sorted_char_range();
        let stepped_text =
            &ddl[sql::byte_at_char(ddl, stepped.start)..sql::byte_at_char(ddl, stepped.end)];
        assert_eq!(stepped_text, "v_sync_cnt");
        assert_ne!(stepped.start, sel_start_c);
    }

    #[test]
    fn find_preserved_selection_paints_behind_text_glyphs() {
        fn has_fill_rect(shape: &epaint::Shape, fill: Color32) -> bool {
            match shape {
                epaint::Shape::Rect(r) => r.fill == fill,
                epaint::Shape::Vec(v) => v.iter().any(|s| has_fill_rect(s, fill)),
                _ => false,
            }
        }
        fn has_text_containing(shape: &epaint::Shape, needle: &str) -> bool {
            match shape {
                epaint::Shape::Text(t) => t.galley.text().contains(needle),
                epaint::Shape::Vec(v) => v.iter().any(|s| has_text_containing(s, needle)),
                _ => false,
            }
        }

        let ctx = Context::default();
        let ddl =
            "CREATE PROCEDURE ct.SendCpByRule()\nBEGIN\n    call ct.SendCtDailyCp(v_ct_id);\nEND";
        let editor_id = definition_editor_id(43);
        let mut find = FindBar::default();
        let mut scroll = false;
        let mut actions = Vec::new();
        let settings = EditorSettings::default();
        let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 480.0)));

        // Open find bar, search for `SendCtDailyCp`, and step to select it while find input holds focus.
        open_definition_find(&ctx, 43, ddl, &mut find);
        find.term = "SendCtDailyCp".into();
        assert!(find_step_readonly(
            &ctx,
            editor_id,
            ddl,
            &mut find,
            &mut scroll,
            true
        ));

        let out = ctx.run(
            RawInput {
                screen_rect,
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    show_definition(
                        ui,
                        43,
                        ddl,
                        Some("ct"),
                        &mut find,
                        &mut scroll,
                        &mut actions,
                        &settings,
                    );
                });
            },
        );

        assert!(!ctx.memory(|m| m.has_focus(editor_id)));
        let sel_fill = palette().selection;
        let match_fill = Color32::from_rgba_unmultiplied(
            palette().warn.r(),
            palette().warn.g(),
            palette().warn.b(),
            55,
        );
        let text_idx = out
            .shapes
            .iter()
            .position(|cs| has_text_containing(&cs.shape, "call ct.SendCtDailyCp"))
            .expect("expected definition text galley shape");
        let sel_idx = out
            .shapes
            .iter()
            .position(|cs| has_fill_rect(&cs.shape, sel_fill))
            .expect("expected preserved selection background shape");
        let match_idx = out
            .shapes
            .iter()
            .position(|cs| has_fill_rect(&cs.shape, match_fill))
            .expect("expected find match highlight background shape");

        assert!(
            sel_idx < text_idx,
            "preserved selection (shape #{sel_idx}) must render underneath text (shape #{text_idx})"
        );
        assert!(
            match_idx < text_idx,
            "find match highlight (shape #{match_idx}) must render underneath text (shape #{text_idx})"
        );
    }

    #[test]
    fn large_script_opens_in_virtualized_readonly_viewer_and_switches_modes() {
        let small = "SELECT 1;\n";
        assert!(!Assist::for_sql(small).is_large_readonly());

        let mut big = String::with_capacity(LARGE_SCRIPT_THRESHOLD + 2048);
        big.push_str("SELECT 1;\n");
        while big.len() < LARGE_SCRIPT_THRESHOLD + 512 {
            big.push_str("INSERT INTO logs VALUES (1, 'payload line for large script');\n");
        }
        big.push_str("SELECT 'NEEDLE_TOKEN' AS marker;\n");

        let ctx = Context::default();
        let mut q = query(&big);
        *q.assist = Assist::for_sql(&q.sql);
        assert!(q.assist.is_large_readonly());

        let settings = EditorSettings {
            wrap: true,
            ..EditorSettings::default()
        };
        let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(960.0, 560.0)));

        // Render in read-only virtualized viewer mode.
        let mut actions = Vec::new();
        let _ = ctx.run(
            RawInput {
                screen_rect,
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    show(ui, 7, &mut q, true, None, &[], &mut actions, &settings);
                });
            },
        );
        // Full-document Galley should NOT be allocated while in virtualized viewer mode.
        assert!(q.assist.galley_cache.entry.is_none());
        assert_eq!(cursor_cached(&ctx, 7, &mut q), (1, 1));

        // Mutating editor commands are blocked with feedback in read-only mode.
        let before_len = q.sql.len();
        format(&ctx, 7, &mut q, &settings);
        assert_eq!(q.sql.len(), before_len);
        assert!(q.assist.feedback.is_some());

        // Find in viewer mode jumps to the target line and updates cached cursor line.
        open_find(&ctx, 7, &mut q, true);
        assert!(q.assist.find.open);
        assert!(!q.assist.find.show_replace);
        q.assist.find.term = "NEEDLE_TOKEN".into();
        assert!(find_step_viewer(&mut q, true));
        let expected_line = q.sql.bytes().filter(|&b| b == b'\n').count();
        assert_eq!(q.assist.viewer_selected_line, Some(expected_line - 1));
        assert_eq!(cursor_cached(&ctx, 7, &mut q), (expected_line, 1));
        assert!(
            q.assist
                .viewer_selected_line_slice(&q.sql)
                .is_some_and(|line| line.contains("NEEDLE_TOKEN"))
        );

        // Switch to large-file edit mode: enforces no-wrap, applies capped undoer, caches Galley.
        q.assist.set_large_readonly(false);
        let _ = ctx.run(
            RawInput {
                screen_rect,
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    show(ui, 7, &mut q, true, None, &[], &mut actions, &settings);
                });
            },
        );
        assert!(q.assist.large_undoer_applied);
        let entry1 = q.assist.galley_cache.entry.as_ref().expect("galley cached");
        assert_eq!(entry1.wrap_width_bits, f32::INFINITY.to_bits());
        let ptr1 = Arc::as_ptr(&entry1.galley);

        // Next steady frame reuses the exact same Arc<Galley> without relayout.
        let _ = ctx.run(
            RawInput {
                screen_rect,
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    show(ui, 7, &mut q, false, None, &[], &mut actions, &settings);
                });
            },
        );
        let ptr2 = Arc::as_ptr(&q.assist.galley_cache.entry.as_ref().unwrap().galley);
        assert_eq!(ptr1, ptr2);

        // Returning to virtualized viewer frees the full-document Galley immediately.
        q.assist.set_large_readonly(true);
        assert!(q.assist.galley_cache.entry.is_none());
    }

    #[test]
    fn viewer_truncates_huge_single_line_safely_on_utf8_boundary() {
        let mut line = String::new();
        for _ in 0..(VIEWER_MAX_LINE_CHARS + 500) {
            line.push('汉');
        }
        let (prefix, rem) = truncate_viewer_line(&line, VIEWER_MAX_LINE_CHARS);
        assert_eq!(prefix.chars().count(), VIEWER_MAX_LINE_CHARS);
        assert_eq!(rem, Some(500 * '汉'.len_utf8()));
    }

    #[test]
    fn galley_cache_invalidates_on_edit_size_and_font_generation() {
        let ctx = Context::default();
        let mut q = query("SELECT id, name FROM users;\n");
        let mut settings = EditorSettings::default();
        let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 400.0)));
        let mut actions = Vec::new();

        let mut run_once = |ctx: &Context, q: &mut Query, settings: &EditorSettings| {
            let _ = ctx.run(
                RawInput {
                    screen_rect,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        show(ui, 9, q, false, None, &[], &mut actions, settings);
                    });
                },
            );
            Arc::as_ptr(&q.assist.galley_cache.entry.as_ref().unwrap().galley)
        };

        let p1 = run_once(&ctx, &mut q, &settings);
        let p2 = run_once(&ctx, &mut q, &settings);
        assert_eq!(p1, p2, "steady frame must reuse cached Arc<Galley>");

        // Edit text -> must relayout.
        q.sql.push_str("SELECT 2;\n");
        q.assist.changed();
        let p3 = run_once(&ctx, &mut q, &settings);
        assert_ne!(p2, p3);

        // Change font size -> must relayout.
        settings.font_size = settings.font_size.saturating_add(1);
        let p4 = run_once(&ctx, &mut q, &settings);
        assert_ne!(p3, p4);

        // Bump font generation -> must relayout.
        apply_fonts(&ctx, &crate::preferences::Fonts::default());
        let p5 = run_once(&ctx, &mut q, &settings);
        assert_ne!(p4, p5);
    }

    #[test]
    fn cursor_cached_matches_cursor_across_lines_and_utf8() {
        let ctx = Context::default();
        let sql = "SELECT '中文' AS a;\nSELECT 123, '测试行';\n\nSELECT 9;";
        let mut q = query(sql);
        let settings = EditorSettings {
            wrap: false,
            ..EditorSettings::default()
        };
        let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 400.0)));
        let mut actions = Vec::new();
        let _ = ctx.run(
            RawInput {
                screen_rect,
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    show(ui, 11, &mut q, false, None, &[], &mut actions, &settings);
                });
            },
        );
        let total_chars = sql.chars().count();
        for idx in 0..=total_chars {
            let mut st = TextEdit::load_state(&ctx, id(11)).unwrap_or_default();
            st.cursor
                .set_char_range(Some(CCursorRange::one(CCursor::new(idx))));
            st.store(&ctx, id(11));
            let expected = cursor(&ctx, 11, sql);
            let actual = cursor_cached(&ctx, 11, &mut q);
            assert_eq!(actual, expected, "mismatch at char index {idx}");
            // Repeat call hits CursorPosCache.
            assert_eq!(cursor_cached(&ctx, 11, &mut q), expected);
        }
    }

    #[test]
    #[ignore]
    fn large_script_perf_benchmark() {
        fn make_sql(target_bytes: usize) -> String {
            let mut s = String::with_capacity(target_bytes + 256);
            let mut id = 1u64;
            while s.len() < target_bytes {
                use std::fmt::Write;
                let _ = writeln!(
                    s,
                    "INSERT INTO orders (id, user_id, amount, note, created_at) VALUES ({id}, {}, 199.90, 'benchmark payload row {id}', '2026-12-15 10:00:00');",
                    id % 1000
                );
                id += 1;
            }
            s
        }

        // Warm up default fonts once so cold font-atlas setup does not skew the first case.
        {
            let warm_ctx = Context::default();
            let _ = warm_ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 200.0))),
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        ui.label("warmup");
                    });
                },
            );
        }

        for &(label, size, wrap, viewer_mode) in &[
            ("512KiB viewer", 512 * 1024, false, true),
            ("2MiB viewer", 2 * 1024 * 1024, false, true),
            ("3.5MiB viewer", 3584 * 1024, false, true),
            ("16MiB viewer", 16 * 1024 * 1024, false, true),
            ("512KiB edit", 512 * 1024, false, false),
            ("2MiB edit", 2 * 1024 * 1024, false, false),
            ("3.5MiB edit", 3584 * 1024, false, false),
            ("3.5MiB edit(wrap req)", 3584 * 1024, true, false),
        ] {
            let sql = make_sql(size);
            let ctx = Context::default();
            let mut q = query(&sql);
            *q.assist = Assist::for_sql(&q.sql);
            q.assist.set_large_readonly(viewer_mode);
            let settings = EditorSettings {
                wrap,
                ..EditorSettings::default()
            };
            let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(1024.0, 640.0)));

            if !viewer_mode {
                let end_char = q.sql.chars().count().saturating_sub(10);
                let mut st = TextEdit::load_state(&ctx, id(1)).unwrap_or_default();
                st.cursor
                    .set_char_range(Some(CCursorRange::one(CCursor::new(end_char))));
                st.store(&ctx, id(1));
            }

            let t0 = Instant::now();
            let mut actions = Vec::new();
            let _ = ctx.run(
                RawInput {
                    screen_rect,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        show(ui, 1, &mut q, true, None, &[], &mut actions, &settings);
                        let _ = cursor_cached(ctx, 1, &mut q);
                    });
                },
            );
            let first_ms = t0.elapsed().as_secs_f64() * 1000.0;
            let first_ptr = q
                .assist
                .galley_cache
                .entry
                .as_ref()
                .map(|e| Arc::as_ptr(&e.galley) as usize);

            let mut steady_total = Duration::ZERO;
            let mut show_total = Duration::ZERO;
            let mut frame_ms_list = Vec::new();
            let mut cache_reused = true;
            for i in 0..10 {
                let t = Instant::now();
                let mut actions = Vec::new();
                let mut inner_show = Duration::ZERO;
                let _ = ctx.run(
                    RawInput {
                        screen_rect,
                        time: Some(i as f64 * 0.1),
                        ..Default::default()
                    },
                    |ctx| {
                        CentralPanel::default().show(ctx, |ui| {
                            let ts = Instant::now();
                            show(ui, 1, &mut q, false, None, &[], &mut actions, &settings);
                            let _ = cursor_cached(ctx, 1, &mut q);
                            inner_show = ts.elapsed();
                        });
                    },
                );
                let dt = t.elapsed();
                steady_total += dt;
                show_total += inner_show;
                frame_ms_list.push(dt.as_secs_f64() * 1000.0);
                if let Some(p0) = first_ptr {
                    let p = q
                        .assist
                        .galley_cache
                        .entry
                        .as_ref()
                        .map(|e| Arc::as_ptr(&e.galley) as usize);
                    if p != Some(p0) {
                        cache_reused = false;
                    }
                }
            }
            let steady_avg_ms = (steady_total.as_secs_f64() * 1000.0) / 10.0;
            let show_avg_ms = (show_total.as_secs_f64() * 1000.0) / 10.0;

            // Compare legacy cost of LayoutJob clone + fonts.layout_job hash + cursor() on 3.5MiB.
            let legacy_extra_ms = if !viewer_mode && size == 3584 * 1024 && !wrap {
                let mut total = Duration::ZERO;
                for _ in 0..10 {
                    let t = Instant::now();
                    let job = highlight(
                        &q.sql,
                        &[],
                        settings.font_size,
                        settings.syntax_colors,
                        false,
                        false,
                    );
                    let _ = ctx.fonts_mut(|f| f.layout_job(job));
                    let _ = cursor(&ctx, 1, &q.sql);
                    total += t.elapsed();
                }
                Some(total.as_secs_f64() * 1000.0 / 10.0)
            } else {
                None
            };

            println!(
                "[OPTIMIZED] {label:22} ({} bytes, {} lines): first={first_ms:.2}ms, steady_avg={steady_avg_ms:.2}ms (show={show_avg_ms:.2}ms, f0={:.1}ms, f1={:.1}ms, f9={:.1}ms), cache_reused={cache_reused}{}",
                q.sql.len(),
                q.sql.bytes().filter(|&b| b == b'\n').count() + 1,
                frame_ms_list[0],
                frame_ms_list[1],
                frame_ms_list[9],
                legacy_extra_ms
                    .map_or_else(String::new, |ms| format!(", saved_per_frame≈{ms:.2}ms")),
            );
        }
    }
}
