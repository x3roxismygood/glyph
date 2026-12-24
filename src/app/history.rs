//! Shell history loading (zsh / bash / fish) and sensitive-input detection.
//!
//! The history feeds the ghost autosuggestions of the input line. Passwords
//! and anything looking like a secret never enter the stored history.

use std::collections::VecDeque;

// None disables both importing shell history and recording new commands.
#[derive(Clone)]
pub(super) struct CommandHistory(pub(super) Option<VecDeque<String>>);

impl CommandHistory {
    pub(super) fn load(enabled: bool, read: impl FnOnce() -> VecDeque<String>) -> Self {
        Self(enabled.then(read))
    }

    pub(super) fn record(&mut self, text: &str) {
        let Some(entries) = self.0.as_mut() else { return; };
        if text.is_empty() {
            return;
        }
        let trimmed = text.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        if is_sensitive_command(&trimmed) {
            return;
        }
        entries.retain(|h| h != &trimmed);
        entries.push_front(trimmed);
        while entries.len() > 2000 {
            entries.pop_back();
        }
    }

    pub(super) fn suggest(&self, line: &str) -> Option<String> {
        let prefix = line.trim_start();
        if prefix.is_empty() {
            return None;
        }
        self.0.as_ref()?.iter()
            .find(|h| h.starts_with(prefix) && h.len() > prefix.len())
            .map(|h| h[prefix.len()..].to_string())
    }
}

fn history_tail(mut reader: impl std::io::Read + std::io::Seek) -> std::io::Result<(Vec<u8>, bool)> {
    use std::io::{Read, SeekFrom};
    const LIMIT: u64 = 256 * 1024;
    let len = reader.seek(SeekFrom::End(0))?;
    let start = len.saturating_sub(LIMIT);
    reader.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::with_capacity((len - start) as usize);
    reader.take(LIMIT).read_to_end(&mut bytes)?;
    Ok((bytes, start > 0))
}

pub(super) fn load_shell_history() -> VecDeque<String> {
    let home = match std::env::var_os("HOME") {
        Some(h) => std::path::PathBuf::from(h),
        None => return VecDeque::new(),
    };

    let mut candidates: Vec<(std::path::PathBuf, &str)> = Vec::new();
    if let Ok(histfile) = std::env::var("HISTFILE") {
        let p = std::path::PathBuf::from(&histfile);
        let fmt = history_format_for_path(&p);
        candidates.push((p, fmt));
    }

    let shell = std::env::var("SHELL").unwrap_or_default();
    let shell_name = shell.rsplit('/').next().unwrap_or(&shell);
    match shell_name {
        "zsh" => {
            candidates.push((home.join(".zsh_history"), "zsh"));
            candidates.push((home.join(".bash_history"), "plain"));
            candidates.push((home.join(".local/share/fish/fish_history"), "fish"));
        }
        "fish" => {
            candidates.push((home.join(".local/share/fish/fish_history"), "fish"));
            candidates.push((home.join(".zsh_history"), "zsh"));
            candidates.push((home.join(".bash_history"), "plain"));
        }
        _ => {
            candidates.push((home.join(".bash_history"), "plain"));
            candidates.push((home.join(".zsh_history"), "zsh"));
            candidates.push((home.join(".local/share/fish/fish_history"), "fish"));
        }
    }

    let mut seen_paths: std::collections::HashSet<std::path::PathBuf> = std::collections::HashSet::new();
    let mut merged_newest_first: Vec<String> = Vec::new();
    let mut seen_cmds: std::collections::HashSet<String> = std::collections::HashSet::new();

    // Candidates are in priority order (HISTFILE, then current shell history).
    // For each file we keep the most recent occurrence of a command, then merge
    // by priority so the actual shell history wins over fallback files.
    for (path, fmt) in candidates {
        let key = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        if !seen_paths.insert(key) {
            continue;
        }
        if !path.is_file() {
            continue;
        }
        let Ok((bytes, truncated)) = std::fs::File::open(&path).and_then(history_tail) else { continue; };
        let text = String::from_utf8_lossy(&bytes);
        let text = if truncated {
            text.split_once('\n').map(|(_, rest)| rest).unwrap_or(&text)
        } else {
            &text
        };
        let fmt = detect_history_format(text, fmt);

        // A single set handles duplicates both within and across history files.
        for cmd in parse_history_text(text, fmt).into_iter().rev() {
            let trimmed = cmd.trim();
            if trimmed.is_empty() || trimmed.contains('\n') || is_sensitive_command(trimmed) {
                continue;
            }
            if seen_cmds.insert(trimmed.to_owned()) {
                merged_newest_first.push(trimmed.to_owned());
                if merged_newest_first.len() >= 2000 {
                    return VecDeque::from(merged_newest_first);
                }
            }
        }
    }

    VecDeque::from(merged_newest_first)
}

fn history_format_for_path(path: &std::path::Path) -> &'static str {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if name == "fish_history" || name.ends_with("fish_history") {
        "fish"
    } else if name.contains("zsh") {
        "zsh"
    } else if name.contains("bash") {
        "plain"
    } else {
        "auto"
    }
}

fn detect_history_format(text: &str, hint: &str) -> &'static str {
    match hint {
        "fish" => return "fish",
        "zsh" => return "zsh",
        "plain" => return "plain",
        _ => {}
    }
    // Auto-detect from content.
    for line in text.lines().take(20) {
        let l = line.trim_start();
        if l.starts_with("- cmd: ") {
            return "fish";
        }
        if l.starts_with(": ") && l.contains(';') {
            // zsh extended history: ": 1710000000:0;command"
            let after = l.strip_prefix(": ").unwrap_or(l);
            let head: String = after.chars().take(20).collect();
            if let Some((ts, _)) = head.split_once(';') {
                if !ts.is_empty() && ts.chars().all(|c| c.is_ascii_digit() || c == ':') {
                    return "zsh";
                }
            }
        }
    }
    "plain"
}

fn parse_history_text(text: &str, fmt: &str) -> Vec<String> {
    let mut out = Vec::new();
    match fmt {
        "zsh" => {
            let mut pending: Option<String> = None;
            for line in text.lines() {
                if let Some(mut p) = pending.take() {
                    if line.ends_with('\\') {
                        p.push_str(line.trim_end_matches('\\'));
                        p.push('\n');
                        pending = Some(p);
                    } else {
                        p.push_str(line);
                        if !p.trim().is_empty() {
                            out.push(p);
                        }
                    }
                    continue;
                }

                let cmd = if line.starts_with(": ") {
                    line.split_once(';').map(|x| x.1).unwrap_or(line)
                } else {
                    line
                };
                if cmd.ends_with('\\') {
                    let mut p = cmd.trim_end_matches('\\').to_string();
                    p.push('\n');
                    pending = Some(p);
                } else if !cmd.trim().is_empty() {
                    out.push(cmd.to_string());
                }
            }
            if let Some(p) = pending {
                if !p.trim().is_empty() {
                    out.push(p);
                }
            }
        }
        "fish" => {
            for line in text.lines() {
                if let Some(rest) = line.strip_prefix("- cmd: ") {
                    let cmd = fish_unescape_history(rest);
                    if !cmd.trim().is_empty() {
                        out.push(cmd);
                    }
                }
            }
        }
        _ => {
            for line in text.lines() {
                let l = line.trim_end();
                if l.is_empty() {
                    continue;
                }
                // bash can write timestamps as "#1234567890" when HISTTIMEFORMAT is set
                if l.starts_with('#') && l[1..].chars().all(|c| c.is_ascii_digit()) && !l[1..].is_empty() {
                    continue;
                }
                out.push(l.to_string());
            }
        }
    }
    out
}

fn fish_unescape_history(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('\\') => out.push('\\'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

pub(super) fn is_sensitive_command(cmd: &str) -> bool {
    let l = cmd.to_lowercase();
    // Never store commands that likely contain secrets/tokens/passwords inline
    let patterns = [
        "password=", "passwd=", "pwd=", "token=", "secret=", "api_key=", "apikey=",
        "access_key=", "private_key=", "client_secret=", "authorization:",
        "bearer ", "ghp_", "github_pat_", "glpat-", "xoxb-", "xoxp-", "akia",
        "aws_secret", "-----begin ", "ssh-rsa aaa", "export aws_", "export github_token",
        "export token", "export secret", "export password",
    ];
    if patterns.iter().any(|p| l.contains(p)) {
        return true;
    }

    // Avoid storing obvious private key material / multiline-looking secrets
    if cmd.contains("BEGIN RSA PRIVATE KEY") || cmd.contains("BEGIN OPENSSH PRIVATE KEY") {
        return true;
    }

    false
}

pub(super) fn looks_like_password_prompt(chunk: &[u8]) -> bool {
    fn contains_ci(hay: &[u8], needle: &[u8]) -> bool {
        hay.windows(needle.len()).any(|w| w.eq_ignore_ascii_case(needle))
    }
    let has_colon = chunk.contains(&b':');
    (contains_ci(chunk, b"password") && (has_colon || contains_ci(chunk, b"for ")))
        || (contains_ci(chunk, b"contrase") && has_colon)
        || (contains_ci(chunk, b"passphrase") && (has_colon || contains_ci(chunk, b"for ")))
        || contains_ci(chunk, b"authentication token")
        || contains_ci(chunk, b"[sudo]")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sensitive_command_detection() {
        assert!(is_sensitive_command("export GITHUB_TOKEN=abc123"));
        assert!(is_sensitive_command("curl -H 'Authorization: Bearer abc'"));
        assert!(is_sensitive_command("echo password=hunter2"));
        assert!(is_sensitive_command("AWS_SECRET_ACCESS_KEY=abc"));
        assert!(!is_sensitive_command("ls -la"));
        assert!(!is_sensitive_command("sudo apt update"));
        assert!(!is_sensitive_command("git status"));
    }
    #[test]
    fn parse_history_supports_zsh_fish_and_plain() {
        let zsh = ": 1710000000:0;ssh pinguino@servidor.cogny.es -p 2222\n: 1710000001:0;git status\n";
        let parsed = parse_history_text(zsh, "zsh");
        assert_eq!(parsed, vec!["ssh pinguino@servidor.cogny.es -p 2222".to_string(), "git status".to_string()]);

        let fish = "- cmd: ssh pinguino@servidor.cogny.es -p 2222\n  when: 1710000000\n- cmd: echo hello\\nworld\n  when: 1710000001\n";
        let parsed = parse_history_text(fish, "fish");
        assert_eq!(parsed[0], "ssh pinguino@servidor.cogny.es -p 2222");
        assert_eq!(parsed[1], "echo hello\nworld");

        let plain = "ls -la\nssh pinguino@servidor.cogny.es -p 2222\n";
        let parsed = parse_history_text(plain, "plain");
        assert_eq!(parsed[1], "ssh pinguino@servidor.cogny.es -p 2222");
    }
    #[test]

    fn history_reads_only_the_requested_tail() {
        use std::io::Cursor;
        let mut data = vec![b'a'; 256 * 1024];
        assert_eq!(history_tail(Cursor::new(&data)).unwrap(), (data.clone(), false));
        data.extend_from_slice(b"\nlast command\n");
        let (tail, truncated) = history_tail(Cursor::new(&data)).unwrap();
        assert!(truncated);
        assert_eq!(tail, &data[data.len() - 256 * 1024..]);
        assert_eq!(history_tail(Cursor::new(b"")).unwrap(), (vec![], false));
    }

    #[test]
    fn history_suggestion_uses_only_history() {
        let mut history = CommandHistory::load(true, || VecDeque::from(["git switch main".into()]));
        history.record("git status");
        history.record("cargo test");
        assert_eq!(history.suggest("gi"), Some("t status".to_string()));
        assert_eq!(history.suggest("git s"), Some("tatus".to_string()));
        assert_eq!(history.suggest("cargo t"), Some("est".to_string()));
        assert_eq!(history.suggest("docker"), None); // never executed
        assert_eq!(history.suggest(""), None);
    }

    #[test]
    fn disabled_history_skips_files_and_session_commands() {
        let mut history = CommandHistory::load(false, || panic!("unexpected history read"));
        history.record("echo private");
        assert!(history.0.is_none());
        assert_eq!(history.clone().suggest("echo"), None);
    }
}
