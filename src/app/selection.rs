//! Text selection: cell math, selection text extraction and clipboard reads.

use super::keys::key_to_bytes;
use super::panes::CellPos;
use crate::terminal::{Cell, Terminal};
use eframe::egui::{self, Key, Modifiers};


pub fn word_range_at(line: &[Cell], col: usize) -> (usize, usize) {
    if line.is_empty() || col >= line.len() {
        return (col, col);
    }
    let is_word = |c: char| {
        c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | ':' | '@' | '~' | '+')
    };
    let mut c = col;
    if line[c].width == 0 && c > 0 {
        c -= 1;
    }
    if !is_word(line[c].c) {
        return (c, c);
    }
    let mut start = c;
    while start > 0 && (line[start - 1].width == 0 || is_word(line[start - 1].c)) {
        start -= 1;
    }
    let mut end = c;
    while end + 1 < line.len() && (line[end + 1].width == 0 || is_word(line[end + 1].c)) {
        end += 1;
    }
    (start, end)
}

/// Range (both ends inclusive) of a line's content for triple-click
/// line selection: the whole trimmed line **excluding the prompt**.
///
/// Prompt detection, in order:
/// 1. OSC 133 zones: cells printed inside a prompt zone (`Cell::prompt`,
///    emitted by Glyph's own shell integration) are prompt; the content
///    starts right after the last one. Exact, no guessing.
/// 2. Prompt arrow markers (`❯`, `➜`, `›`, `»` — Glyph's own prompt
///    styles and many custom prompts), plus an optional `$`/`%`/`#`
///    right after the arrow.
/// 3. PowerShell-style `PS ...> ` prompts and fish-style
///    `user@host ~/path> ` prompts.
/// 4. The first `$ `/`% `/`# ` prompt suffix in the line.
/// 5. Fallback: first non-blank cell (plain output lines).
///
/// A line that is entirely prompt (e.g. the first line of a two-line
/// prompt, with nothing typed yet) falls back to the trimmed line, so
/// triple-clicking it still selects its visible content.
pub fn line_content_range(line: &[Cell]) -> (usize, usize) {
    if line.is_empty() {
        return (0, 0);
    }
    let Some(end) = line.iter().rposition(|c| c.c != ' ') else {
        return (0, 0);
    };
    match prompt_content_start(line, end) {
        Some(s) if s <= end => (s, end),
        _ => {
            let first = line.iter().position(|c| c.c != ' ').unwrap_or(0);
            (first, end)
        }
    }
}

/// First content column after the prompt on a line whose last
/// non-blank cell is `end`, per the detection order documented on
/// `line_content_range`. Returns `Some(s)` with `s > end` when the line
/// is prompt-only (nothing typed yet), and `None` when no prompt was
/// detected at all.
pub fn prompt_content_start(line: &[Cell], end: usize) -> Option<usize> {
    let skip_spaces = |mut i: usize| {
        while i <= end && line[i].c == ' ' {
            i += 1;
        }
        i
    };

    // 1. OSC 133 prompt zone.
    if let Some(last_prompt) = line.iter().rposition(|c| c.prompt) {
        return Some(last_prompt + 1);
    }

    // 2. Arrow prompt markers.
    for (i, cell) in line.iter().enumerate().take(end + 1) {
        let prev_ok = i == 0
            || matches!(line[i - 1].c, ' ' | '─' | '╰' | '└' | '>' | ':');
        if prev_ok && matches!(cell.c, '❯' | '➜' | '›' | '»') {
            let mut s = skip_spaces(i + 1);
            // Skip a trailing "$ " style marker right after the arrow.
            if s < end
                && matches!(line[s].c, '$' | '%' | '#')
                && line[s + 1].c == ' '
            {
                s = skip_spaces(s + 2);
            }
            return Some(s);
        }
    }

    // 3. PowerShell `PS C:\path> command`.
    if line.len() >= 3 && line[0].c == 'P' && line[1].c == 'S' && line[2].c == ' ' {
        for i in 2..=end {
            if line[i].c == '>' && (i + 1 > end || line[i + 1].c == ' ') {
                return Some(skip_spaces(i + 1));
            }
        }
    }

    // 3b. Fish-style `user@host ~/path> command`.
    for i in 0..end {
        if line[i].c == '>'
            && line[i + 1].c == ' '
            && line[..i].iter().any(|c| c.c == '@')
        {
            return Some(skip_spaces(i + 2));
        }
    }

    // 4. First `$ `/`% `/`# ` prompt suffix. Requiring the trailing
    //    space keeps `$HOME`-style variables from matching.
    for i in 0..end {
        if matches!(line[i].c, '$' | '%' | '#') && line[i + 1].c == ' ' {
            return Some(skip_spaces(i + 2));
        }
    }

    None
}

/// Text of the shell input line ending at `row` (the cursor row),
/// prompt excluded. Wrapped logical lines are reassembled by walking
/// back over visual rows whose last cell is non-blank (i.e. full rows
/// the shell wrapped onto the next row). Used to resync Glyph's local
/// line mirror after the shell navigates its own history with ↑/↓, so
/// suggestions and the recorded history match what the shell displays.
pub fn input_line_text(term: &Terminal, row: usize) -> String {
    let row = row.min(term.rows.saturating_sub(1));
    let mut start = row;
    while start > 0 {
        let prev = &term.screen[start - 1];
        if prev.last().map(|c| c.c != ' ').unwrap_or(false) {
            start -= 1;
        } else {
            break;
        }
    }
    let mut out = String::new();
    for r in start..=row {
        let line = &term.screen[r];
        let Some(e) = line.iter().rposition(|c| c.c != ' ') else {
            continue;
        };
        // Prompt-only segment (nothing typed on it): contributes no
        // input text. Otherwise the detected content start, or the
        // first non-blank cell when no prompt was detected.
        let s = match prompt_content_start(line, e) {
            Some(s) if s <= e => s,
            Some(_) => continue,
            None => line.iter().position(|c| c.c != ' ').unwrap_or(e),
        };
        for cell in &line[s..=e] {
            cell.push_text(&mut out);
        }
    }
    out
}
/// True when the cells the ghost suggestion would cover already hold text.
pub(super) fn ghost_overlaps_text(line: &[Cell], start_col: usize, chars: usize) -> bool {
    if chars == 0 {
        return false;
    }
    let end = (start_col + chars).min(line.len());
    (start_col..end).any(|i| line[i].c != ' ')
}

pub(super) fn pos_to_cell(
    pos: egui::Pos2,
    origin: egui::Pos2,
    cell_w: f32,
    cell_h: f32,
    cols: usize,
    rows: usize,
) -> CellPos {
    let col = ((pos.x - origin.x) / cell_w).floor() as isize;
    let row = ((pos.y - origin.y) / cell_h).floor() as isize;
    let col = col.clamp(0, cols.saturating_sub(1) as isize) as usize;
    let row = row.clamp(0, rows.saturating_sub(1) as isize) as usize;
    CellPos { row, col }
}
/// Keystrokes that delete `[sel_start, sel_end]` (cell columns, inclusive)
/// from the shell's current input line: move the cursor to just past the
/// selection with arrow keys, then Backspace over it. The range is clamped
/// to the line content (prompt and trailing padding excluded) so the
/// backspaces can never eat characters before the selection. Counts are
/// in characters, not cells: wide glyphs occupy 2 cells but are one
/// buffer character / one arrow-key step. `None` when nothing would be
/// deleted.
pub(super) fn selection_deletion_payload(
    line: &[Cell],
    cursor_col: usize,
    sel_start: usize,
    sel_end: usize,
    app_cursor: bool,
) -> Option<String> {
    let (content_start, content_end) = line_content_range(line);
    let sel_start = sel_start.max(content_start);
    let sel_end = sel_end.min(content_end);
    if sel_start > sel_end {
        return None;
    }
    let chars_between = |from: usize, to: usize| {
        let (from, to) = (from.min(line.len()), to.min(line.len()));
        if from >= to {
            0
        } else {
            line[from..to].iter().filter(|c| c.width > 0).count()
        }
    };
    let sel_chars = chars_between(sel_start, sel_end + 1);
    if sel_chars == 0 {
        return None;
    }
    let boundary = sel_end + 1;
    let mut bytes = String::new();
    let arrow = |key: Key, out: &mut String| {
        if let Some(seq) = key_to_bytes(key, Modifiers::NONE, app_cursor) {
            out.push_str(&String::from_utf8_lossy(&seq));
        }
    };
    if cursor_col < boundary {
        for _ in 0..chars_between(cursor_col, boundary) {
            arrow(Key::ArrowRight, &mut bytes);
        }
    } else if cursor_col > boundary {
        for _ in 0..chars_between(boundary, cursor_col) {
            arrow(Key::ArrowLeft, &mut bytes);
        }
    }
    for _ in 0..sel_chars {
        bytes.push('\u{7f}'); // DEL = Backspace for the shell
    }
    Some(bytes)
}
/// Prefix of an autosuggestion suffix up to and including the first
/// space after a word (fish-style Ctrl+→ acceptance), or the whole
/// suffix when it contains no such space.
pub(super) fn accept_word_prefix(suffix: &str) -> &str {
    let mut seen_non_space = false;
    for (i, c) in suffix.char_indices() {
        if c == ' ' {
            if seen_non_space {
                return &suffix[..=i];
            }
        } else {
            seen_non_space = true;
        }
    }
    suffix
}
pub(super) fn normalize_selection(a: CellPos, b: CellPos) -> (CellPos, CellPos) {
    if (a.row, a.col) <= (b.row, b.col) {
        (a, b)
    } else {
        (b, a)
    }
}

pub(super) fn selected_text(term: &Terminal, start: CellPos, end: CellPos) -> String {
    let (start, end) = normalize_selection(start, end);
    let mut out = String::new();
    for row in start.row..=end.row {
        let Some(line) = term.buffer_line(row) else { return String::new() };
        let c0 = if row == start.row { start.col } else { 0 };
        let c1 = if row == end.row {
            end.col.min(line.len().saturating_sub(1))
        } else {
            line.len().saturating_sub(1)
        };
        let mut s = String::new();
        if c0 <= c1 {
            for cell in &line[c0..=c1] {
                cell.push_text(&mut s);
            }
        }
        while s.ends_with(' ') {
            s.pop();
        }
        out.push_str(&s);
        if row != end.row {
            out.push('\n');
        }
    }
    out
}

/// X11 guest integrations compare CLIPBOARD and PRIMARY timestamps. The
/// default backend serves UTF8_STRING but does not answer TIMESTAMP requests.
/// Keep PRIMARY independent so a middle click still pastes the last selection.
pub(super) fn copy_text(ctx: &egui::Context, text: String) {
    #[cfg(target_os = "linux")]
    if std::env::var_os("DISPLAY").is_some()
        && std::env::var_os("WAYLAND_DISPLAY").is_none()
        && !text.contains('\0')
        && copy_x11(&text).unwrap_or(false)
    {
        return;
    }
    ctx.copy_text(text);
}

#[cfg(target_os = "linux")]
fn copy_x11(text: &str) -> std::io::Result<bool> {
    use std::io::Write;
    use std::process::Stdio;

    // Pass text only through stdin. xsel detaches once it has read the
    // payload. Bound the initial exchange if the X server stops responding.
    let mut child = std::process::Command::new("/usr/bin/timeout")
        .args(["-k", "1", "1", "/usr/bin/xsel", "--clipboard", "--input",
               "--logfile", "/dev/null"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let written = child.stdin.take().is_some_and(|mut pipe| pipe.write_all(text.as_bytes()).is_ok());
    let status = child.wait()?;
    Ok(written && status.success())
}

pub(super) fn read_clipboard_text() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        if let Ok(out) = std::process::Command::new("pbpaste").output() {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout).to_string();
                if !text.is_empty() {
                    return Some(text);
                }
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        // powershell Get-Clipboard is widely available
        let candidates: [(&str, &[&str]); 2] = [
            (
                "powershell",
                &["-NoProfile", "-Command", "Get-Clipboard -Raw"],
            ),
            ("pwsh", &["-NoProfile", "-Command", "Get-Clipboard -Raw"]),
        ];
        for (cmd, args) in candidates {
            if let Ok(out) = std::process::Command::new(cmd).args(args).output() {
                if out.status.success() {
                    let text = String::from_utf8_lossy(&out.stdout).to_string();
                    let text = text
                        .trim_end_matches('\r')
                        .trim_end_matches('\n')
                        .to_string();
                    if !text.is_empty() {
                        return Some(text);
                    }
                }
            }
        }
    }

    #[cfg(target_os = "linux")]
    {
        let candidates: [(&str, &[&str]); 3] = [
            ("wl-paste", &["--no-newline"]),
            ("xclip", &["-selection", "clipboard", "-o"]),
            ("xsel", &["--clipboard", "--output"]),
        ];
        for (cmd, args) in candidates {
            if let Ok(out) = crate::rendering::helper(cmd).args(args).output() {
                if out.status.success() {
                    let text = String::from_utf8_lossy(&out.stdout).to_string();
                    if !text.is_empty() {
                        return Some(text);
                    }
                }
            }
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accept_word_prefix_takes_next_word() {
        assert_eq!(accept_word_prefix("t status"), "t ");
        assert_eq!(accept_word_prefix(" status --short"), " status ");
        assert_eq!(accept_word_prefix(" status"), " status");
        assert_eq!(accept_word_prefix("abc"), "abc");
        assert_eq!(accept_word_prefix(""), "");
        assert_eq!(accept_word_prefix("  two words"), "  two ");
    }
    #[test]
    fn selection_deletion_payload_cases() {
        fn cells(text: &str) -> Vec<Cell> {
            text.chars()
                .map(|c| Cell { c, ..Default::default() })
                .collect()
        }
        // Whole line selected (incl. prompt cells in range): clamped to
        // content, cursor already at end -> pure backspaces.
        let line = cells("\u{276F} ls -la");
        assert_eq!(
            selection_deletion_payload(&line, 8, 0, 99, false).as_deref(),
            Some("\u{7f}\u{7f}\u{7f}\u{7f}\u{7f}\u{7f}")
        );
        // Cursor before the selection ("ls" at cols 2..=3, cursor at 2):
        // move right 2, then backspace 2.
        assert_eq!(
            selection_deletion_payload(&line, 2, 2, 3, false).as_deref(),
            Some("\x1b[C\x1b[C\u{7f}\u{7f}")
        );
        // Cursor after the selection (at end): move left over " -la" to
        // just past "ls", then backspace over it.
        assert_eq!(
            selection_deletion_payload(&line, 8, 2, 3, false).as_deref(),
            Some("\x1b[D\x1b[D\x1b[D\x1b[D\u{7f}\u{7f}")
        );
        // Selection over trailing padding only: nothing real to delete.
        let padded = cells("ls   ");
        assert_eq!(selection_deletion_payload(&padded, 2, 3, 4, false), None);

        // Wide char: one buffer character occupying two cells.
        let mut wide = cells("\u{276F} a\u{1F680}b");
        wide.insert(4, Cell { c: ' ', width: 0, ..Default::default() });
        wide[3].width = 2; // cols: ❯ ␣ a 🚀 spacer b
        // Cursor after 'b' (col 6), selection = rocket cells 3..=4:
        // left 1 (over 'b'), backspace 1 (the rocket).
        assert_eq!(
            selection_deletion_payload(&wide, 6, 3, 4, false).as_deref(),
            Some("\x1b[D\u{7f}")
        );
    }
    #[test]
    fn normalize_selection_orders_points() {
        let a = CellPos { row: 2, col: 5 };
        let b = CellPos { row: 1, col: 3 };
        let (s, e) = normalize_selection(a, b);
        assert_eq!(s, b);
        assert_eq!(e, a);
    }

    #[test]
    fn drag_across_viewports_copies_in_both_directions() {
        let mut t = Terminal::new(10, 4);
        let expected = (1..=500).map(|n| n.to_string()).collect::<Vec<_>>().join("\n");
        t.advance_bytes(expected.replace('\n', "\r\n").as_bytes());
        t.scroll_view_up(500);
        let first = CellPos { row: 0, col: 0 }.in_buffer(&t);
        t.scroll_view_down(500);
        let last = CellPos { row: 3, col: 2 }.in_buffer(&t);
        assert_eq!(selected_text(&t, first, last), expected);
        t.scroll_view_up(200);
        assert_eq!(selected_text(&t, last, first), expected);
    }

    #[test]
    fn selection_survives_eviction_of_earlier_lines() {
        let mut t = Terminal::new(10, 2);
        t.max_scrollback = 2;
        t.advance_bytes(b"one\r\ntwo\r\nthree\r\nfour");
        let a = CellPos { row: 0, col: 1 }.in_buffer(&t);
        let b = CellPos { row: 1, col: 2 }.in_buffer(&t);
        t.advance_bytes(b"\r\nfive");
        assert_eq!(selected_text(&t, a, b), "hree\nfou");
        t.clear();
        assert_eq!(selected_text(&t, a, b), "");
    }

    #[test]
    fn selected_text_extracts_range() {
        let mut t = Terminal::new(10, 2);
        t.advance_bytes(b"hello\r\nworld");
        let text = selected_text(&t, CellPos { row: 0, col: 1 }, CellPos { row: 1, col: 2 });
        assert_eq!(text, "ello\nwor");
    }
    #[test]
    fn ghost_overlaps_text_when_shell_drew_suggestion() {
        // zsh-autosuggestions ya dibujó "t autoremove" tras el "sudo ap" tecleado
        let mut t = Terminal::new(30, 1);
        t.advance_bytes(b"sudo apt autoremove");
        let line = &t.visible_lines()[0].0;
        // el ghost cubre desde cursor_col+1 (=7) en adelante
        assert!(ghost_overlaps_text(line, 7, 12));
    }

    #[test]
    fn ghost_renders_when_cells_after_cursor_are_blank() {
        let mut t = Terminal::new(30, 1);
        t.advance_bytes(b"ls");
        let line = &t.visible_lines()[0].0;
        // tras "ls" la fila está en blanco: el ghost sí puede dibujarse
        // el ghost cubre desde cursor_col+1 (=2) en adelante
        assert!(!ghost_overlaps_text(line, 2, 8));
        // sugerencia vacía nunca solapa
        assert!(!ghost_overlaps_text(line, 2, 0));
    }

    #[test]
    fn ghost_overlaps_text_clamps_to_line_bounds() {
        let mut t = Terminal::new(10, 1);
        t.advance_bytes(b"ab");
        let line = &t.visible_lines()[0].0;
        assert_eq!(line.len(), 10);
        // la sugerencia se recorta al final de la fila: solo se miran cols 2..10, en blanco
        assert!(!ghost_overlaps_text(line, 2, 20));
        // fila recortada/vacía nunca solapa
        assert!(!ghost_overlaps_text(&[], 0, 4));
    }
    #[test]
    fn line_content_range_excludes_prompt() {
        fn range_of(input: &[u8], cols: usize) -> (usize, usize, String) {
            let mut t = Terminal::new(cols, 2);
            t.advance_bytes(input);
            let lines = t.visible_lines();
            let line = &lines[0].0;
            let (s, e) = line_content_range(line);
            let text: String = line[s..=e].iter().map(|c| c.c).collect();
            (s, e, text)
        }

        // OSC 133 marked prompt: exact boundary.
        let (_, _, text) = range_of(
            b"\x1b]133;A\x07mario@host ~/p $ \x1b]133;B\x07ls -la  ",
            40,
        );
        assert_eq!(text, "ls -la");

        // Glyph box-arrow prompt line (no OSC marks).
        let (_, _, text) = range_of("\u{2570}\u{2500}\u{276F} git status  ".as_bytes(), 40);
        assert_eq!(text, "git status");

        // Plain "$ " prompt heuristic.
        let (_, _, text) = range_of(b"mario@host:~/proj$ make test ", 40);
        assert_eq!(text, "make test");

        // PowerShell-style prompt.
        let (_, _, text) = range_of(b"PS C:\\Users\\mario> dir ", 40);
        assert_eq!(text, "dir");

        // Fish-style prompt.
        let (_, _, text) = range_of(b"mario@mac ~/proj> ls -la ", 40);
        assert_eq!(text, "ls -la");

        // Plain output line: trimmed whole line.
        let (s, _, text) = range_of(b"   hello world   ", 40);
        assert_eq!(s, 3);
        assert_eq!(text, "hello world");

        // Entirely a prompt (nothing typed yet): falls back to the
        // trimmed prompt line instead of an empty selection.
        let (_, _, text) = range_of(
            "\u{256D}\u{2500}  mario@host  ~/proj".as_bytes(),
            40,
        );
        assert_eq!(text, "\u{256D}\u{2500}  mario@host  ~/proj");

        // input_line_text reassembles a wrapped input line (prompt on
        // the first visual row only).
        let mut t = Terminal::new(20, 5);
        let mut input = String::from("\u{276F} ");
        input.push_str(&"a".repeat(45));
        t.advance_bytes(input.as_bytes());
        assert_eq!(input_line_text(&t, t.cursor.row), "a".repeat(45));
        // Fresh prompt line: empty.
        let mut t2 = Terminal::new(20, 3);
        t2.advance_bytes("\u{276F} ".as_bytes());
        assert_eq!(input_line_text(&t2, t2.cursor.row), "");

        // Blank line.
        let (s, e, _) = range_of(b"    ", 40);
        let mut t = Terminal::new(40, 2);
        t.advance_bytes(b"    ");
        let lines = t.visible_lines();
        assert_eq!(line_content_range(&lines[0].0), (s, e));
        assert_eq!(lines[0].0[s].c, ' ');
    }
}
