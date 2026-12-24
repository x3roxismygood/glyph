//! VT parser backend: the `vte::Perform` implementation that drives
//! `Terminal` (CSI/OSC/ESC dispatch, SGR styles, DEC modes and responses).

use super::encodings::{decode_base64, parse_file_uri};
use super::theme::{ansi_color, Color};
use super::{CursorShape, MouseEncoding, MouseMode, Terminal};
use std::time::Instant;
use vte::{Params, Perform};

pub(super) struct Performer<'a> {
    pub(super) t: &'a mut Terminal,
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
            't'
                if intermediates.is_empty() => {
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

