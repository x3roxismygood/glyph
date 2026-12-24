//! Motor de mutación de la pantalla: impresión de celdas (incluyendo
//! anchos dobles y marcas de ancho cero), borrado, scroll, resize y
//! pantallas principal/alterna con cursores guardados.

use super::cell::{Cell, SavedCursor};
use super::Terminal;
use unicode_width::UnicodeWidthChar;

impl Terminal {
    pub(super) fn blank_cell(&self) -> Cell {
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

    pub(super) fn erase_cell(&self) -> Cell {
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

    pub(super) fn blank_line(&self) -> Vec<Cell> {
        vec![self.blank_cell(); self.cols]
    }

    pub(super) fn erase_line(&self) -> Vec<Cell> {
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
        for (r, new_row) in new_screen.iter_mut().enumerate().take(rows.min(self.rows)) {
            for (c, cell) in new_row.iter_mut().enumerate().take(cols.min(self.cols)) {
                *cell = self.screen[r][c];
            }
            // Fix wide character cut in half at right edge
            if cols > 0 && new_row[cols - 1].width == 2 {
                new_row[cols - 1] = blank;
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

    pub(super) fn newline(&mut self) {
        if self.cursor.row == self.scroll_bottom {
            self.scroll_up(1);
        } else if self.cursor.row + 1 < self.rows {
            self.cursor.row += 1;
        }
    }

    pub(super) fn scroll_up(&mut self, n: usize) {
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

    pub(super) fn scroll_down(&mut self, n: usize) {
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

    pub(super) fn clear_wide_overlap(&mut self, row: usize, col: usize) {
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

    pub(super) fn put_char(&mut self, raw_c: char) {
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
                    let sp = self.current_cell(' ', 1);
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
            let spacer = self.current_cell(' ', 0);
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

    pub(super) fn save_cursor(&mut self) {
        let s = self.make_saved_cursor();
        if self.alt_screen.is_some() {
            self.saved_alt = Some(s);
        } else {
            self.saved = Some(s);
        }
    }

    pub(super) fn restore_cursor(&mut self) {
        let s = if self.alt_screen.is_some() {
            self.saved_alt.clone()
        } else {
            self.saved.clone()
        };
        if let Some(s) = s {
            self.apply_saved_cursor(s);
        }
    }

    pub(super) fn enter_alt_screen(&mut self, save_cursor: bool) {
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

    pub(super) fn leave_alt_screen(&mut self, restore_cursor: bool) {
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
