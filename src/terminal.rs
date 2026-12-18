use std::collections::VecDeque;
use std::time::Instant;
use unicode_width::UnicodeWidthChar;
use vte::{Params, Parser, Perform};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Color {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }
}

pub const DEFAULT_FG: Color = Color::rgb(0xd8, 0xde, 0xe9);
pub const DEFAULT_BG: Color = Color::rgb(0x14, 0x16, 0x1b);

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

#[derive(Clone, Debug)]
pub struct Theme {
    pub name: String,
    pub fg: Color,
    pub bg: Color,
    pub panel: Color,
    pub accent: Color,
    pub cursor: Color,
    pub selection: Color,
}

impl Theme {
    pub fn nord() -> Self {
        Self {
            name: "Nord".into(),
            fg: Color::rgb(0xd8, 0xde, 0xe9),
            bg: Color::rgb(0x2e, 0x34, 0x40),
            panel: Color::rgb(0x3b, 0x42, 0x52),
            accent: Color::rgb(0x88, 0xc0, 0xd0),
            cursor: Color::rgb(0xbf, 0x6b, 0x8a), // nord11
            selection: Color::rgb(0x43, 0x4c, 0x5e),
        }
    }

    pub fn dark() -> Self {
        Self {
            name: "Oscuro".into(),
            fg: Color::rgb(0xe6, 0xe8, 0xeb),
            bg: Color::rgb(0x0b, 0x0d, 0x12),
            panel: Color::rgb(0x12, 0x14, 0x1c),
            accent: Color::rgb(0x7c, 0x6d, 0xff),
            cursor: Color::rgb(0x7c, 0x6d, 0xff),
            selection: Color::rgb(0x2d, 0x2f, 0x3a),
        }
    }
    pub fn dracula() -> Self {
        Self {
            name: "Dracula".into(),
            fg: Color::rgb(0xf8, 0xf8, 0xf2),
            bg: Color::rgb(0x28, 0x2a, 0x36),
            panel: Color::rgb(0x21, 0x22, 0x2c),
            accent: Color::rgb(0xbd, 0x93, 0xf9),
            cursor: Color::rgb(0xff, 0x79, 0xc6),
            selection: Color::rgb(0x44, 0x47, 0x5a),
        }
    }
    pub fn monokai() -> Self {
        Self {
            name: "Monokai".into(),
            fg: Color::rgb(0xf8, 0xf8, 0xf2),
            bg: Color::rgb(0x1e, 0x1e, 0x1a),
            panel: Color::rgb(0x2a, 0x2a, 0x24),
            accent: Color::rgb(0xa6, 0xe2, 0x2e),
            cursor: Color::rgb(0xf9, 0x26, 0x72),
            selection: Color::rgb(0x49, 0x48, 0x3e),
        }
    }
    pub fn solarized_dark() -> Self {
        Self {
            name: "Solarized Dark".into(),
            fg: Color::rgb(0x93, 0xa1, 0xa1),
            bg: Color::rgb(0x00, 0x2b, 0x36),
            panel: Color::rgb(0x07, 0x36, 0x42),
            accent: Color::rgb(0x26, 0x8b, 0xd2), // blue
            cursor: Color::rgb(0xb5, 0x89, 0x00), // yellow
            selection: Color::rgb(0x27, 0x46, 0x52),
        }
    }
    pub fn light() -> Self {
        Self {
            name: "Claro".into(),
            fg: Color::rgb(0x2e, 0x34, 0x40),
            bg: Color::rgb(0xf5, 0xf7, 0xfa),
            panel: Color::rgb(0xe8, 0xec, 0xf1),
            accent: Color::rgb(0x5e, 0x81, 0xac),
            cursor: Color::rgb(0x5e, 0x81, 0xac),
            selection: Color::rgb(0xd8, 0xde, 0xe9),
        }
    }
    pub fn tokyo_night() -> Self {
        Self {
            name: "Tokyo Night".into(),
            fg: Color::rgb(0xa9, 0xb1, 0xd6),
            bg: Color::rgb(0x1a, 0x1b, 0x26),
            panel: Color::rgb(0x16, 0x17, 0x22),
            accent: Color::rgb(0x7a, 0xa2, 0xf7),
            cursor: Color::rgb(0xc0, 0xca, 0xf5),
            selection: Color::rgb(0x33, 0x42, 0x5c),
        }
    }
    pub fn catppuccin() -> Self {
        Self {
            name: "Catppuccin Mocha".into(),
            fg: Color::rgb(0xcd, 0xd6, 0xf4),
            bg: Color::rgb(0x1e, 0x1e, 0x2e),
            panel: Color::rgb(0x18, 0x18, 0x25),
            accent: Color::rgb(0xcb, 0xa6, 0xf7), // mauve
            cursor: Color::rgb(0xf5, 0xe0, 0xdc), // rosewater
            selection: Color::rgb(0x45, 0x47, 0x5a),
        }
    }
    pub fn gruvbox() -> Self {
        Self {
            name: "Gruvbox Dark".into(),
            fg: Color::rgb(0xeb, 0xdb, 0xb2),
            bg: Color::rgb(0x28, 0x28, 0x28),
            panel: Color::rgb(0x1d, 0x20, 0x21),
            accent: Color::rgb(0xfe, 0x80, 0x19), // orange
            cursor: Color::rgb(0xfb, 0xf1, 0xc7),
            selection: Color::rgb(0x4a, 0x45, 0x37),
        }
    }
    pub fn one_dark() -> Self {
        Self {
            name: "One Dark".into(),
            fg: Color::rgb(0xab, 0xb2, 0xbf),
            bg: Color::rgb(0x28, 0x2c, 0x34),
            panel: Color::rgb(0x21, 0x25, 0x2d),
            accent: Color::rgb(0x61, 0xaf, 0xef),
            cursor: Color::rgb(0x5c, 0x63, 0x70),
            selection: Color::rgb(0x3e, 0x44, 0x51),
        }
    }
    pub fn rose_pine() -> Self {
        Self {
            name: "Rosé Pine".into(),
            fg: Color::rgb(0xe0, 0xde, 0xf4),
            bg: Color::rgb(0x19, 0x17, 0x24),
            panel: Color::rgb(0x1f, 0x1d, 0x2e),
            accent: Color::rgb(0xeb, 0x6f, 0x92), // rose
            cursor: Color::rgb(0xc4, 0xa7, 0xe7), // iris
            selection: Color::rgb(0x40, 0x3d, 0x52),
        }
    }
    pub fn everforest() -> Self {
        Self {
            name: "Everforest".into(),
            fg: Color::rgb(0xd3, 0xc6, 0xaa),
            bg: Color::rgb(0x2d, 0x35, 0x3b),
            panel: Color::rgb(0x27, 0x2e, 0x33),
            accent: Color::rgb(0xa7, 0xc0, 0x80), // green
            cursor: Color::rgb(0xe6, 0x82, 0x82),
            selection: Color::rgb(0x4a, 0x55, 0x51),
        }
    }
    pub fn kanagawa() -> Self {
        Self {
            name: "Kanagawa".into(),
            fg: Color::rgb(0xdc, 0xd7, 0xba),
            bg: Color::rgb(0x1f, 0x22, 0x33),
            panel: Color::rgb(0x16, 0x16, 0x1e),
            accent: Color::rgb(0x7e, 0x9c, 0xd8), // crystalBlue
            cursor: Color::rgb(0xc8, 0xc0, 0x93),
            selection: Color::rgb(0x2d, 0x4f, 0x67),
        }
    }
    pub fn cyberpunk() -> Self {
        Self {
            name: "Cyberpunk".into(),
            fg: Color::rgb(0xe0, 0xe6, 0xed),
            bg: Color::rgb(0x0d, 0x0d, 0x1f),
            panel: Color::rgb(0x14, 0x14, 0x2e),
            accent: Color::rgb(0xf7, 0x25, 0x85), // hot pink
            cursor: Color::rgb(0x05, 0xff, 0xa1), // neon green
            selection: Color::rgb(0x2a, 0x21, 0x5c),
        }
    }
    pub fn solarized_light() -> Self {
        Self {
            name: "Solarized Light".into(),
            fg: Color::rgb(0x65, 0x7b, 0x83),
            bg: Color::rgb(0xfd, 0xf6, 0xe3),
            panel: Color::rgb(0xee, 0xe8, 0xd5),
            accent: Color::rgb(0x26, 0x8b, 0xd2),
            cursor: Color::rgb(0xcb, 0x4b, 0x16),
            selection: Color::rgb(0xd5, 0xd8, 0xaf),
        }
    }
    pub fn presets() -> Vec<Self> {
        vec![
            Self::dark(),
            Self::tokyo_night(),
            Self::catppuccin(),
            Self::dracula(),
            Self::gruvbox(),
            Self::one_dark(),
            Self::rose_pine(),
            Self::everforest(),
            Self::kanagawa(),
            Self::nord(),
            Self::monokai(),
            Self::cyberpunk(),
            Self::solarized_dark(),
            Self::light(),
            Self::solarized_light(),
        ]
    }
}

fn ansi_color(idx: u8) -> Color {
    match idx {
        0 => Color::rgb(0x3b, 0x42, 0x52),  // black
        1 => Color::rgb(0xbf, 0x61, 0x6a),  // red
        2 => Color::rgb(0xa3, 0xbe, 0x8c),  // green
        3 => Color::rgb(0xeb, 0xcb, 0x8b),  // yellow
        4 => Color::rgb(0x81, 0xa1, 0xc1),  // blue
        5 => Color::rgb(0xb4, 0x8e, 0xad),  // magenta
        6 => Color::rgb(0x88, 0xc0, 0xd0),  // cyan
        7 => Color::rgb(0xe5, 0xe9, 0xf0),  // white
        8 => Color::rgb(0x4c, 0x56, 0x6a),  // bright black
        9 => Color::rgb(0xbf, 0x61, 0x6a),  // bright red
        10 => Color::rgb(0xa3, 0xbe, 0x8c), // bright green
        11 => Color::rgb(0xeb, 0xcb, 0x8b), // bright yellow
        12 => Color::rgb(0x81, 0xa1, 0xc1), // bright blue
        13 => Color::rgb(0xb4, 0x8e, 0xad), // bright magenta
        14 => Color::rgb(0x8f, 0xbc, 0xbb), // bright cyan
        15 => Color::rgb(0xec, 0xef, 0xf4), // bright white
        // 256 color
        16..=231 => {
            let i = idx - 16;
            let r = (i / 36) % 6;
            let g = (i / 6) % 6;
            let b = i % 6;
            let to = |v: u8| if v == 0 { 0 } else { 55 + 40 * v };
            Color::rgb(to(r), to(g), to(b))
        }
        232..=255 => {
            let v = 8 + 10 * (idx - 232);
            Color::rgb(v, v, v)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub c: char,
    /// Zero-width mark attached to `c` (combining diacritic, variation
    /// selector, ZWJ...). `None` for ordinary cells. Only one mark is
    /// kept; further marks on the same base are dropped.
    pub combining: Option<char>,
    /// Printed while inside an OSC 133 prompt zone (between the A and B
    /// marks). Lets line selection exclude the prompt exactly instead
    /// of guessing where the command starts.
    pub prompt: bool,
    pub fg: Color,
    pub bg: Color,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub inverse: bool,
    pub width: u8,         // 1 = normal, 2 = wide lead, 0 = wide spacer
    pub hyperlink_id: u16, // 0 = none, 1..=N index + 1 into Terminal::hyperlinks
}

impl Default for Cell {
    fn default() -> Self {
        Self {
            c: ' ',
            combining: None,
            prompt: false,
            fg: DEFAULT_FG,
            bg: DEFAULT_BG,
            bold: false,
            dim: false,
            italic: false,
            underline: false,
            strikethrough: false,
            inverse: false,
            width: 1,
            hyperlink_id: 0,
        }
    }
}

impl Cell {
    /// Append this cell's base character plus its combining mark, if any.
    /// Used for rendering (so the backing font can position the mark) and
    /// for copying text (so decomposed sequences survive a round trip).
    pub fn push_text(&self, out: &mut String) {
        out.push(self.c);
        if let Some(mark) = self.combining {
            out.push(mark);
        }
    }

    pub fn effective_fg(&self) -> Color {
        let mut fg = if self.inverse { self.bg } else { self.fg };
        if self.dim {
            fg = Color::rgb(fg.r / 2, fg.g / 2, fg.b / 2);
        }
        if self.bold {
            fg = Color::rgb(
                fg.r.saturating_add(20),
                fg.g.saturating_add(20),
                fg.b.saturating_add(20),
            );
        }
        fg
    }
    pub fn effective_bg(&self) -> Color {
        if self.inverse {
            self.fg
        } else {
            self.bg
        }
    }
}

#[derive(Clone, Debug)]
pub struct Cursor {
    pub row: usize,
    pub col: usize,
    pub visible: bool,
}

impl Default for Cursor {
    fn default() -> Self {
        Self {
            row: 0,
            col: 0,
            visible: true,
        }
    }
}

#[derive(Clone, Debug)]
struct SavedCursor {
    row: usize,
    col: usize,
    fg: Color,
    bg: Color,
    bold: bool,
    dim: bool,
    italic: bool,
    underline: bool,
    strikethrough: bool,
    inverse: bool,
    dec_graphics: bool,
    in_prompt: bool,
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

    fn blank_cell(&self) -> Cell {
        Cell {
            c: ' ',
            combining: None,
            prompt: false,
            fg: self.default_fg,
            bg: self.default_bg,
            bold: false,
            dim: false,
            italic: false,
            underline: false,
            strikethrough: false,
            inverse: false,
            width: 1,
            hyperlink_id: 0,
        }
    }

    fn erase_cell(&self) -> Cell {
        Cell {
            c: ' ',
            combining: None,
            prompt: false,
            fg: self.default_fg,
            bg: self.bg, // BCE: use current bg
            bold: false,
            dim: false,
            italic: false,
            underline: false,
            strikethrough: false,
            inverse: false,
            width: 1,
            hyperlink_id: 0,
        }
    }

    fn blank_line(&self) -> Vec<Cell> {
        vec![self.blank_cell(); self.cols]
    }

    fn erase_line(&self) -> Vec<Cell> {
        vec![self.erase_cell(); self.cols]
    }

    pub fn resize(&mut self, cols: usize, rows: usize) {
        let cols = cols.max(2);
        let rows = rows.max(2);
        if cols == self.cols && rows == self.rows {
            return;
        }
        let blank = self.blank_cell();
        let mut new_screen = vec![vec![blank; cols]; rows];
        for r in 0..rows.min(self.rows) {
            for c in 0..cols.min(self.cols) {
                new_screen[r][c] = self.screen[r][c];
            }
            // Fix wide character cut in half at right edge
            if cols > 0 && new_screen[r][cols - 1].width == 2 {
                new_screen[r][cols - 1] = blank;
            }
        }
        self.screen = new_screen;
        if let Some(ref mut alt) = self.alt_screen {
            let old_cols = alt.first().map(|r| r.len()).unwrap_or(0);
            let mut new_alt = vec![vec![blank; cols]; rows];
            for r in 0..rows.min(alt.len()) {
                for c in 0..cols.min(old_cols) {
                    new_alt[r][c] = alt[r][c];
                }
                if cols > 0 && new_alt[r][cols - 1].width == 2 {
                    new_alt[r][cols - 1] = blank;
                }
            }
            *alt = new_alt;
        }
        self.cols = cols;
        self.rows = rows;
        self.scroll_top = 0;
        self.scroll_bottom = rows - 1;
        self.cursor.row = self.cursor.row.min(rows - 1);
        self.cursor.col = self.cursor.col.min(cols - 1);
        self.wrap_pending = false;
        self.sync_snapshot = None;
        self.synchronized_output = false;
        self.sync_started_at = None;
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

    fn current_cell(&self, c: char, width: u8) -> Cell {
        Cell {
            c,
            combining: None,
            prompt: self.in_prompt,
            fg: self.fg,
            bg: self.bg,
            bold: self.bold,
            dim: self.dim,
            italic: self.italic,
            underline: self.underline,
            strikethrough: self.strikethrough,
            inverse: self.inverse,
            width,
            hyperlink_id: self.current_hyperlink,
        }
    }

    fn newline(&mut self) {
        if self.cursor.row == self.scroll_bottom {
            self.scroll_up(1);
        } else if self.cursor.row + 1 < self.rows {
            self.cursor.row += 1;
        }
    }

    fn scroll_up(&mut self, n: usize) {
        let region_len = self
            .scroll_bottom
            .saturating_sub(self.scroll_top)
            .saturating_add(1)
            .min(self.rows);
        let n = n.min(region_len);
        for _ in 0..n {
            // Only archive into scrollback when the region is the whole screen;
            // a partial region (e.g. apt's DECSTBM reserving the bottom row for
            // its progress bar) must scroll on its own, leaving the rows below
            // `scroll_bottom` untouched.
            if self.scroll_top == 0
                && self.scroll_bottom + 1 == self.rows
                && self.alt_screen.is_none()
            {
                let line = self.screen.remove(0);
                self.scrollback.push_back(line);
                if self.scrollback.len() > self.max_scrollback {
                    self.scrollback.pop_front();
                    self.first_row += 1;
                } else if self.scroll_offset > 0 {
                    self.scroll_offset = (self.scroll_offset + 1).min(self.scrollback.len());
                }
                self.screen.push(self.erase_line());
            } else if self.scroll_top <= self.scroll_bottom && self.scroll_bottom < self.rows {
                self.screen.remove(self.scroll_top);
                self.screen.insert(self.scroll_bottom, self.erase_line());
            }
        }
    }

    fn scroll_down(&mut self, n: usize) {
        let region_len = self
            .scroll_bottom
            .saturating_sub(self.scroll_top)
            .saturating_add(1)
            .min(self.rows);
        let n = n.min(region_len);
        for _ in 0..n {
            if self.scroll_top <= self.scroll_bottom && self.scroll_bottom < self.rows {
                self.screen.remove(self.scroll_bottom);
                self.screen.insert(self.scroll_top, self.erase_line());
            }
        }
    }

    fn clear_wide_overlap(&mut self, row: usize, col: usize) {
        if row >= self.rows || col >= self.cols {
            return;
        }
        let cell = self.screen[row][col];
        if cell.width == 0 && col > 0 {
            // Overwriting continuation cell -> clear lead cell
            self.screen[row][col - 1] = self.erase_cell();
        } else if cell.width == 2 && col + 1 < self.cols {
            // Overwriting lead cell -> clear continuation cell
            self.screen[row][col + 1] = self.erase_cell();
        }
    }

    fn map_dec_graphics(&self, c: char) -> char {
        if !self.dec_graphics {
            return c;
        }
        match c {
            '`' => '◆',
            'a' => '▒',
            'f' => '°',
            'g' => '±',
            'j' => '┘',
            'k' => '┐',
            'l' => '┌',
            'm' => '└',
            'n' => '┼',
            'o' => '⎺',
            'p' => '⎻',
            'q' => '─',
            'r' => '⎼',
            's' => '⎽',
            't' => '├',
            'u' => '┤',
            'v' => '┴',
            'w' => '┬',
            'x' => '│',
            'y' => '≤',
            'z' => '≥',
            '{' => 'π',
            '|' => '≠',
            '}' => '£',
            '~' => '·',
            _ => c,
        }
    }

    /// Attach a zero-width mark (combining diacritic, variation selector,
    /// ZWJ...) to the cell just written, instead of dropping it. Without
    /// this, decomposed text renders without its accents and copied text
    /// loses them. Marks at line start, on blanks/spacers, or a second
    /// mark on the same base are dropped, as before.
    fn attach_zero_width(&mut self, mark: char) {
        let row = self.cursor.row.min(self.rows.saturating_sub(1));
        let mut col = if self.wrap_pending {
            self.cursor.col.min(self.cols.saturating_sub(1))
        } else if self.cursor.col > 0 {
            self.cursor.col - 1
        } else {
            return;
        };
        // After a wide character the cell before the cursor is its spacer;
        // the mark belongs on the wide lead cell one step further left.
        if self.screen[row][col].width == 0 && col > 0 {
            col -= 1;
        }
        let prev = &mut self.screen[row][col];
        if prev.width == 0 || prev.c == ' ' || prev.combining.is_some() {
            return;
        }
        prev.combining = Some(mark);
    }

    fn put_char(&mut self, raw_c: char) {
        let c = self.map_dec_graphics(raw_c);
        let w = match c.width() {
            Some(0) => {
                self.attach_zero_width(c);
                return;
            }
            None => return, // control characters never reach print()
            Some(w) => w.min(2),
        };
        self.last_char = Some(c);

        if w == 2 && self.cols >= 2 {
            if self.wrap_pending {
                if self.auto_wrap {
                    self.cursor.col = 0;
                    self.newline();
                }
                self.wrap_pending = false;
            } else if self.cursor.col + 1 >= self.cols {
                if self.auto_wrap {
                    let row = self.cursor.row.min(self.rows - 1);
                    let col = self.cursor.col.min(self.cols - 1);
                    self.clear_wide_overlap(row, col);
                    self.screen[row][col] = self.erase_cell();
                    self.cursor.col = 0;
                    self.newline();
                } else {
                    // DECAWM off: keep cursor at last column and overwrite there.
                    // A wide char can't fit in the last column, so replace it with a space.
                    let row = self.cursor.row.min(self.rows - 1);
                    let col = self.cursor.col.min(self.cols - 1);
                    self.clear_wide_overlap(row, col);
                    let mut sp = self.current_cell(' ', 1);
                    sp.c = ' ';
                    sp.width = 1;
                    self.screen[row][col] = sp;
                    self.cursor.col = col;
                    return;
                }
            }
            let row = self.cursor.row.min(self.rows - 1);
            let col = self.cursor.col.min(self.cols - 2);
            self.clear_wide_overlap(row, col);
            self.clear_wide_overlap(row, col + 1);
            self.screen[row][col] = self.current_cell(c, 2);
            let mut spacer = self.current_cell(' ', 0);
            spacer.c = ' ';
            spacer.width = 0;
            self.screen[row][col + 1] = spacer;
            if col + 2 >= self.cols {
                self.cursor.col = self.cols - 1;
                self.wrap_pending = self.auto_wrap;
            } else {
                self.cursor.col = col + 2;
            }
        } else {
            if self.wrap_pending {
                if self.auto_wrap {
                    self.cursor.col = 0;
                    self.newline();
                }
                // DECAWM off: overwrite the last column.
                self.wrap_pending = false;
            }
            let row = self.cursor.row.min(self.rows - 1);
            let col = self.cursor.col.min(self.cols - 1);
            // When DECAWM is off and we're at the right margin, keep overwriting
            // the last column instead of dropping characters.
            if !self.auto_wrap && self.cursor.col + 1 >= self.cols {
                self.clear_wide_overlap(row, col);
                self.screen[row][col] = self.current_cell(c, 1);
                self.cursor.col = col;
                return;
            }
            self.clear_wide_overlap(row, col);
            self.screen[row][col] = self.current_cell(c, 1);
            if col + 1 >= self.cols {
                self.cursor.col = col;
                self.wrap_pending = self.auto_wrap;
            } else {
                self.cursor.col = col + 1;
            }
        }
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

    pub fn clear(&mut self) {
        let blank = self.blank_cell();
        self.screen = vec![vec![blank; self.cols]; self.rows];
        self.invalidate_rows();
        self.scrollback.clear();
        self.cursor.row = 0;
        self.cursor.col = 0;
        self.wrap_pending = false;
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

    fn make_saved_cursor(&self) -> SavedCursor {
        SavedCursor {
            row: self.cursor.row,
            col: self.cursor.col,
            fg: self.fg,
            bg: self.bg,
            bold: self.bold,
            dim: self.dim,
            italic: self.italic,
            underline: self.underline,
            strikethrough: self.strikethrough,
            inverse: self.inverse,
            dec_graphics: self.dec_graphics,
            in_prompt: self.in_prompt,
        }
    }

    fn apply_saved_cursor(&mut self, s: SavedCursor) {
        self.cursor.row = s.row.min(self.rows.saturating_sub(1));
        self.cursor.col = s.col.min(self.cols.saturating_sub(1));
        self.fg = s.fg;
        self.bg = s.bg;
        self.bold = s.bold;
        self.dim = s.dim;
        self.italic = s.italic;
        self.underline = s.underline;
        self.strikethrough = s.strikethrough;
        self.inverse = s.inverse;
        self.dec_graphics = s.dec_graphics;
        self.in_prompt = s.in_prompt;
        self.wrap_pending = false;
    }

    fn save_cursor(&mut self) {
        let s = self.make_saved_cursor();
        if self.alt_screen.is_some() {
            self.saved_alt = Some(s);
        } else {
            self.saved = Some(s);
        }
    }

    fn restore_cursor(&mut self) {
        let s = if self.alt_screen.is_some() {
            self.saved_alt.clone()
        } else {
            self.saved.clone()
        };
        if let Some(s) = s {
            self.apply_saved_cursor(s);
        }
    }

    fn enter_alt_screen(&mut self, save_cursor: bool) {
        if save_cursor {
            self.saved = Some(self.make_saved_cursor());
        }
        if self.alt_screen.is_none() {
            let blank = self.blank_cell();
            let old_screen =
                std::mem::replace(&mut self.screen, vec![vec![blank; self.cols]; self.rows]);
            self.invalidate_rows();
            self.alt_screen = Some(old_screen);
            self.alt_cursor = Some(self.cursor.clone());
            self.alt_scrollback = Some(std::mem::take(&mut self.scrollback));
            self.cursor.row = 0;
            self.cursor.col = 0;
            self.scroll_top = 0;
            self.scroll_bottom = self.rows.saturating_sub(1);
            self.wrap_pending = false;
            // Alt-screen output is not a shell prompt, whatever zone the
            // shell was in when the TUI started.
            self.in_prompt = false;
            self.scroll_offset = 0;
        }
    }

    fn leave_alt_screen(&mut self, restore_cursor: bool) {
        if let Some(screen) = self.alt_screen.take() {
            self.invalidate_rows();
            self.screen = screen;
            if let Some(c) = self.alt_cursor.take() {
                self.cursor = c;
            }
            if let Some(sb) = self.alt_scrollback.take() {
                self.scrollback = sb;
            }
            self.scroll_top = 0;
            self.scroll_bottom = self.rows.saturating_sub(1);
            self.wrap_pending = false;
            self.scroll_offset = 0;
            self.kitty_stack_alt.clear();
        }
        if restore_cursor {
            if let Some(s) = self.saved.clone() {
                self.apply_saved_cursor(s);
            }
        }
    }
}

struct Performer<'a> {
    t: &'a mut Terminal,
}

impl<'a> Performer<'a> {
    fn csi_param(params: &Params, idx: usize, default: usize) -> usize {
        params
            .iter()
            .nth(idx)
            .and_then(|p| p.first().copied())
            .map(|v| v as usize)
            .filter(|v| *v != 0)
            .unwrap_or(default)
    }
    fn csi_param0(params: &Params, idx: usize, default: usize) -> usize {
        params
            .iter()
            .nth(idx)
            .and_then(|p| p.first().copied())
            .map(|v| v as usize)
            .unwrap_or(default)
    }

    fn dec_mode_status(&self, mode: u16) -> u8 {
        match mode {
            1 => if self.t.application_cursor { 1 } else { 2 },
            7 => if self.t.auto_wrap { 1 } else { 2 },
            12 => 2,
            25 => if self.t.cursor.visible { 1 } else { 2 },
            47 | 1047 | 1049 => if self.t.alt_screen.is_some() { 1 } else { 2 },
            9 => if self.t.mouse_mode == MouseMode::X10 { 1 } else { 2 },
            1000 => if self.t.mouse_mode == MouseMode::Normal { 1 } else { 2 },
            1002 => if self.t.mouse_mode == MouseMode::ButtonEvent { 1 } else { 2 },
            1003 => if self.t.mouse_mode == MouseMode::AnyEvent { 1 } else { 2 },
            1004 => if self.t.focus_reporting { 1 } else { 2 },
            1005 => if self.t.mouse_encoding == MouseEncoding::Utf8 { 1 } else { 2 },
            1006 => if self.t.mouse_encoding == MouseEncoding::Sgr { 1 } else { 2 },
            1007 => if self.t.alternate_scroll { 1 } else { 2 },
            1015 => if self.t.mouse_encoding == MouseEncoding::Urxvt { 1 } else { 2 },
            2004 => if self.t.bracketed_paste { 1 } else { 2 },
            2026 => if self.t.synchronized_output { 1 } else { 2 },
            2031 => if self.t.color_scheme_reporting { 1 } else { 2 },
            _ => 0,
        }
    }
}

impl<'a> Perform for Performer<'a> {
    fn print(&mut self, c: char) {
        self.t.put_char(c);
    }

    fn execute(&mut self, byte: u8) {
        match byte {
            b'\n' | 0x0b | 0x0c => {
                // LF / VT / FF
                self.t.wrap_pending = false;
                self.t.newline();
            }
            b'\r' => {
                self.t.cursor.col = 0;
                self.t.wrap_pending = false;
            }
            b'\x08' => {
                // BS
                if self.t.wrap_pending {
                    self.t.wrap_pending = false;
                } else {
                    self.t.cursor.col = self.t.cursor.col.saturating_sub(1);
                }
            }
            b'\t' => {
                self.t.wrap_pending = false;
                let next = (self.t.cursor.col / 8 + 1) * 8;
                self.t.cursor.col = next.min(self.t.cols - 1);
            }
            0x07 => { /* BEL - ignore */ }
            _ => {}
        }
    }

    fn hook(&mut self, _params: &Params, _intermediates: &[u8], _ignore: bool, _action: char) {}
    fn put(&mut self, _byte: u8) {}
    fn unhook(&mut self) {}

    fn osc_dispatch(&mut self, params: &[&[u8]], bell_terminated: bool) {
        if params.is_empty() {
            return;
        }
        let term_seq = if bell_terminated { "\x07" } else { "\x1b\\" };
        match params[0] {
            b"0" | b"2" => {
                if let Some(title) = params.get(1) {
                    if let Ok(s) = std::str::from_utf8(title) {
                        self.t.title = s.to_string();
                        self.t.has_osc_title = !s.trim().is_empty();
                    }
                }
            }
            b"7" => {
                // OSC 7 ; file://host/path — shell reports its working directory
                if let Some(uri) = params.get(1) {
                    if let Ok(uri) = std::str::from_utf8(uri) {
                        if let Some(path) = parse_file_uri(uri) {
                            self.t.cwd = Some(path);
                        }
                    }
                }
            }
            b"9" => {
                // OSC 9 ; 9 ; path — ConEmu/Windows Terminal cwd notification
                // (the sequence PowerShell hooks emit on Windows; passes ConPTY)
                if params.len() >= 3 && params[1] == b"9" {
                    if let Ok(path) = std::str::from_utf8(params[2]) {
                        let path = path.trim().trim_matches('"');
                        if !path.is_empty() {
                            self.t.cwd = Some(path.to_string());
                        }
                    }
                }
            }
            b"8" => {
                // OSC 8 ; params ; uri
                if let Some(uri_bytes) = params.get(2) {
                    if let Ok(uri) = std::str::from_utf8(uri_bytes) {
                        if uri.is_empty() {
                            self.t.current_hyperlink = 0;
                        } else if let Some(pos) =
                            self.t.hyperlinks.iter().position(|u| u == uri)
                        {
                            // Known URI: always resolvable, capacity aside.
                            self.t.current_hyperlink = (pos + 1) as u16;
                        } else if self.t.hyperlinks.len() < 4096 {
                            self.t.hyperlinks.push(uri.to_string());
                            self.t.current_hyperlink = self.t.hyperlinks.len() as u16;
                        } else {
                            // Table full and the URI is new: print the cells
                            // unlinked instead of misattributing the previous
                            // hyperlink id to them.
                            self.t.current_hyperlink = 0;
                        }
                    }
                } else {
                    self.t.current_hyperlink = 0;
                }
            }
            b"10" => {
                if params.get(1).copied() == Some(b"?".as_slice()) {
                    let c = self.t.default_fg;
                    let r = (c.r as u16) * 0x0101;
                    let g = (c.g as u16) * 0x0101;
                    let b = (c.b as u16) * 0x0101;
                    let resp = format!("\x1b]10;rgb:{r:04x}/{g:04x}/{b:04x}{term_seq}");
                    self.t.responses.push(resp.into_bytes());
                }
            }
            b"11" => {
                if params.get(1).copied() == Some(b"?".as_slice()) {
                    let c = self.t.default_bg;
                    let r = (c.r as u16) * 0x0101;
                    let g = (c.g as u16) * 0x0101;
                    let b = (c.b as u16) * 0x0101;
                    let resp = format!("\x1b]11;rgb:{r:04x}/{g:04x}/{b:04x}{term_seq}");
                    self.t.responses.push(resp.into_bytes());
                }
            }
            b"133" => {
                // OSC 133 semantic prompt zones (FinalTerm): A = prompt
                // start, B = prompt end / command start, C = output
                // start, D = command finished. Any extra params
                // (aid=..., cl=m) are ignored.
                match params.get(1).copied() {
                    Some(b"A") => self.t.in_prompt = true,
                    Some(b"B") | Some(b"C") | Some(b"D") => self.t.in_prompt = false,
                    _ => {}
                }
            }
            b"52" => {
                // OSC 52 ; selection ; base64-data (write-only; never respond to '?')
                if let Some(data) = params.get(2) {
                    if *data != b"?" && !data.is_empty() && data.len() <= 2 * 1024 * 1024 {
                        if let Some(decoded) = decode_base64(data) {
                            if let Ok(text) = String::from_utf8(decoded) {
                                if !text.is_empty() {
                                    self.t.clipboard_writes.push(text);
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn csi_dispatch(&mut self, params: &Params, intermediates: &[u8], _ignore: bool, action: char) {
        let p = |idx: usize, def: usize| Self::csi_param(params, idx, def);
        let p0 = |idx: usize, def: usize| Self::csi_param0(params, idx, def);
        let private = intermediates.contains(&b'?');
        match action {
            'A' | 'k' => {
                // CUU / VPB
                let n = p(0, 1);
                self.t.cursor.row = self.t.cursor.row.saturating_sub(n);
                self.t.wrap_pending = false;
            }
            'B' | 'e' => {
                // CUD / VPR
                let n = p(0, 1);
                self.t.cursor.row = (self.t.cursor.row + n).min(self.t.rows - 1);
                self.t.wrap_pending = false;
            }
            'C' | 'a' => {
                // CUF / HPR
                let n = p(0, 1);
                self.t.cursor.col = (self.t.cursor.col + n).min(self.t.cols - 1);
                self.t.wrap_pending = false;
            }
            'D' | 'j' => {
                // CUB / HPB
                let n = p(0, 1);
                self.t.cursor.col = self.t.cursor.col.saturating_sub(n);
                self.t.wrap_pending = false;
            }
            'E' => {
                // CNL
                let n = p(0, 1);
                self.t.cursor.row = (self.t.cursor.row + n).min(self.t.rows - 1);
                self.t.cursor.col = 0;
                self.t.wrap_pending = false;
            }
            'F' => {
                // CPL
                let n = p(0, 1);
                self.t.cursor.row = self.t.cursor.row.saturating_sub(n);
                self.t.cursor.col = 0;
                self.t.wrap_pending = false;
            }
            'G' | '`' => {
                // CHA / HPA
                let n = p(0, 1);
                self.t.cursor.col = n.saturating_sub(1).min(self.t.cols - 1);
                self.t.wrap_pending = false;
            }
            'H' | 'f' => {
                // CUP
                let row = p(0, 1).saturating_sub(1).min(self.t.rows - 1);
                let col = p(1, 1).saturating_sub(1).min(self.t.cols - 1);
                self.t.cursor.row = row;
                self.t.cursor.col = col;
                self.t.wrap_pending = false;
            }
            'I' => {
                // CHT (forward tab stops)
                let n = p(0, 1);
                let mut col = self.t.cursor.col;
                for _ in 0..n {
                    col = ((col / 8) + 1) * 8;
                    if col >= self.t.cols - 1 {
                        col = self.t.cols - 1;
                        break;
                    }
                }
                self.t.cursor.col = col;
                self.t.wrap_pending = false;
            }
            'Z' => {
                // CBT (backward tab stops)
                let n = p(0, 1);
                let mut col = self.t.cursor.col;
                for _ in 0..n {
                    if col == 0 {
                        break;
                    }
                    col = ((col - 1) / 8) * 8;
                }
                self.t.cursor.col = col;
                self.t.wrap_pending = false;
            }
            'b' => {
                // REP (repeat preceding graphic character)
                if let Some(ch) = self.t.last_char {
                    let n = p(0, 1).min(self.t.cols * self.t.rows);
                    for _ in 0..n {
                        self.t.put_char(ch);
                    }
                }
            }
            'J' => {
                // ED
                let mode = p0(0, 0);
                let row = self.t.cursor.row.min(self.t.rows - 1);
                let col = self.t.cursor.col.min(self.t.cols - 1);
                let erase = self.t.erase_cell();
                match mode {
                    0 => {
                        for c in col..self.t.cols {
                            self.t.clear_wide_overlap(row, c);
                            self.t.screen[row][c] = erase;
                        }
                        for r in (row + 1)..self.t.rows {
                            self.t.screen[r] = self.t.erase_line();
                        }
                    }
                    1 => {
                        for r in 0..row {
                            self.t.screen[r] = self.t.erase_line();
                        }
                        for c in 0..=col {
                            self.t.clear_wide_overlap(row, c);
                            self.t.screen[row][c] = erase;
                        }
                    }
                    2 | 3 => {
                        for r in 0..self.t.rows {
                            self.t.screen[r] = self.t.erase_line();
                        }
                        // The cleared screen is the live view: return there
                        // even if the user was scrolled up in the history.
                        self.t.scroll_offset = 0;
                        if mode == 3 {
                            self.t.invalidate_rows();
                            self.t.scrollback.clear();
                        }
                    }
                    _ => {}
                }
                self.t.wrap_pending = false;
            }
            'K' => {
                // EL
                let mode = p0(0, 0);
                let row = self.t.cursor.row.min(self.t.rows - 1);
                let col = self.t.cursor.col.min(self.t.cols - 1);
                let erase = self.t.erase_cell();
                match mode {
                    0 => {
                        for c in col..self.t.cols {
                            self.t.clear_wide_overlap(row, c);
                            self.t.screen[row][c] = erase;
                        }
                    }
                    1 => {
                        for c in 0..=col {
                            self.t.clear_wide_overlap(row, c);
                            self.t.screen[row][c] = erase;
                        }
                    }
                    2 => {
                        for c in 0..self.t.cols {
                            self.t.clear_wide_overlap(row, c);
                            self.t.screen[row][c] = erase;
                        }
                    }
                    _ => {}
                }
            }
            'X' => {
                // ECH (erase n chars at cursor without moving cursor)
                let n = p(0, 1);
                let row = self.t.cursor.row.min(self.t.rows - 1);
                let col = self.t.cursor.col.min(self.t.cols - 1);
                let erase = self.t.erase_cell();
                for c in col..(col + n).min(self.t.cols) {
                    self.t.clear_wide_overlap(row, c);
                    self.t.screen[row][c] = erase;
                }
            }
            'L' => {
                // IL
                let row = self.t.cursor.row;
                if row >= self.t.scroll_top
                    && row <= self.t.scroll_bottom
                    && self.t.scroll_bottom < self.t.rows
                {
                    let n = p(0, 1).min(self.t.scroll_bottom - row + 1);
                    for _ in 0..n {
                        self.t.screen.remove(self.t.scroll_bottom);
                        self.t.screen.insert(row, self.t.erase_line());
                    }
                }
            }
            'M' => {
                // DL
                let row = self.t.cursor.row;
                if row >= self.t.scroll_top
                    && row <= self.t.scroll_bottom
                    && self.t.scroll_bottom < self.t.rows
                {
                    let n = p(0, 1).min(self.t.scroll_bottom - row + 1);
                    for _ in 0..n {
                        self.t.screen.remove(row);
                        self.t
                            .screen
                            .insert(self.t.scroll_bottom, self.t.erase_line());
                    }
                }
            }
            'P' => {
                // DCH
                let row = self.t.cursor.row.min(self.t.rows - 1);
                let col = self.t.cursor.col.min(self.t.cols - 1);
                let n = p(0, 1).min(self.t.cols.saturating_sub(col));
                let erase = self.t.erase_cell();
                for _ in 0..n {
                    self.t.clear_wide_overlap(row, col);
                    self.t.screen[row].remove(col);
                    self.t.screen[row].push(erase);
                }
            }
            '@' => {
                // ICH
                let row = self.t.cursor.row.min(self.t.rows - 1);
                let col = self.t.cursor.col.min(self.t.cols - 1);
                let n = p(0, 1).min(self.t.cols.saturating_sub(col));
                let erase = self.t.erase_cell();
                for _ in 0..n {
                    self.t.screen[row].pop();
                    self.t.screen[row].insert(col, erase);
                }
            }
            'S' => {
                // SU
                let n = p(0, 1);
                self.t.scroll_up(n);
            }
            'T' => {
                // SD
                let n = p(0, 1);
                self.t.scroll_down(n);
            }
            'd' => {
                // VPA
                let row = p(0, 1).saturating_sub(1).min(self.t.rows - 1);
                self.t.cursor.row = row;
                self.t.wrap_pending = false;
            }
            'r' => {
                // DECSTBM
                if intermediates.is_empty() {
                    let top = p(0, 1).saturating_sub(1);
                    let bottom = p(1, self.t.rows).saturating_sub(1).min(self.t.rows - 1);
                    // top == bottom is a valid 1-line region (some TUIs/
                    // progress UIs use it). Rejecting it made LF inside the
                    // region scroll the whole screen instead.
                    if top <= bottom {
                        self.t.scroll_top = top;
                        self.t.scroll_bottom = bottom;
                    }
                    self.t.cursor.row = 0;
                    self.t.cursor.col = 0;
                    self.t.wrap_pending = false;
                }
            }
            'm' => {
                if intermediates == b">" {
                    // modifyOtherKeys: CSI > 4 ; level m
                    if p0(0, 0) == 4 {
                        self.t.modify_other_keys = p0(1, 0) as u8;
                    }
                } else if intermediates.is_empty() {
                    self.handle_sgr(params);
                }
            }
            's' => {
                if intermediates.is_empty() {
                    self.t.save_cursor();
                }
            }
            'u' => {
                match intermediates {
                    b"?" => {
                        // Kitty keyboard protocol query
                        let flags = self.t.kitty_flags();
                        self.t
                            .responses
                            .push(format!("\x1b[?{flags}u").into_bytes());
                    }
                    b">" => {
                        // Push kitty keyboard flags
                        let flags = p0(0, 0) as u16;
                        let stack = self.t.kitty_stack_mut();
                        if stack.len() >= 64 {
                            stack.remove(0);
                        }
                        stack.push(flags);
                    }
                    b"<" => {
                        // Pop kitty keyboard flags
                        let count = p(0, 1);
                        let stack = self.t.kitty_stack_mut();
                        for _ in 0..count {
                            if stack.pop().is_none() {
                                break;
                            }
                        }
                    }
                    b"=" => {
                        // Set kitty keyboard flags: CSI = flags ; mode u
                        let flags = p0(0, 0) as u16;
                        let mode = p(1, 1);
                        let stack = self.t.kitty_stack_mut();
                        let cur = stack.last().copied().unwrap_or(0);
                        let new_flags = match mode {
                            1 => flags,
                            2 => cur | flags,
                            3 => cur & !flags,
                            _ => cur,
                        };
                        if let Some(top) = stack.last_mut() {
                            *top = new_flags;
                        } else {
                            stack.push(new_flags);
                        }
                    }
                    b"" => {
                        self.t.restore_cursor();
                    }
                    _ => {}
                }
            }
            'q' => {
                if intermediates == b" " {
                    // DECSCUSR: CSI Ps SP q
                    self.t.cursor_shape = match p0(0, 0) {
                        3 | 4 => CursorShape::Underline,
                        5 | 6 => CursorShape::Bar,
                        _ => CursorShape::Block,
                    };
                } else if intermediates == b">" {
                    // XTVERSION: CSI > q
                    let ver = env!("CARGO_PKG_VERSION");
                    self.t
                        .responses
                        .push(format!("\x1bP>|Glyph Terminal {ver}\x1b\\").into_bytes());
                }
            }
            'p' => {
                if intermediates == b"?$" {
                    // DECRQM: CSI ? Pd $ p
                    let mode = p0(0, 0) as u16;
                    let status = self.dec_mode_status(mode);
                    self.t
                        .responses
                        .push(format!("\x1b[?{mode};{status}$y").into_bytes());
                }
            }
            'h' | 'l' => {
                if private {
                    let set = action == 'h';
                    for group in params.iter() {
                        for &v in group.iter() {
                            match v {
                                1 => self.t.application_cursor = set,
                                7 => self.t.auto_wrap = set,
                                9 => {
                                    self.t.mouse_mode = if set {
                                        MouseMode::X10
                                    } else {
                                        MouseMode::None
                                    };
                                }
                                25 => self.t.cursor.visible = set,
                                47 | 1047 => {
                                    if set {
                                        self.t.enter_alt_screen(false);
                                    } else {
                                        self.t.leave_alt_screen(false);
                                    }
                                }
                                1049 => {
                                    if set {
                                        self.t.enter_alt_screen(true);
                                    } else {
                                        self.t.leave_alt_screen(true);
                                    }
                                }
                                1000 => {
                                    self.t.mouse_mode = if set {
                                        MouseMode::Normal
                                    } else {
                                        MouseMode::None
                                    };
                                }
                                1002 => {
                                    self.t.mouse_mode = if set {
                                        MouseMode::ButtonEvent
                                    } else {
                                        MouseMode::None
                                    };
                                }
                                1003 => {
                                    self.t.mouse_mode = if set {
                                        MouseMode::AnyEvent
                                    } else {
                                        MouseMode::None
                                    };
                                }
                                1004 => self.t.focus_reporting = set,
                                1005 => {
                                    self.t.mouse_encoding = if set {
                                        MouseEncoding::Utf8
                                    } else {
                                        MouseEncoding::Default
                                    };
                                }
                                1006 => {
                                    self.t.mouse_encoding = if set {
                                        MouseEncoding::Sgr
                                    } else {
                                        MouseEncoding::Default
                                    };
                                }
                                1007 => self.t.alternate_scroll = set,
                                1015 => {
                                    self.t.mouse_encoding = if set {
                                        MouseEncoding::Urxvt
                                    } else {
                                        MouseEncoding::Default
                                    };
                                }
                                2004 => self.t.bracketed_paste = set,
                                2026 => {
                                    if set && !self.t.synchronized_output {
                                        self.t.sync_snapshot = Some((
                                            self.t.screen.clone(),
                                            self.t.cursor.clone(),
                                            self.t.cols,
                                            self.t.rows,
                                        ));
                                        self.t.synchronized_output = true;
                                        self.t.sync_started_at = Some(Instant::now());
                                    } else if !set && self.t.synchronized_output {
                                        self.t.synchronized_output = false;
                                        self.t.sync_snapshot = None;
                                        self.t.sync_started_at = None;
                                    }
                                }
                                2031 => self.t.color_scheme_reporting = set,
                                _ => {}
                            }
                        }
                    }
                }
            }
            'n' => {
                let v = p0(0, 0);
                if private {
                    match v {
                        6 => {
                            let resp = format!(
                                "\x1b[?{};{}R",
                                self.t.cursor.row + 1,
                                self.t.cursor.col + 1
                            );
                            self.t.responses.push(resp.into_bytes());
                        }
                        996 => {
                            let code = if self.t.is_light_theme { 2 } else { 1 };
                            self.t
                                .responses
                                .push(format!("\x1b[?997;{code}n").into_bytes());
                        }
                        _ => {}
                    }
                } else if v == 6 {
                    let resp =
                        format!("\x1b[{};{}R", self.t.cursor.row + 1, self.t.cursor.col + 1);
                    self.t.responses.push(resp.into_bytes());
                } else if v == 5 {
                    self.t.responses.push(b"\x1b[0n".to_vec());
                }
            }
            'c' => {
                if intermediates.is_empty() {
                    // DA1: VT220 with ANSI color
                    self.t.responses.push(b"\x1b[?62;22c".to_vec());
                } else if intermediates == b">" {
                    // DA2
                    self.t.responses.push(b"\x1b[>0;10;1c".to_vec());
                }
            }
            't' => {
                if intermediates.is_empty() {
                    match p0(0, 0) {
                        14 => {
                            let w = self.t.cols as u32 * self.t.cell_pixel_w as u32;
                            let h = self.t.rows as u32 * self.t.cell_pixel_h as u32;
                            self.t
                                .responses
                                .push(format!("\x1b[4;{h};{w}t").into_bytes());
                        }
                        16 => {
                            self.t.responses.push(
                                format!(
                                    "\x1b[6;{};{}t",
                                    self.t.cell_pixel_h, self.t.cell_pixel_w
                                )
                                .into_bytes(),
                            );
                        }
                        18 => {
                            self.t
                                .responses
                                .push(format!("\x1b[8;{};{}t", self.t.rows, self.t.cols).into_bytes());
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    fn esc_dispatch(&mut self, intermediates: &[u8], _ignore: bool, byte: u8) {
        match (intermediates, byte) {
            (b"", b'7') => self.t.save_cursor(),
            (b"", b'8') => self.t.restore_cursor(),
            (b"", b'M') => {
                // RI reverse index
                if self.t.cursor.row == self.t.scroll_top {
                    self.t.scroll_down(1);
                } else {
                    self.t.cursor.row = self.t.cursor.row.saturating_sub(1);
                }
                self.t.wrap_pending = false;
            }
            (b"", b'D') => {
                // IND
                self.t.wrap_pending = false;
                self.t.newline();
            }
            (b"", b'E') => {
                // NEL
                self.t.wrap_pending = false;
                self.t.cursor.col = 0;
                self.t.newline();
            }
            (b"(", b'0') => {
                self.t.dec_graphics = true;
            }
            (b"(", b'B') => {
                self.t.dec_graphics = false;
            }
            (b"", b'c') => {
                // RIS reset (preserve theme colors & max_scrollback & pixel dims)
                let cols = self.t.cols;
                let rows = self.t.rows;
                let default_fg = self.t.default_fg;
                let default_bg = self.t.default_bg;
                let is_light = self.t.is_light_theme;
                let max_sb = self.t.max_scrollback;
                let cw = self.t.cell_pixel_w;
                let ch = self.t.cell_pixel_h;
                let mut fresh = Terminal::new(cols, rows);
                fresh.default_fg = default_fg;
                fresh.default_bg = default_bg;
                fresh.fg = default_fg;
                fresh.bg = default_bg;
                fresh.is_light_theme = is_light;
                fresh.max_scrollback = max_sb;
                fresh.cell_pixel_w = cw;
                fresh.cell_pixel_h = ch;
                fresh.first_row = self.t.live_top();
                fresh.clear();
                *self.t = fresh;
            }
            _ => {}
        }
    }
}

impl<'a> Performer<'a> {
    fn parse_extended_color(sub: &[u16]) -> Option<Color> {
        // Parameters above the representable range are clamped (u16 -> u8
        // truncation turned 38;5;256 into color 0).
        let clamp = |v: u16| -> u8 { v.min(255) as u8 };
        match sub.first().copied() {
            Some(5) => sub.get(1).map(|&n| ansi_color(clamp(n))),
            Some(2) => {
                // Colon form may include colorspace ID: [2, cs, r, g, b] or [2, r, g, b]
                if sub.len() >= 5 {
                    Some(Color::rgb(clamp(sub[2]), clamp(sub[3]), clamp(sub[4])))
                } else if sub.len() >= 4 {
                    Some(Color::rgb(clamp(sub[1]), clamp(sub[2]), clamp(sub[3])))
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn handle_sgr(&mut self, params: &Params) {
        let groups: Vec<&[u16]> = params.iter().collect();
        if groups.is_empty() {
            self.reset_sgr();
            return;
        }
        let mut i = 0;
        while i < groups.len() {
            let g = groups[i];
            let v = g.first().copied().unwrap_or(0);
            if g.len() > 1 {
                // Colon-separated subparameters (e.g. 38:2::r:g:b, 4:3, 58:2::r:g:b)
                match v {
                    4 => {
                        let sub = g[1];
                        self.t.underline = sub != 0;
                    }
                    38 => {
                        if let Some(c) = Self::parse_extended_color(&g[1..]) {
                            self.t.fg = c;
                        }
                    }
                    48 => {
                        if let Some(c) = Self::parse_extended_color(&g[1..]) {
                            self.t.bg = c;
                        }
                    }
                    58 => { /* underline color - consume cleanly without corrupting styles */ }
                    _ => {}
                }
                i += 1;
                continue;
            }

            match v {
                0 => self.reset_sgr(),
                1 => self.t.bold = true,
                2 => self.t.dim = true,
                3 => self.t.italic = true,
                4 | 21 => self.t.underline = true,
                7 => self.t.inverse = true,
                9 => self.t.strikethrough = true,
                22 => {
                    self.t.bold = false;
                    self.t.dim = false;
                }
                23 => self.t.italic = false,
                24 => self.t.underline = false,
                27 => self.t.inverse = false,
                29 => self.t.strikethrough = false,
                30..=37 => self.t.fg = ansi_color((v - 30) as u8),
                38 => {
                    let kind = groups.get(i + 1).and_then(|p| p.first().copied());
                    if kind == Some(5) {
                        if let Some(n) = groups.get(i + 2).and_then(|p| p.first().copied()) {
                            self.t.fg = ansi_color(n as u8);
                            i += 2;
                        }
                    } else if kind == Some(2) {
                        let r = groups.get(i + 2).and_then(|p| p.first().copied()).unwrap_or(0) as u8;
                        let g = groups.get(i + 3).and_then(|p| p.first().copied()).unwrap_or(0) as u8;
                        let b = groups.get(i + 4).and_then(|p| p.first().copied()).unwrap_or(0) as u8;
                        self.t.fg = Color::rgb(r, g, b);
                        i += 4;
                    }
                }
                39 => self.t.fg = self.t.default_fg,
                40..=47 => self.t.bg = ansi_color((v - 40) as u8),
                48 => {
                    let kind = groups.get(i + 1).and_then(|p| p.first().copied());
                    if kind == Some(5) {
                        if let Some(n) = groups.get(i + 2).and_then(|p| p.first().copied()) {
                            self.t.bg = ansi_color(n as u8);
                            i += 2;
                        }
                    } else if kind == Some(2) {
                        let r = groups.get(i + 2).and_then(|p| p.first().copied()).unwrap_or(0) as u8;
                        let g = groups.get(i + 3).and_then(|p| p.first().copied()).unwrap_or(0) as u8;
                        let b = groups.get(i + 4).and_then(|p| p.first().copied()).unwrap_or(0) as u8;
                        self.t.bg = Color::rgb(r, g, b);
                        i += 4;
                    }
                }
                49 => self.t.bg = self.t.default_bg,
                58 => {
                    // Semicolon underline color: skip params cleanly
                    let kind = groups.get(i + 1).and_then(|p| p.first().copied());
                    if kind == Some(5) {
                        i += 2;
                    } else if kind == Some(2) {
                        i += 4;
                    }
                }
                59 => { /* reset underline color */ }
                90..=97 => self.t.fg = ansi_color((v - 90 + 8) as u8),
                100..=107 => self.t.bg = ansi_color((v - 100 + 8) as u8),
                _ => {}
            }
            i += 1;
        }
    }

    fn reset_sgr(&mut self) {
        self.t.fg = self.t.default_fg;
        self.t.bg = self.t.default_bg;
        self.t.bold = false;
        self.t.dim = false;
        self.t.italic = false;
        self.t.underline = false;
        self.t.strikethrough = false;
        self.t.inverse = false;
    }
}

/// Parses an OSC 7 `file://` URI into a native filesystem path.
/// Windows: `file:///C:/Users/x` -> `C:\Users\x`, `file://host/share/x` ->
/// `\\host\share\x`. Unix: POSIX separators are preserved (`file:///a/b` ->
/// `/a/b`, `localhost` authority accepted, remote authorities rejected).
fn parse_file_uri(uri: &str) -> Option<String> {
    let rest = uri.strip_prefix("file://")?;
    let idx = rest.find('/')?;
    let host = &rest[..idx];
    let path = percent_decode(&rest[idx..]);
    let body = path.strip_prefix('/').unwrap_or(&path);
    if body.is_empty() {
        return None;
    }
    #[cfg(windows)]
    {
        let converted = if host.is_empty() || (body.len() >= 2 && body.as_bytes()[1] == b':') {
            // Local drive path (C:/Users/x), with or without an authority
            body.to_string()
        } else {
            // UNC path: file://server/share/x -> \\server\share\x
            format!("\\\\{host}\\{body}")
        };
        Some(converted.replace('/', "\\"))
    }
    #[cfg(not(windows))]
    {
        // POSIX paths pass through with their separators intact. A remote
        // authority (file://server/share/x) is not a local directory, so it
        // reports None and the previous cwd is kept.
        if host.is_empty() || host.eq_ignore_ascii_case("localhost") {
            Some(format!("/{body}"))
        } else {
            None
        }
    }
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Some(b) = u8::from_str_radix(
                std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or(""),
                16,
            )
            .ok()
            {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn decode_base64(input: &[u8]) -> Option<Vec<u8>> {
    fn val(b: u8) -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let filtered: Vec<u8> = input
        .iter()
        .copied()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if filtered.is_empty() {
        return Some(Vec::new());
    }
    let mut out = Vec::with_capacity((filtered.len() * 3) / 4);
    let mut i = 0;
    while i < filtered.len() {
        let b0 = filtered[i];
        let b1 = *filtered.get(i + 1)?;
        let b2 = filtered.get(i + 2).copied().unwrap_or(b'=');
        let b3 = filtered.get(i + 3).copied().unwrap_or(b'=');
        if b0 == b'=' || b1 == b'=' {
            return None;
        }
        let v0 = val(b0)? as u32;
        let v1 = val(b1)? as u32;
        let v2 = if b2 == b'=' { 0 } else { val(b2)? as u32 };
        let v3 = if b3 == b'=' { 0 } else { val(b3)? as u32 };
        let triple = (v0 << 18) | (v1 << 12) | (v2 << 6) | v3;
        out.push(((triple >> 16) & 0xff) as u8);
        if b2 != b'=' {
            out.push(((triple >> 8) & 0xff) as u8);
        }
        if b3 != b'=' {
            out.push((triple & 0xff) as u8);
        }
        i += 4;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decawm_off_overwrites_last_column() {
        let mut t = Terminal::new(5, 2);
        t.advance_bytes(b"\x1b[?7l"); // DECAWM off
        t.advance_bytes(b"ABCDEFG");
        let lines = t.visible_lines();
        let s: String = lines[0].0.iter().take(5).map(|c| c.c).collect();
        assert_eq!(s, "ABCDG");
    }

    #[test]
    fn cr_and_el_do_not_leave_garbled_tail() {
        let mut t = Terminal::new(20, 2);
        t.advance_bytes(b"Eliminando viejo...\r\x1b[KListo");
        let lines = t.visible_lines();
        let s: String = lines[0].0.iter().take(20).map(|c| c.c).collect();
        assert_eq!(&s[..5], "Listo");
        assert!(s[5..].trim().is_empty());
    }

    #[test]
    fn prints_basic_text() {
        let mut t = Terminal::new(10, 3);
        t.advance_bytes(b"hello");
        let lines = t.visible_lines();
        let s: String = lines[0].0.iter().map(|c| c.c).collect();
        assert!(s.starts_with("hello"));
        assert_eq!(t.cursor.col, 5);
        assert_eq!(t.cursor.row, 0);
    }

    #[test]
    fn osc9_9_sets_cwd() {
        let mut t = Terminal::new(10, 3);
        t.advance_bytes(b"\x1b]9;9;\"C:\\Users\\mario\\proyectos\"\x07");
        assert_eq!(t.cwd().as_deref(), Some("C:\\Users\\mario\\proyectos"));
        // Updating on cd: a new sequence replaces the previous one
        t.advance_bytes(b"\x1b]9;9;C:\\Windows\x1b\\");
        assert_eq!(t.cwd().as_deref(), Some("C:\\Windows"));
        assert_eq!(t.title, "Glyph Terminal");
    }

    #[test]
    fn osc7_file_uri_sets_cwd() {
        let mut t = Terminal::new(10, 3);
        #[cfg(windows)]
        {
            t.advance_bytes(b"\x1b]7;file:///C:/Users/mario%20t%C3%BA\x07");
            assert_eq!(t.cwd().as_deref(), Some("C:\\Users\\mario tú"));
            // UNC: file://server/share/x
            t.advance_bytes(b"\x1b]7;file://server/share/x\x1b\\");
            assert_eq!(t.cwd().as_deref(), Some("\\\\server\\share\\x"));
        }
        #[cfg(not(windows))]
        {
            // POSIX separators are preserved (they were being mangled to
            // backslashes, which broke cwd inheritance on macOS/Linux).
            t.advance_bytes(b"\x1b]7;file:///Users/mario%20t%C3%BA\x07");
            assert_eq!(t.cwd().as_deref(), Some("/Users/mario tú"));
            // localhost authority is treated as local
            t.advance_bytes(b"\x1b]7;file://localhost/tmp/x\x1b\\");
            assert_eq!(t.cwd().as_deref(), Some("/tmp/x"));
            // Remote authority: not a local directory, cwd is kept as-is
            t.advance_bytes(b"\x1b]7;file://server/share/x\x07");
            assert_eq!(t.cwd().as_deref(), Some("/tmp/x"));
        }
    }

    #[test]
    fn osc9_4_progress_is_not_cwd() {
        let mut t = Terminal::new(10, 3);
        t.advance_bytes(b"\x1b]9;4;1\x07");
        assert_eq!(t.cwd(), None);
    }

    #[test]
    fn file_uri_parsing() {
        #[cfg(windows)]
        {
            assert_eq!(
                parse_file_uri("file:///C:/Users/x"),
                Some("C:\\Users\\x".to_string())
            );
            assert_eq!(
                parse_file_uri("file://DESKTOP/C:/Users/x"),
                Some("C:\\Users\\x".to_string())
            );
            assert_eq!(
                parse_file_uri("file://server/share/x"),
                Some("\\\\server\\share\\x".to_string())
            );
        }
        #[cfg(not(windows))]
        {
            assert_eq!(
                parse_file_uri("file:///Users/x"),
                Some("/Users/x".to_string())
            );
            assert_eq!(
                parse_file_uri("file://localhost/Users/x"),
                Some("/Users/x".to_string())
            );
            assert_eq!(parse_file_uri("file://server/share/x"), None);
        }
        assert_eq!(parse_file_uri("http://example.com/x"), None);
        assert_eq!(parse_file_uri("file:///"), None);
    }

    #[test]
    fn newline_and_carriage_return() {
        let mut t = Terminal::new(10, 3);
        t.advance_bytes(b"hi\r\nthere");
        let l0: String = t.visible_lines()[0].0.iter().map(|c| c.c).collect();
        let l1: String = t.visible_lines()[1].0.iter().map(|c| c.c).collect();
        assert!(l0.starts_with("hi"));
        assert!(l1.starts_with("there"));
        assert_eq!(t.cursor.row, 1);
    }

    #[test]
    fn clear_resets_screen_and_cursor() {
        let mut t = Terminal::new(10, 3);
        t.advance_bytes(b"hello");
        t.scroll_view_up(0);
        t.clear();
        let l0: String = t.visible_lines()[0].0.iter().map(|c| c.c).collect();
        assert_eq!(l0, "          ");
        assert_eq!(t.cursor.row, 0);
        assert_eq!(t.cursor.col, 0);
        assert_eq!(t.scroll_offset, 0);
    }

    #[test]
    fn resize_keeps_content() {
        let mut t = Terminal::new(5, 2);
        t.advance_bytes(b"abc");
        t.resize(8, 3);
        let l0: String = t.visible_lines()[0].0.iter().map(|c| c.c).collect();
        assert!(l0.starts_with("abc"));
        assert_eq!(t.cols, 8);
        assert_eq!(t.rows, 3);
    }

    #[test]
    fn sgr_sets_truecolor_and_reset() {
        let mut t = Terminal::new(10, 2);
        t.advance_bytes(b"\x1b[38;2;1;2;3mA\x1b[0mB");
        let lines = t.visible_lines();
        let a = lines[0].0[0];
        let b = lines[0].0[1];
        assert_eq!(a.c, 'A');
        assert_eq!(a.fg, Color::rgb(1, 2, 3));
        assert_eq!(b.c, 'B');
        assert_eq!(b.fg, t.default_fg);
    }

    #[test]
    fn cursor_movement_csi() {
        let mut t = Terminal::new(10, 4);
        t.advance_bytes(b"\x1b[2;3H"); // row 2, col 3 (1-based)
        assert_eq!(t.cursor.row, 1);
        assert_eq!(t.cursor.col, 2);
    }

    #[test]
    fn sgr_colon_subparams_and_underline_off() {
        let mut t = Terminal::new(10, 2);
        // 38:2::10:20:30m + 4:3m (curly underline) + 4:0m (underline off without full reset)
        t.advance_bytes(b"\x1b[38:2::10:20:30;4:3mA\x1b[4:0mB");
        let row = &t.visible_lines()[0].0;
        assert_eq!(row[0].fg, Color::rgb(10, 20, 30));
        assert!(row[0].underline);
        assert!(!row[0].italic);
        assert_eq!(row[1].fg, Color::rgb(10, 20, 30));
        assert!(!row[1].underline);
    }

    #[test]
    fn modify_other_keys_and_kitty_do_not_corrupt_sgr_or_cursor() {
        let mut t = Terminal::new(20, 5);
        t.advance_bytes(b"\x1b[3;5H");
        t.advance_bytes(b"\x1b[>4;2m\x1b[?u\x1b[>5uA");
        assert_eq!(t.modify_other_keys, 2);
        assert_eq!(t.kitty_flags(), 5);
        // Cursor must stay at row 2, col 4 -> now col 5 after 'A'
        assert_eq!(t.cursor.row, 2);
        assert_eq!(t.cursor.col, 5);
        // A must not be underlined or dimmed by >4;2m
        let a = t.visible_lines()[2].0[4];
        assert_eq!(a.c, 'A');
        assert!(!a.underline);
        assert!(!a.dim);
        assert_eq!(t.responses, vec![b"\x1b[?0u".to_vec()]);
        t.advance_bytes(b"\x1b[<u");
        assert_eq!(t.kitty_flags(), 0);
    }

    #[test]
    fn osc_10_11_and_decrqm_and_osc52() {
        let mut t = Terminal::new(20, 4);
        t.apply_theme(&Theme::dracula());
        t.advance_bytes(b"\x1b]11;?\x07\x1b[?2026$p");
        assert!(t.responses.iter().any(|r| r.starts_with(b"\x1b]11;rgb:")));
        assert!(t.responses.iter().any(|r| r == b"\x1b[?2026;2$y"));

        // "hello" in base64 = "aGVsbG8="
        t.advance_bytes(b"\x1b]52;c;aGVsbG8=\x07");
        assert_eq!(t.clipboard_writes, vec!["hello".to_string()]);
    }

    #[test]
    fn synchronized_output_holds_snapshot_until_end() {
        let mut t = Terminal::new(10, 2);
        t.advance_bytes(b"first");
        t.advance_bytes(b"\x1b[?2026h\x1b[1;1Hsecond");
        let mid: String = t.visible_lines()[0].0.iter().map(|c| c.c).collect();
        assert!(mid.starts_with("first"));
        t.advance_bytes(b"\x1b[?2026l");
        let after: String = t.visible_lines()[0].0.iter().map(|c| c.c).collect();
        assert!(after.starts_with("second"));
    }

    #[test]
    fn wide_chars_and_variation_selectors_keep_alignment() {
        let mut t = Terminal::new(10, 2);
        // Rocket emoji (width 2) + variation selector (width 0) + '|'
        t.advance_bytes("🚀\u{fe0f}|".as_bytes());
        let row = &t.visible_lines()[0].0;
        assert_eq!(row[0].c, '🚀');
        assert_eq!(row[0].width, 2);
        assert_eq!(row[1].width, 0);
        assert_eq!(row[2].c, '|');
        assert_eq!(t.cursor.col, 3);
    }

    #[test]
    fn rep_and_ech_and_erase_clear_attributes() {
        let mut t = Terminal::new(10, 2);
        t.advance_bytes(b"\x1b[4;7m-\x1b[3b\x1b[0m\x1b[1;2H\x1b[2X");
        let row = &t.visible_lines()[0].0;
        assert_eq!(row[0].c, '-');
        assert_eq!(row[1].c, ' ');
        assert!(!row[1].underline);
        assert!(!row[1].inverse);
        assert_eq!(row[2].c, ' ');
        assert_eq!(row[3].c, '-');
    }

    // Regression: apt's fancy progress (PackageManagerFancy) reserves the last
    // screen row via a DECSTBM scroll region (ESC[0;<rows-1>r) that excludes it,
    // then redraws the bar on that row with ESC[<rows>;0f while relayed dpkg
    // lines ("Removing x...\n") scroll only the region above. The parser used to
    // scroll the whole screen whenever scroll_top == 0, dragging the pinned bar
    // up into the region and leaving a "staircase" of old bars behind.
    #[test]
    fn apt_fancy_progress_stays_pinned_with_partial_scroll_region() {
        let (cols, rows) = (40, 6);
        let mut t = Terminal::new(cols, rows);
        let green = ansi_color(2);

        // apt SetupTerminalScrollArea(rows): "\n" ESC7 ESC[0;<rows-1>r ESC8 ESC[1A
        t.advance_bytes(b"\n\x1b7\x1b[0;5r\x1b8\x1b[1A");
        assert_eq!((t.scroll_top, t.scroll_bottom), (0, 4));

        // Normal output; the last CRLF hits scroll_bottom and must scroll the
        // region only, leaving the reserved bottom row blank.
        t.advance_bytes(b"Reading package lists... Done\r\nThe following will be REMOVED:\r\n  liba libb libc\r\n(Reading database ...)\r\n");
        assert_eq!(t.scrollback.len(), 0); // partial region: no scrollback archive
        let last: String = t.visible_lines()[5].0.iter().map(|c| c.c).collect();
        assert!(last.trim().is_empty());

        // Repeated DrawStatusLine() + interleaved dpkg relay line per package
        // (relayed lines arrive as \r\n via the tty's ONLCR):
        // ESC7 ESC[6;0f ESC[42m "Progress: [ NN%]" ESC[49m " " bar "]" ESC8
        for (i, pct) in [10u8, 37, 53].iter().enumerate() {
            let nfill = (*pct as usize) * 20 / 100;
            let mut feed = String::from("\x1b7\x1b[6;0f\x1b[42m");
            feed.push_str(&format!("Progress: [{pct:>3}%]"));
            feed.push_str("\x1b[49m ");
            feed.push_str(&"\u{2588}".repeat(nfill));
            feed.push_str(&" ".repeat(20 - nfill));
            feed.push_str("]\x1b8");
            feed.push_str(&format!("rm pkg{i}\r\n"));
            t.advance_bytes(feed.as_bytes());
        }

        // The pinned bar survives the scrolling output and shows only the last
        // draw, starting at column 0.
        let l5: String = t.visible_lines()[5].0.iter().map(|c| c.c).collect();
        assert!(l5.starts_with("Progress: [ 53%]"), "got: {l5:?}");
        let green_cells: Vec<usize> = t.visible_lines()[5]
            .0
            .iter()
            .enumerate()
            .filter(|(_, c)| c.bg == green)
            .map(|(i, _)| i)
            .collect();
        assert_eq!(green_cells.len(), "Progress: [ 53%]".len());
        assert_eq!(green_cells[0], 0);
        assert_eq!(green_cells[green_cells.len() - 1], green_cells.len() - 1);

        // No staircase: green progress cells appear on the pinned row only.
        for (i, (line, _)) in t.visible_lines().iter().enumerate() {
            if i == 5 {
                continue;
            }
            let greens = line.iter().filter(|c| c.bg == green).count();
            assert_eq!(greens, 0, "row {i} holds {greens} stale progress cells");
            let blocks = line.iter().filter(|c| c.c == '\u{2588}').count();
            assert_eq!(blocks, 0, "row {i} holds {blocks} stale bar blocks");
        }
    }

    #[test]
    fn partial_scroll_region_leaves_rows_below_untouched() {
        let mut t = Terminal::new(10, 5);
        t.advance_bytes(b"\x1b[4;1HAAA\x1b[5;1HBBB"); // markers below the region
        t.advance_bytes(b"\x1b[0;2r"); // region rows 0..=1, cursor homed
        t.advance_bytes(b"top\r\nmid\r\n"); // CRLF at scroll_bottom -> one region scroll
        assert_eq!(t.scrollback.len(), 0);
        let l0: String = t.visible_lines()[0].0.iter().map(|c| c.c).collect();
        let l1: String = t.visible_lines()[1].0.iter().map(|c| c.c).collect();
        let l3: String = t.visible_lines()[3].0.iter().map(|c| c.c).collect();
        let l4: String = t.visible_lines()[4].0.iter().map(|c| c.c).collect();
        assert!(l0.starts_with("mid"));
        assert!(l1.trim().is_empty());
        assert!(l3.starts_with("AAA"), "row below region was disturbed: {l3:?}");
        assert!(l4.starts_with("BBB"), "row below region was disturbed: {l4:?}");
    }

    #[test]
    fn el_after_cr_erases_line_including_colored_cells() {
        let mut t = Terminal::new(10, 2);
        t.advance_bytes(b"abcdef\x1b[42mGH\x1b[0m\r\x1b[K");
        let row = &t.visible_lines()[0].0;
        assert!(row.iter().all(|c| c.c == ' '));
        // EL must not leave stale background-colored cells behind
        assert!(row.iter().all(|c| c.bg == t.default_bg));
    }

    // xterm semantics: CR only moves the cursor, it never erases. A shorter
    // rewrite over a longer line keeps the old tail unless EL clears it.
    #[test]
    fn cr_shorter_rewrite_without_el_keeps_tail() {
        let mut t = Terminal::new(10, 2);
        t.advance_bytes(b"abcdefgh\rXY");
        let l0: String = t.visible_lines()[0].0.iter().map(|c| c.c).collect();
        assert!(l0.starts_with("XYcdefgh"), "got: {l0:?}");
    }

    #[test]
    fn cr_shorter_rewrite_with_el_erases_tail() {
        let mut t = Terminal::new(10, 2);
        t.advance_bytes(b"abcdefgh\rXY\x1b[K");
        let l0: String = t.visible_lines()[0].0.iter().map(|c| c.c).collect();
        assert!(l0.starts_with("XY"), "got: {l0:?}");
        assert!(l0[2..].chars().all(|c| c == ' '), "got: {l0:?}");
    }

    #[test]
    fn ed0_from_cursor_clears_rest_of_screen() {
        let mut t = Terminal::new(10, 5);
        t.advance_bytes(b"aaa\r\nbbb\r\nccc\r\nddd\r\neee");
        t.advance_bytes(b"\x1b[2;4H\x1b[J"); // row 2, col 4 (1-based)
        let lines = t.visible_lines();
        let l1: String = lines[1].0.iter().map(|c| c.c).collect();
        assert!(l1.starts_with("bbb"));
        assert!(l1[3..].chars().all(|c| c == ' '));
        for r in 2..5 {
            let l: String = lines[r].0.iter().map(|c| c.c).collect();
            assert!(l.trim().is_empty(), "row {r} not erased: {l:?}");
        }
    }

    // xterm semantics: a bare LF is an index (down one row, same column);
    // only CR (or CRLF via the tty's ONLCR) returns to column 0.
    #[test]
    fn bare_lf_keeps_column() {
        let mut t = Terminal::new(10, 3);
        t.advance_bytes(b"ab\ncd");
        let l0: String = t.visible_lines()[0].0.iter().map(|c| c.c).collect();
        let l1: String = t.visible_lines()[1].0.iter().map(|c| c.c).collect();
        assert!(l0.starts_with("ab"));
        assert_eq!(l1[2..4].to_string(), "cd");
        assert_eq!(t.cursor.col, 4);
    }

    // EL/ED must not leave orphan wide-char spacer cells ("invisible ghosts").
    #[test]
    fn el_clears_wide_char_without_ghost_spacer() {
        let mut t = Terminal::new(10, 2);
        t.advance_bytes("好".as_bytes()); // wide char at cols 0-1
        t.advance_bytes(b"\r\x1b[K");
        let row = &t.visible_lines()[0].0;
        assert!(row.iter().all(|c| c.c == ' '));
        assert!(row.iter().all(|c| c.width == 1), "orphan spacer left behind");
        let mut t2 = Terminal::new(10, 2);
        t2.advance_bytes("好".as_bytes());
        t2.advance_bytes(b"\r\x1b[2X");
        let row2 = &t2.visible_lines()[0].0;
        assert!(row2.iter().all(|c| c.width == 1));
    }

    // Reproduces apt's fancy progress (Dpkg::Progress-Fancy) byte stream:
    // DECSTBM reserves the last row for the bar, dpkg "Setting up" lines scroll
    // above it, and the bar is redrawn in place via CUP + DECSC/DECRC.
    #[test]
    fn apt_fancy_progress_keeps_bar_on_last_row() {
        let cols = 80usize;
        let rows = 10usize;
        let mut t = Terminal::new(cols, rows);

        let progress_str_len = "Progress: [ XX%]".len();
        let bar_total = cols - 4 - progress_str_len; // apt: columns - padding(4) - len(progress)
        let bar_size = bar_total - 2; // without "[" and "]"

        // SetupTerminalScrollArea: "\n", DECSC, DECSTBM 0;rows-1, DECRC, CUU 1
        let mut buf = format!("\n\x1b7\x1b[0;{}r\x1b8\x1b[1A", rows - 1).into_bytes();

        for i in 0..25u32 {
            // dpkg status line relayed by apt (ONLCR turns LF into CRLF)
            buf.extend_from_slice(format!("Setting up pkg{} (1.0-1)...\r\n", i).as_bytes());
            // apt DrawStatusLine
            let pct = i * 4;
            let done = ((pct as f32 / 100.0) * bar_size as f32).floor() as usize;
            let bar = format!(
                "[{}{}]",
                "█".repeat(done),
                "░".repeat(bar_size - done)
            );
            buf.extend_from_slice(
                format!(
                    "\x1b7\x1b[{};0f\x1b[42m\x1b[30mProgress: [{:3}%]\x1b[49m\x1b[39m {} \x1b8",
                    rows, pct, bar
                )
                .as_bytes(),
            );
        }
        t.advance_bytes(&buf);

        let lines = t.visible_lines();
        for (r, (cells, _)) in lines.iter().enumerate() {
            let s: String = cells.iter().map(|c| c.c).collect();
            println!("row {:2}: {}", r, s.trim_end());
            if r < rows - 1 {
                assert!(
                    !s.contains('█') && !s.contains("Progress"),
                    "row {r} leaked progress bar content: {s:?}"
                );
            }
        }
        let last: String = lines[rows - 1].0.iter().map(|c| c.c).collect();
        assert!(
            last.starts_with("Progress: [ 96%]"),
            "last row must hold the live bar, got: {last:?}"
        );
        // The very last dpkg line scrolled up into the region
        let row7: String = lines[rows - 3].0.iter().map(|c| c.c).collect();
        assert!(
            row7.starts_with("Setting up pkg24"),
            "latest Setting up line should sit right above the bar, got: {row7:?}"
        );
    }

    #[test]
    fn combining_mark_attaches_to_previous_cell() {
        // Decomposed sequence "e + combining acute + x": the mark must
        // ride along on the 'e' cell instead of being dropped, and the
        // following character must stay in the next cell.
        let mut t = Terminal::new(10, 3);
        t.advance_bytes("e\u{301}x".as_bytes());
        let lines = t.visible_lines();
        let row = &lines[0].0;
        assert_eq!(row[0].c, 'e');
        assert_eq!(row[0].combining, Some('\u{301}'));
        assert_eq!(row[1].c, 'x');
        assert_eq!(row[1].combining, None);
        let mut text = String::new();
        row[0].push_text(&mut text);
        assert_eq!(text, "e\u{301}");

        // A mark with nothing before it (line start) is dropped, not
        // attached to a blank or panicking on column 0.
        let mut t2 = Terminal::new(10, 3);
        t2.advance_bytes("\u{301}z".as_bytes());
        let lines2 = t2.visible_lines();
        let row2 = &lines2[0].0;
        assert_eq!(row2[0].c, 'z');
        assert_eq!(row2[0].combining, None);

        // Variation selector after an emoji symbol is kept on its cell.
        let mut t3 = Terminal::new(10, 3);
        t3.advance_bytes("\u{2764}\u{FE0F}!".as_bytes());
        let lines3 = t3.visible_lines();
        let row3 = &lines3[0].0;
        assert_eq!(row3[0].c, '\u{2764}');
        assert_eq!(row3[0].combining, Some('\u{FE0F}'));
    }

    #[test]
    fn osc133_marks_prompt_cells() {
        // A .. B zone: prompt chars are flagged, typed command is not.
        let mut t = Terminal::new(40, 3);
        t.advance_bytes("\x1b]133;A\x07mario@host $ \x1b]133;B\x07ls -la".as_bytes());
        let lines = t.visible_lines();
        let row = &lines[0].0;
        let text: String = row.iter().take(13).map(|c| c.c).collect();
        assert_eq!(text, "mario@host $ ");
        assert!(row[..13].iter().all(|c| c.prompt), "prompt cells flagged");
        assert_eq!(row[13].c, 'l');
        assert!(!row[13].prompt, "command cells not flagged");
        // C (output start) also leaves the prompt zone.
        t.advance_bytes(b"\x1b]133;C\x07out");
        let lines = t.visible_lines();
        assert!(!lines[0].0[14].prompt);
    }

    #[test]
    fn ed3_clears_scrollback_and_returns_to_live_view() {
        let mut t = Terminal::new(10, 3);
        for i in 0..20 {
            let line = format!("line{i}\r\n");
            t.advance_bytes(line.as_bytes());
        }
        // Scroll up into the history, then let an app send ED 3 ("clear"
        // with scrollback erase): the cleared screen is the live view, so
        // the scroll offset must reset or the viewport renders blanks.
        t.scroll_view_up(2);
        assert!(t.scroll_offset > 0);
        t.advance_bytes(b"\x1b[3J");
        assert!(t.scrollback.is_empty());
        assert_eq!(t.scroll_offset, 0);
    }

    #[test]
    fn decstbm_accepts_one_row_region() {
        let mut t = Terminal::new(10, 5);
        t.advance_bytes(b"\x1b[3;3r");
        assert_eq!(t.scroll_top, 2);
        assert_eq!(t.scroll_bottom, 2);
        // LF at the bottom of a 1-line region scrolls just that row; with
        // the region rejected the LF scrolled the whole screen instead.
        t.advance_bytes(b"\x1b[3;3Hx\r\ny");
        assert!(t.screen[0].iter().all(|c| c.c == ' '));
        assert!(t.screen[3].iter().all(|c| c.c == ' '));
        assert_eq!(t.screen[2][0].c, 'y');
        assert_eq!(t.cursor.row, 2);
    }
}
