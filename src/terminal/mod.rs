//! Terminal emulation: the screen/scrollback model, the VT parser backend
//! (`parser`) and the color/theme definitions (`theme`).

mod cell;
mod encodings;
mod parser;
mod screen;

#[cfg(test)]
mod tests;
mod theme;
pub use cell::{Cell, Cursor};
pub use theme::{Color, Theme, DEFAULT_BG, DEFAULT_FG};

use cell::SavedCursor;
use parser::Performer;
use std::collections::VecDeque;
use std::time::Instant;
use vte::Parser;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseMode {
    None,
    X10,         // ?9
    Normal,      // ?1000
    ButtonEvent, // ?1002
    AnyEvent,    // ?1003
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseEncoding {
    Default,
    Utf8,  // ?1005
    Sgr,   // ?1006
    Urxvt, // ?1015
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorShape {
    Block,
    Underline,
    Bar,
}
pub struct Terminal {
    pub cols: usize,
    pub rows: usize,
    pub screen: Vec<Vec<Cell>>,
    pub scrollback: VecDeque<Vec<Cell>>,
    // Stable row IDs keep selections anchored when the deque evicts old lines.
    first_row: usize,
    pub max_scrollback: usize,
    pub cursor: Cursor,
    pub title: String,
    pub has_osc_title: bool,
    parser: Parser,
    pub default_fg: Color,
    pub default_bg: Color,
    pub is_light_theme: bool,
    fg: Color,
    bg: Color,
    bold: bool,
    dim: bool,
    italic: bool,
    underline: bool,
    strikethrough: bool,
    inverse: bool,
    scroll_top: usize,
    scroll_bottom: usize, // inclusive
    saved: Option<SavedCursor>,
    saved_alt: Option<SavedCursor>,
    pub alt_screen: Option<Vec<Vec<Cell>>>,
    alt_cursor: Option<Cursor>,
    alt_scrollback: Option<VecDeque<Vec<Cell>>>,
    pub application_cursor: bool,
    pub bracketed_paste: bool,
    pub auto_wrap: bool,
    pub mouse_mode: MouseMode,
    pub mouse_encoding: MouseEncoding,
    pub alternate_scroll: bool,
    pub focus_reporting: bool,
    pub color_scheme_reporting: bool,
    pub cursor_shape: CursorShape,
    pub modify_other_keys: u8,
    kitty_stack_main: Vec<u16>,
    kitty_stack_alt: Vec<u16>,
    // Synchronized output (?2026h / ?2026l)
    pub synchronized_output: bool,
    sync_snapshot: Option<(Vec<Vec<Cell>>, Cursor, usize, usize)>,
    sync_started_at: Option<Instant>,
    wrap_pending: bool,
    last_char: Option<char>,
    dec_graphics: bool,
    /// Inside an OSC 133 prompt zone (A .. B). Cells printed meanwhile
    /// get `prompt = true`.
    in_prompt: bool,
    /// Scrollback view offset (0 = live view).
    pub scroll_offset: usize,
    pub responses: Vec<Vec<u8>>,
    pub clipboard_writes: Vec<String>,
    pub hyperlinks: Vec<String>,
    current_hyperlink: u16,
    /// Working directory reported by the shell (OSC 7 / OSC 9;9).
    pub cwd: Option<String>,
    pub cell_pixel_w: u16,
    pub cell_pixel_h: u16,
}

impl Terminal {
    pub fn new(cols: usize, rows: usize) -> Self {
        let cols = cols.max(2);
        let rows = rows.max(2);
        Self {
            cols,
            rows,
            screen: vec![vec![Cell::default(); cols]; rows],
            scrollback: VecDeque::new(),
            first_row: 0,
            max_scrollback: 5000,
            cursor: Cursor::default(),
            title: "Glyph Terminal".to_string(),
            has_osc_title: false,
            cwd: None,
            parser: Parser::new(),
            default_fg: DEFAULT_FG,
            default_bg: DEFAULT_BG,
            is_light_theme: false,
            fg: DEFAULT_FG,
            bg: DEFAULT_BG,
            bold: false,
            dim: false,
            italic: false,
            underline: false,
            strikethrough: false,
            inverse: false,
            scroll_top: 0,
            scroll_bottom: rows - 1,
            saved: None,
            saved_alt: None,
            alt_screen: None,
            alt_cursor: None,
            alt_scrollback: None,
            application_cursor: false,
            bracketed_paste: false,
            auto_wrap: true,
            mouse_mode: MouseMode::None,
            mouse_encoding: MouseEncoding::Default,
            alternate_scroll: true,
            focus_reporting: false,
            color_scheme_reporting: false,
            cursor_shape: CursorShape::Block,
            modify_other_keys: 0,
            kitty_stack_main: Vec::new(),
            kitty_stack_alt: Vec::new(),
            synchronized_output: false,
            sync_snapshot: None,
            sync_started_at: None,
            wrap_pending: false,
            last_char: None,
            dec_graphics: false,
            in_prompt: false,
            scroll_offset: 0,
            responses: Vec::new(),
            clipboard_writes: Vec::new(),
            hyperlinks: Vec::new(),
            current_hyperlink: 0,
            cell_pixel_w: 8,
            cell_pixel_h: 16,
        }
    }

    pub fn kitty_flags(&self) -> u16 {
        if self.alt_screen.is_some() {
            self.kitty_stack_alt.last().copied().unwrap_or(0)
        } else {
            self.kitty_stack_main.last().copied().unwrap_or(0)
        }
    }

    fn kitty_stack_mut(&mut self) -> &mut Vec<u16> {
        if self.alt_screen.is_some() {
            &mut self.kitty_stack_alt
        } else {
            &mut self.kitty_stack_main
        }
    }

    pub fn apply_theme(&mut self, theme: &Theme) {
        let old_bg = self.default_bg;
        let old_fg = self.default_fg;
        let was_light = self.is_light_theme;
        self.default_fg = theme.fg;
        self.default_bg = theme.bg;
        // Relative luminance check to detect light vs dark theme
        let lum = 0.2126 * (theme.bg.r as f32)
            + 0.7152 * (theme.bg.g as f32)
            + 0.0722 * (theme.bg.b as f32);
        self.is_light_theme = lum > 128.0;
        if self.fg == old_fg {
            self.fg = theme.fg;
        }
        if self.bg == old_bg {
            self.bg = theme.bg;
        }
        for row in self.screen.iter_mut() {
            for cell in row.iter_mut() {
                if cell.bg == old_bg {
                    cell.bg = theme.bg;
                }
                if cell.fg == old_fg {
                    cell.fg = theme.fg;
                }
            }
        }
        for row in self.scrollback.iter_mut() {
            for cell in row.iter_mut() {
                if cell.bg == old_bg {
                    cell.bg = theme.bg;
                }
                if cell.fg == old_fg {
                    cell.fg = theme.fg;
                }
            }
        }
        if let Some(ref mut alt) = self.alt_screen {
            for row in alt.iter_mut() {
                for cell in row.iter_mut() {
                    if cell.bg == old_bg {
                        cell.bg = theme.bg;
                    }
                    if cell.fg == old_fg {
                        cell.fg = theme.fg;
                    }
                }
            }
        }
        if self.color_scheme_reporting && self.is_light_theme != was_light {
            let code = if self.is_light_theme { 2 } else { 1 };
            self.responses
                .push(format!("\x1b[?997;{code}n").into_bytes());
        }
    }

    pub fn advance_bytes(&mut self, bytes: &[u8]) {
        // Expire stale synchronized output lock if app crashed or hung > 150ms
        if self.synchronized_output {
            if let Some(started) = self.sync_started_at {
                if started.elapsed().as_millis() >= 150 {
                    self.synchronized_output = false;
                    self.sync_snapshot = None;
                    self.sync_started_at = None;
                }
            }
        }
        let mut parser = std::mem::take(&mut self.parser);
        let mut performer = Performer { t: self };
        for b in bytes.iter().copied() {
            parser.advance(&mut performer, b);
        }
        performer.t.parser = parser;
    }

    pub fn scroll_view_up(&mut self, lines: usize) {
        let max = self.scrollback.len();
        self.scroll_offset = (self.scroll_offset + lines).min(max);
    }

    pub fn scroll_view_down(&mut self, lines: usize) {
        self.scroll_offset = self.scroll_offset.saturating_sub(lines);
    }

    pub fn scroll_view_to_bottom(&mut self) {
        self.scroll_offset = 0;
    }

    fn sync_active(&self) -> bool {
        if !self.synchronized_output {
            return false;
        }
        let elapsed_ok = self
            .sync_started_at
            .map(|t| t.elapsed().as_millis() < 150)
            .unwrap_or(false);
        if !elapsed_ok {
            return false;
        }
        if let Some((_, _, scols, srows)) = self.sync_snapshot {
            scols == self.cols && srows == self.rows
        } else {
            false
        }
    }

    /// Cursor position matching what `visible_lines_ref`/`visible_lines`
    /// currently display. While a synchronized-output (?2026) snapshot is
    /// on screen the snapshot's cursor is the on-screen truth: the live
    /// parser cursor is mid-redraw somewhere else entirely (a TUI over SSH
    /// repaints on every keystroke), and painting it put the bar in the
    /// middle of text being rewritten.
    pub fn display_cursor(&self) -> Cursor {
        if self.sync_active() {
            if let Some((_, cur, _, _)) = &self.sync_snapshot {
                return cur.clone();
            }
        }
        self.cursor.clone()
    }

    /// Working directory last reported by the shell via OSC 7 / OSC 9;9
    /// (the mechanism Windows PowerShell hooks use through ConPTY).
    pub fn cwd(&self) -> Option<String> {
        self.cwd.clone()
    }

    pub fn live_top(&self) -> usize {
        self.first_row + self.scrollback.len()
    }

    pub fn viewport_top(&self) -> usize {
        self.live_top() - self.scroll_offset.min(self.scrollback.len())
    }

    fn invalidate_rows(&mut self) {
        self.first_row = self.live_top() + self.rows;
    }

    fn displayed_screen(&self) -> (&[Vec<Cell>], usize) {
        if self.sync_active() {
            if let Some((ref snap, ref cur, _, _)) = self.sync_snapshot {
                (&snap[..], cur.row)
            } else {
                (&self.screen[..], self.cursor.row)
            }
        } else {
            (&self.screen[..], self.cursor.row)
        }
    }

    pub fn buffer_line(&self, row: usize) -> Option<&[Cell]> {
        self.line_at(row, self.displayed_screen().0)
    }

    fn line_at<'a>(&'a self, row: usize, screen: &'a [Vec<Cell>]) -> Option<&'a [Cell]> {
        if row < self.live_top() {
            self.scrollback.get(row.checked_sub(self.first_row)?).map(Vec::as_slice)
        } else {
            screen.get(row - self.live_top()).map(Vec::as_slice)
        }
    }

    /// Zero-clone variant of `visible_lines` for the hot render path.
    /// `None` means a blank row (nothing to paint). Avoids copying the whole
    /// visible grid every frame.
    pub fn visible_lines_ref(&self) -> Vec<(Option<&[Cell]>, bool)> {
        let (active_screen, active_cursor_row) = self.displayed_screen();
        let top = self.viewport_top();
        let mut out = Vec::with_capacity(self.rows);
        for i in 0..self.rows {
            let line = self.line_at(top + i, active_screen);
            let is_cursor = self.scroll_offset == 0 && i == active_cursor_row;
            out.push((line, is_cursor));
        }
        out
    }

    pub fn visible_lines(&self) -> Vec<(Vec<Cell>, bool)> {
        let (active_screen, active_cursor_row) = if self.sync_active() {
            if let Some((ref snap, ref cur, _, _)) = self.sync_snapshot {
                (snap, cur.row)
            } else {
                (&self.screen, self.cursor.row)
            }
        } else {
            (&self.screen, self.cursor.row)
        };

        let mut out = Vec::with_capacity(self.rows);
        let total_scrollback = self.scrollback.len();
        for i in 0..self.rows {
            let line = if self.scroll_offset > 0 {
                let global = (total_scrollback + i) as isize - self.scroll_offset as isize;
                if global < 0 {
                    self.blank_line()
                } else if (global as usize) < total_scrollback {
                    self.scrollback[global as usize].clone()
                } else {
                    let si = (global as usize) - total_scrollback;
                    if si < self.rows {
                        active_screen[si].clone()
                    } else {
                        self.blank_line()
                    }
                }
            } else {
                active_screen[i].clone()
            };
            let is_cursor = self.scroll_offset == 0 && i == active_cursor_row;
            out.push((line, is_cursor));
        }
        out
    }

}