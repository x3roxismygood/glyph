use crate::i18n::Language;
use crate::shortcuts::Shortcuts;
use crate::terminal::Theme;

use super::shell_integration::normalize_prompt_style;

#[derive(Clone, Debug)]
pub(super) struct AppConfig {
    pub(super) language: String,
    pub(super) font_size: f32,
    pub(super) theme_name: String,
    pub(super) max_scrollback: usize,
    pub(super) startup_dir: String,
    pub(super) inherit_tab_directory: bool,
    pub(super) shell_command: String,
    pub(super) copy_on_select: bool,
    pub(super) command_history: bool,
    pub(super) rendering: crate::rendering::Mode,
    pub(super) cursor_style: String,
    pub(super) window_width: f32,
    pub(super) window_height: f32,
    pub(super) window_maximized: bool,
    pub(super) window_fullscreen: bool,
    pub(super) glyph_prompt: bool,
    pub(super) prompt_style: String,
    pub(super) shortcuts: Shortcuts,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            language: Language::from_id("es").id().to_string(),
            font_size: 14.0,
            theme_name: "Dracula".to_string(),
            max_scrollback: 5000,
            startup_dir: String::new(),
            inherit_tab_directory: false,
            shell_command: String::new(),
            copy_on_select: false,
            command_history: true,
            rendering: crate::rendering::Mode::Auto,
            cursor_style: "bar".to_string(),
            window_width: 1100.0,
            window_height: 720.0,
            window_maximized: false,
            window_fullscreen: false,
            glyph_prompt: true,
            prompt_style: "glyph".to_string(),
            shortcuts: Shortcuts::default(),
        }
    }
}


/// Shell and working directory for the first terminal, from saved config.
pub(super) fn initial_spawn_params(cfg: &AppConfig) -> (Option<String>, Option<String>) {
    #[cfg(target_os = "linux")]
    crate::rendering::configure(cfg.rendering);
    let shell = if cfg.shell_command.trim().is_empty() {
        None
    } else {
        Some(cfg.shell_command.trim().to_string())
    };
    let cwd = if cfg.startup_dir.trim().is_empty() {
        None
    } else {
        Some(cfg.startup_dir.trim().to_string())
    };
    (shell, cwd)
}

pub(super) fn config_path() -> Option<std::path::PathBuf> {
    #[cfg(target_os = "windows")]
    {
        let base = std::env::var("APPDATA").ok()?;
        return Some(std::path::PathBuf::from(base).join("GlyphTerminal").join("config.conf"));
    }
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var("HOME").ok()?;
        Some(std::path::PathBuf::from(home).join("Library/Application Support/GlyphTerminal/config.conf"))
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let base = std::env::var("XDG_CONFIG_HOME")
            .ok()
            .map(std::path::PathBuf::from)
            .or_else(|| std::env::var("HOME").ok().map(|h| std::path::PathBuf::from(h).join(".config")))?;
        Some(base.join("glyph-terminal").join("config.conf"))
    }
}

pub(super) fn load_config() -> AppConfig {
    let cfg = AppConfig::default();
    let Some(path) = config_path() else { return cfg; };
    let Ok(text) = std::fs::read_to_string(path) else { return cfg; };
    parse_config(&text)
}

fn parse_config(text: &str) -> AppConfig {
    let mut cfg = AppConfig::default();
    // Cursor styles written by older versions always came from the old
    // "block" default. The new default is a thin bar, so migrate configs that
    // predate the marker once; an explicit choice is respected afterwards.
    let mut cursor_style_versioned = false;
    // Shortcut configs written before the Ctrl+Shift+T (new tab) /
    // Ctrl+Shift+Y (vertical split) rebind carry the old defaults, which
    // would override the new ones forever. Migrated once; the version
    // marker written on the next save keeps later re-customizations.
    let mut shortcuts_versioned = false;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') { continue; }
        let Some((k,v)) = line.split_once('=') else { continue; };
        if let Some(name) = k.trim().strip_prefix("shortcut.") {
            cfg.shortcuts.apply_config(name, v.trim());
            continue;
        }
        match k.trim() {
            "language" => cfg.language = Language::from_id(v.trim()).id().to_string(),
            "font_size" => if let Ok(v) = v.trim().parse::<f32>() { cfg.font_size = v.clamp(8.0, 32.0); },
            "theme_name" => {
                let v = v.trim();
                if !v.is_empty() {
                    // Migrate renamed themes from older versions
                    cfg.theme_name = match v {
                        "Warp" => "Oscuro".to_string(),
                        other => other.to_string(),
                    };
                }
            },
            "max_scrollback" => if let Ok(v) = v.trim().parse::<usize>() { cfg.max_scrollback = v.clamp(500, 100_000); },
            "inherit_tab_directory" => cfg.inherit_tab_directory = v.trim() == "true",
            "startup_dir" => cfg.startup_dir = v.trim().to_string(),
            "shell_command" => cfg.shell_command = v.trim().to_string(),
            "command_history" => cfg.command_history = v.trim() == "true",
            "rendering" => cfg.rendering = crate::rendering::Mode::parse(v),
            "copy_on_select" => cfg.copy_on_select = v.trim() == "true",
            "cursor_style" => cfg.cursor_style = normalize_cursor_style(v),
            "cursor_style_version" => cursor_style_versioned = true,
            "shortcuts_version" => shortcuts_versioned = v.trim() == "2",
            "window_width" => if let Ok(v) = v.trim().parse::<f32>() { cfg.window_width = v.clamp(400.0, 20_000.0); },
            "window_height" => if let Ok(v) = v.trim().parse::<f32>() { cfg.window_height = v.clamp(300.0, 20_000.0); },
            "window_maximized" => cfg.window_maximized = v.trim() == "true",
            "window_fullscreen" => cfg.window_fullscreen = v.trim() == "true",
            "glyph_prompt" => cfg.glyph_prompt = v.trim() == "true",
            "prompt_style" => cfg.prompt_style = normalize_prompt_style(v),
            _ => {}
        }
    }
    if !cursor_style_versioned && cfg.cursor_style == "block" {
        cfg.cursor_style = "bar".to_string();
    }
    // Resolve duplicate combos from hand-edited configs before the
    // version migration (which itself applies only collision-safe rebinds).
    cfg.shortcuts.dedupe_bindings();
    if !shortcuts_versioned {
        cfg.shortcuts.migrate_tab_split_rebind();
    }
    cfg
}

pub(super) fn resolve_theme(name: &str) -> Theme {
    Theme::presets()
        .iter()
        .find(|t| t.name == name)
        .cloned()
        .unwrap_or_else(Theme::dracula)
}


/// Available cursor styles (config id; order = settings UI order).
pub(super) const CURSOR_STYLES: [&str; 3] = ["block", "bar", "underline"];

pub(super) fn cursor_style_label(style: &str) -> &'static str {
    use crate::i18n::{tr, Msg};
    tr(match style {
        "bar" => Msg::WordBar,
        "underline" => Msg::WordUnderline,
        _ => Msg::WordBlock,
    })
}

pub(super) fn normalize_cursor_style(style: &str) -> String {
    let s = style.trim().to_lowercase();
    if CURSOR_STYLES.contains(&s.as_str()) {
        s
    } else {
        "block".to_string()
    }
}

pub(super) fn save_config(cfg: &AppConfig) {
    let Some(path) = config_path() else { return; };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
        }
    }
    let _ = std::fs::write(&path, config_text(cfg));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
}

fn config_text(cfg: &AppConfig) -> String {
    format!(
        "language={}\nfont_size={}\ntheme_name={}\nmax_scrollback={}\nstartup_dir={}\ninherit_tab_directory={}\nshell_command={}\ncopy_on_select={}\ncommand_history={}\nrendering={}\ncursor_style={}\ncursor_style_version=2\nshortcuts_version=2\nwindow_width={}\nwindow_height={}\nwindow_maximized={}\nwindow_fullscreen={}\nglyph_prompt={}\nprompt_style={}\n{}",
        cfg.language,
        cfg.font_size,
        cfg.theme_name,
        cfg.max_scrollback,
        cfg.startup_dir,
        cfg.inherit_tab_directory,
        cfg.shell_command,
        cfg.copy_on_select,
        cfg.command_history,
        cfg.rendering.key(),
        cfg.cursor_style,
        cfg.window_width.round() as i64,
        cfg.window_height.round() as i64,
        cfg.window_maximized,
        cfg.window_fullscreen,
        cfg.glyph_prompt,
        cfg.prompt_style,
        cfg.shortcuts.config_lines()
    )
}

#[test]
fn command_history_preference_survives_restart() {
    let mut cfg = parse_config("copy_on_select=true");
    assert!(cfg.command_history);
    cfg.command_history = false;
    let loaded = parse_config(&config_text(&cfg));
    assert!(!loaded.command_history);
    assert!(loaded.copy_on_select);
    cfg.command_history = true;
    assert!(parse_config(&config_text(&cfg)).command_history);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn config_roundtrip() {
        let dir = std::env::temp_dir().join(format!("glyph-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("config.conf");
        let cfg = AppConfig {
            language: "es".to_string(),
            font_size: 18.0,
            theme_name: "Nord".to_string(),
            max_scrollback: 9000,
            startup_dir: "/tmp/proyectos".to_string(),
            inherit_tab_directory: false,
            shell_command: "/usr/bin/fish".to_string(),
            copy_on_select: true,
            command_history: true,
            rendering: crate::rendering::Mode::Auto,
            cursor_style: "bar".to_string(),
            window_width: 1024.0,
            window_height: 640.0,
            window_maximized: true,
            window_fullscreen: false,
            glyph_prompt: true,
            prompt_style: "glyph".to_string(),
            shortcuts: Shortcuts::default(),
        };
        // write manually using same format
        let content = format!(
            "language={}\nfont_size={}\ntheme_name={}\nmax_scrollback={}\nstartup_dir={}\nshell_command={}\ncopy_on_select={}\ncursor_style={}\nwindow_width={}\nwindow_height={}\nwindow_maximized={}\nwindow_fullscreen={}\nglyph_prompt={}\nprompt_style={}\n",
            cfg.language, cfg.font_size, cfg.theme_name, cfg.max_scrollback, cfg.startup_dir, cfg.shell_command, cfg.copy_on_select, cfg.cursor_style,
            cfg.window_width as i64, cfg.window_height as i64, cfg.window_maximized, cfg.window_fullscreen, cfg.glyph_prompt, cfg.prompt_style
        );
        std::fs::write(&path, content).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let mut loaded = AppConfig::default();
        for line in text.lines() {
            let Some((k,v)) = line.split_once('=') else { continue; };
            match k.trim() {
                "font_size" => loaded.font_size = v.trim().parse().unwrap(),
                "theme_name" => loaded.theme_name = v.trim().to_string(),
                "max_scrollback" => loaded.max_scrollback = v.trim().parse().unwrap(),
                "startup_dir" => loaded.startup_dir = v.trim().to_string(),
                "shell_command" => loaded.shell_command = v.trim().to_string(),
                "copy_on_select" => loaded.copy_on_select = v.trim() == "true",
                "cursor_style" => loaded.cursor_style = v.trim().to_string(),
                "window_width" => loaded.window_width = v.trim().parse().unwrap(),
                "window_height" => loaded.window_height = v.trim().parse().unwrap(),
                "window_maximized" => loaded.window_maximized = v.trim() == "true",
                "window_fullscreen" => loaded.window_fullscreen = v.trim() == "true",
                "glyph_prompt" => loaded.glyph_prompt = v.trim() == "true",
                "prompt_style" => loaded.prompt_style = v.trim().to_string(),
                _ => {}
            }
        }
        assert_eq!(loaded.font_size, 18.0);
        assert_eq!(loaded.theme_name, "Nord");
        assert_eq!(loaded.max_scrollback, 9000);
        assert_eq!(loaded.startup_dir, "/tmp/proyectos");
        assert_eq!(loaded.shell_command, "/usr/bin/fish");
        assert!(loaded.copy_on_select);
        assert_eq!(loaded.cursor_style, "bar");
        assert_eq!(loaded.window_width, 1024.0);
        assert_eq!(loaded.window_height, 640.0);
        assert!(loaded.window_maximized);
        assert!(!loaded.window_fullscreen);
        assert!(loaded.glyph_prompt);
        assert_eq!(loaded.prompt_style, "glyph");
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn tab_directory_setting_is_opt_in_and_persists() {
    let mut cfg = parse_config("startup_dir=/tmp");
    assert!(!cfg.inherit_tab_directory);
    cfg.inherit_tab_directory = true;
    let saved = parse_config(&config_text(&cfg));
    assert!(saved.inherit_tab_directory);
    assert_eq!(saved.startup_dir, "/tmp");
}
