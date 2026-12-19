use crate::terminal::{Cell, MouseEncoding, MouseMode, Terminal};
use eframe::egui::Modifiers;

pub fn encode_mouse_event(
    mode: MouseMode,
    encoding: MouseEncoding,
    button: u8,
    col: usize,
    row: usize,
    pressed: bool,
    motion: bool,
    modifiers: Modifiers,
) -> Option<Vec<u8>> {
    if mode == MouseMode::None {
        return None;
    }
    if mode == MouseMode::X10 && (!pressed || motion || button >= 64) {
        return None;
    }
    if motion && !matches!(mode, MouseMode::ButtonEvent | MouseMode::AnyEvent) {
        return None;
    }

    let mut cb = button;
    if mode != MouseMode::X10 {
        if modifiers.shift {
            cb |= 4;
        }
        if modifiers.alt {
            cb |= 8;
        }
        if modifiers.ctrl {
            cb |= 16;
        }
    }
    if motion {
        cb |= 32;
    }

    let cx = col + 1;
    let cy = row + 1;

    match encoding {
        MouseEncoding::Sgr => {
            let final_ch = if pressed || motion || button >= 64 {
                'M'
            } else {
                'm'
            };
            Some(format!("\x1b[<{cb};{cx};{cy}{final_ch}").into_bytes())
        }
        MouseEncoding::Urxvt => {
            let b = if !pressed && !motion && button < 64 {
                3 + (cb & !3)
            } else {
                cb
            };
            Some(format!("\x1b[{};{};{}M", b + 32, cx, cy).into_bytes())
        }
        MouseEncoding::Utf8 => {
            let b = if !pressed && !motion && button < 64 {
                3 + (cb & !3)
            } else {
                cb
            };
            let mut s = String::from("\x1b[M");
            s.push(char::from_u32((b as u32 + 32).min(2047))?);
            s.push(char::from_u32((cx as u32 + 32).min(2047))?);
            s.push(char::from_u32((cy as u32 + 32).min(2047))?);
            Some(s.into_bytes())
        }
        MouseEncoding::Default => {
            let b = if !pressed && !motion && button < 64 {
                3 + (cb & !3)
            } else {
                cb
            };
            if cx > 223 || cy > 223 {
                return None;
            }
            Some(vec![0x1b, b'[', b'M', b + 32, (cx + 32) as u8, (cy + 32) as u8])
        }
    }
}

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

pub fn url_at_cell(term: &Terminal, row: usize, col: usize) -> Option<String> {
    let lines = term.visible_lines();
    let line = &lines.get(row)?.0;
    let cell = line.get(col)?;
    if cell.hyperlink_id > 0 {
        if let Some(uri) = term.hyperlinks.get((cell.hyperlink_id - 1) as usize) {
            return Some(uri.clone());
        }
    }
    let row_str: String = line
        .iter()
        .map(|c| if c.width == 0 { '\0' } else { c.c })
        .collect();
    // Build byte-offset -> col mapping (1 char per non-spacer cell)
    let mut col_starts: Vec<usize> = Vec::with_capacity(line.len());
    let mut byte_idx = 0usize;
    for ch in row_str.chars() {
        col_starts.push(byte_idx);
        byte_idx += ch.len_utf8();
    }
    let target_byte = *col_starts.get(col)?;
    for scheme in ["https://", "http://"] {
        let mut search_from = 0usize;
        while let Some(rel) = row_str[search_from..].find(scheme) {
            let start = search_from + rel;
            let mut end = row_str.len();
            for (off, ch) in row_str[start..].char_indices() {
                if ch.is_whitespace() || ch == '\0' || matches!(ch, '<' | '>' | '"' | '`') {
                    end = start + off;
                    break;
                }
            }
            let mut url = &row_str[start..end];
            url = url.trim_end_matches(|c| matches!(c, '.' | ',' | ';' | ':' | ')' | ']' | '}' | '\'' | '"'));
            let trimmed_end = start + url.len();
            if target_byte >= start && target_byte < trimmed_end && url.len() > scheme.len() {
                return Some(url.to_string());
            }
            search_from = start + scheme.len();
        }
    }
    None
}

pub fn open_external_url(url: &str) {
    // Only allow http:// and https:// (file:// could expose local files).
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return;
    }
    if url.chars().any(|c| c.is_control()) {
        return;
    }
    #[cfg(target_os = "linux")]
    {
        // Use absolute path to xdg-open to prevent PATH hijacking
        let xdg_open = "/usr/bin/xdg-open";
        if std::path::Path::new(xdg_open).exists() {
            let _ = crate::rendering::helper(xdg_open).arg(url).spawn();
        }
    }
    #[cfg(target_os = "macos")]
    {
        // Use absolute path to open to prevent PATH hijacking
        let open_cmd = "/usr/bin/open";
        if std::path::Path::new(open_cmd).exists() {
            let _ = std::process::Command::new(open_cmd).arg(url).spawn();
        }
    }
    #[cfg(target_os = "windows")]
    {
        // Use shell execute to prevent command injection
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sgr_mouse_encoding_press_release_wheel() {
        assert_eq!(
            encode_mouse_event(
                MouseMode::Normal,
                MouseEncoding::Sgr,
                0,
                9,
                4,
                true,
                false,
                Modifiers::NONE
            ),
            Some(b"\x1b[<0;10;5M".to_vec())
        );
        assert_eq!(
            encode_mouse_event(
                MouseMode::Normal,
                MouseEncoding::Sgr,
                0,
                9,
                4,
                false,
                false,
                Modifiers::NONE
            ),
            Some(b"\x1b[<0;10;5m".to_vec())
        );
        assert_eq!(
            encode_mouse_event(
                MouseMode::Normal,
                MouseEncoding::Sgr,
                64,
                0,
                0,
                true,
                false,
                Modifiers::NONE
            ),
            Some(b"\x1b[<64;1;1M".to_vec())
        );
    }

    #[test]
    fn url_detection() {
        let mut t = Terminal::new(40, 2);
        t.advance_bytes(b"see https://example.com/foo?a=1. ok");
        assert_eq!(
            url_at_cell(&t, 0, 10),
            Some("https://example.com/foo?a=1".to_string())
        );
        assert_eq!(url_at_cell(&t, 0, 0), None);
        // Schemes outside http(s) are never reported (open_external_url
        // would reject them anyway).
        let mut t2 = Terminal::new(40, 2);
        t2.advance_bytes(b"file:///etc/passwd and ftp://host/x");
        assert_eq!(url_at_cell(&t2, 0, 2), None);
        assert_eq!(url_at_cell(&t2, 0, 27), None);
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
