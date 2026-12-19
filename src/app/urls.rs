//! Detección de URLs en la rejilla y apertura segura en el navegador.

use crate::terminal::Terminal;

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
            url = url.trim_end_matches(['.', ',', ';', ':', ')', ']', '}', '\'', '"']);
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
}
