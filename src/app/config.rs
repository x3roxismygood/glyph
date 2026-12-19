use crate::shortcuts::Shortcuts;
use crate::terminal::Theme;
use eframe::egui::Color32;

use super::{blend_color, to_color32};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SettingsTab {
    Temas,
    Apariencia,
    Configuracion,
    Atajos,
    Ayuda,
}

#[derive(Clone, Debug)]
pub(super) struct AppConfig {
    pub(super) font_size: f32,
    pub(super) theme_name: String,
    pub(super) max_scrollback: usize,
    pub(super) startup_dir: String,
    pub(super) shell_command: String,
    pub(super) copy_on_select: bool,
    pub(super) rendering: crate::rendering::Mode,
    pub(super) command_history: bool,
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
            font_size: 14.0,
            theme_name: "Dracula".to_string(),
            max_scrollback: 5000,
            startup_dir: String::new(),
            shell_command: String::new(),
            copy_on_select: false,
            rendering: crate::rendering::Mode::Auto,
            command_history: true,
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
        return Some(std::path::PathBuf::from(home).join("Library/Application Support/GlyphTerminal/config.conf"));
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
            "startup_dir" => cfg.startup_dir = v.trim().to_string(),
            "shell_command" => cfg.shell_command = v.trim().to_string(),
            "rendering" => cfg.rendering = crate::rendering::Mode::parse(&v),
            "copy_on_select" => cfg.copy_on_select = v.trim() == "true",
            "command_history" => cfg.command_history = v.trim() == "true",
            "cursor_style" => cfg.cursor_style = normalize_cursor_style(&v),
            "cursor_style_version" => cursor_style_versioned = true,
            "shortcuts_version" => shortcuts_versioned = v.trim() == "2",
            "window_width" => if let Ok(v) = v.trim().parse::<f32>() { cfg.window_width = v.clamp(400.0, 20_000.0); },
            "window_height" => if let Ok(v) = v.trim().parse::<f32>() { cfg.window_height = v.clamp(300.0, 20_000.0); },
            "window_maximized" => cfg.window_maximized = v.trim() == "true",
            "window_fullscreen" => cfg.window_fullscreen = v.trim() == "true",
            "glyph_prompt" => cfg.glyph_prompt = v.trim() == "true",
            "prompt_style" => cfg.prompt_style = normalize_prompt_style(&v),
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

/// Directory holding the generated shell integration files (prompt).
pub(super) fn shell_integration_dir() -> std::path::PathBuf {
    config_path()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(std::env::temp_dir)
        .join("shell")
}

/// Generate the shell integration files that apply the unified Glyph prompt
/// (identical on macOS and Linux) using the colors of the active theme.
/// Returns the directory so the spawned shell can point at it, or None when
/// the unified prompt is disabled.
/// Available unified prompt styles (config id; order = settings UI order).
pub(super) const PROMPT_STYLES: [&str; 5] = ["glyph", "minimal", "flecha", "pro", "bloque"];

pub(super) fn prompt_style_label(style: &str) -> &'static str {
    match style {
        "minimal" => "Minimal",
        "flecha" => "Flecha",
        "pro" => "Pro",
        "bloque" => "Bloque",
        _ => "Glyph (cajas)",
    }
}

pub(super) fn normalize_prompt_style(style: &str) -> String {
    let s = style.trim().to_lowercase();
    if PROMPT_STYLES.contains(&s.as_str()) {
        s
    } else {
        "glyph".to_string()
    }
}

/// Available cursor styles (config id; order = settings UI order).
pub(super) const CURSOR_STYLES: [&str; 3] = ["block", "bar", "underline"];

pub(super) fn cursor_style_label(style: &str) -> &'static str {
    match style {
        "bar" => "Barra",
        "underline" => "Subrayado",
        _ => "Bloque",
    }
}

pub(super) fn normalize_cursor_style(style: &str) -> String {
    let s = style.trim().to_lowercase();
    if CURSOR_STYLES.contains(&s.as_str()) {
        s
    } else {
        "block".to_string()
    }
}

pub(super) struct PromptColors {
    pub(super) muted: Color32,
    pub(super) user: Color32,
    pub(super) dir: Color32,
    pub(super) git: Color32,
    pub(super) branch: Color32,
    pub(super) ok: Color32,
    pub(super) err: Color32,
}

pub(super) fn prompt_colors(theme: &Theme) -> PromptColors {
    PromptColors {
        muted: blend_color(to_color32(theme.fg), to_color32(theme.bg), 0.45),
        user: to_color32(theme.accent),
        dir: to_color32(theme.fg),
        git: blend_color(to_color32(theme.fg), to_color32(theme.bg), 0.65),
        branch: to_color32(theme.cursor),
        ok: Color32::from_rgb(0x54, 0xd1, 0x8f),
        err: Color32::from_rgb(0xe8, 0x4b, 0x4b),
    }
}

pub(crate) fn shell_integration() -> Option<(std::path::PathBuf, String)> {
    let cfg = load_config();
    let theme = resolve_theme(&cfg.theme_name);
    let style = normalize_prompt_style(&cfg.prompt_style);
    Some((
        ensure_shell_integration(&theme, &style, cfg.glyph_prompt)?,
        style,
    ))
}

pub(crate) fn ensure_shell_integration(
    theme: &Theme,
    style: &str,
    enabled: bool,
) -> Option<std::path::PathBuf> {
    if !enabled {
        return None;
    }
    let dir = shell_integration_dir();
    std::fs::create_dir_all(&dir).ok()?;

    let colors = prompt_colors(theme);
    let rgb = |c: Color32| format!("38;2;{};{};{}", c.r(), c.g(), c.b());
    let style = normalize_prompt_style(style);

    let mut zsh = zsh_integration(&colors, &style);
    let mut bash = bash_integration(&colors, &style);
    for (token, color) in [
        ("@C_MUTED@", colors.muted),
        ("@C_USER@", colors.user),
        ("@C_DIR@", colors.dir),
        ("@C_GIT@", colors.git),
        ("@C_BRANCH@", colors.branch),
        ("@C_OK@", colors.ok),
        ("@C_ERR@", colors.err),
    ] {
        let value = rgb(color);
        zsh = zsh.replace(token, &value);
        bash = bash.replace(token, &value);
    }

    std::fs::write(dir.join(".zshrc"), zsh).ok()?;
    std::fs::write(
        dir.join(".zprofile"),
        "[[ -f \"$HOME/.zprofile\" ]] && source \"$HOME/.zprofile\"\n",
    )
    .ok()?;
    std::fs::write(
        dir.join(".zshenv"),
        "[[ -f \"$HOME/.zshenv\" ]] && source \"$HOME/.zshenv\"\n",
    )
    .ok()?;
    std::fs::write(
        dir.join(".zlogin"),
        "[[ -f \"$HOME/.zlogin\" ]] && source \"$HOME/.zlogin\"\n",
    )
    .ok()?;
    std::fs::write(dir.join("bashrc"), bash).ok()?;
    Some(dir)
}

/// PowerShell integration (Windows): emits the OSC 9;9 / OSC 7 working
/// directory notifications so new tabs and splits can open in the current
/// directory (the same mechanism Windows Terminal relies on; PowerShell does
/// not emit them on its own). The hook chains the user's existing prompt, so
/// it does not change how the prompt looks. Returns the script path.
#[cfg(windows)]
pub(crate) fn ensure_powershell_cwd_integration() -> Option<std::path::PathBuf> {
    let dir = shell_integration_dir();
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join("glyph-cwd.ps1");
    std::fs::write(&path, POWERSHELL_CWD_SCRIPT).ok()?;
    Some(path)
}

#[cfg(windows)]
const POWERSHELL_CWD_SCRIPT: &str = r#"# Generated by Glyph Terminal: report the working directory (OSC 7 / OSC 9;9)
# so new tabs and splits open in the current directory.
# The user's own prompt is preserved (we chain it).
$glyphOrigPrompt = $function:prompt
$global:GlyphOrigPrompt = $glyphOrigPrompt
function global:prompt {
    $loc = $executionContext.SessionState.Path.CurrentLocation
    $osc = ""
    if ($loc.Provider.Name -eq "FileSystem") {
        $e = [char]27
        $osc = "$e]7;file:///$($loc.ProviderPath -replace '\\', '/')$e\" + "$e]9;9;`"$($loc.ProviderPath)`"$e\"
    }
    if ($global:GlyphOrigPrompt) { "$osc$(& $global:GlyphOrigPrompt)" } else { "${osc}PS $loc> " }
}
"#;

/// Common zsh integration: user config + status hook + shared segments.
const ZSH_SHARED: &str = r##"# Generated by Glyph Terminal - unified prompt (@STYLE@), identical on every OS.
# Your own configuration is loaded first; the Glyph prompt is applied after it.

[[ -f "$HOME/.zshrc" ]] && source "$HOME/.zshrc"

# --- Glyph unified prompt --------------------------------------------------
setopt PROMPT_SUBST

GLYPH_C_MUTED=$'%{\e[@C_MUTED@m%}'
GLYPH_C_USER=$'%{\e[@C_USER@m%}'
GLYPH_C_DIR=$'%{\e[@C_DIR@m%}'
GLYPH_C_GIT=$'%{\e[@C_GIT@m%}'
GLYPH_C_BRANCH=$'%{\e[@C_BRANCH@m%}'
GLYPH_C_OK=$'%{\e[@C_OK@m%}'
GLYPH_C_ERR=$'%{\e[@C_ERR@m%}'
GLYPH_R=$'%{\e[0m%}'
# OSC 133 semantic prompt marks (A = prompt start, B = prompt end /
# command start) so the terminal can tell prompt from typed command.
GLYPH_OSC_A=$'%{\e]133;A\a%}'
GLYPH_OSC_B=$'%{\e]133;B\a%}'

GLYPH_EXIT=0
GLYPH_FIRST=1
glyph_capture_status() {
  # Capture $? FIRST. NOTE: do not name this local variable `status` — in zsh
  # `status` is a special parameter tied to $?, and reading it after other
  # commands yields their status instead of the user's last exit code.
  local glyph_st=$?
  # The very first prompt (right after the startup scripts) is always green;
  # afterwards reflect the real exit status of the previous command.
  if (( GLYPH_FIRST )); then
    GLYPH_FIRST=0
    GLYPH_EXIT=0
  else
    GLYPH_EXIT=$glyph_st
  fi
}
autoload -Uz add-zsh-hook
add-zsh-hook precmd glyph_capture_status

glyph_seg_user() { print -rn -- "${GLYPH_C_USER}%n@%m${GLYPH_R}" }
glyph_seg_dir() { print -rn -- "${GLYPH_C_DIR}%~${GLYPH_R}" }

glyph_seg_git() {
  local branch dirty=""
  branch=$(git symbolic-ref --short HEAD 2>/dev/null) \
    || branch=$(git describe --tags --exact-match 2>/dev/null) \
    || return 0
  git diff --quiet --ignore-submodules --dirty 2>/dev/null || dirty=" *"
  print -rn -- "${GLYPH_C_MUTED} git:(${GLYPH_C_BRANCH}${branch}${dirty}${GLYPH_C_GIT})${GLYPH_R}"
}

glyph_seg_branch() {
  local branch dirty=""
  branch=$(git symbolic-ref --short HEAD 2>/dev/null) \
    || branch=$(git describe --tags --exact-match 2>/dev/null) \
    || return 0
  git diff --quiet --ignore-submodules --dirty 2>/dev/null || dirty=" *"
  print -rn -- "${GLYPH_C_MUTED}  on ${GLYPH_C_BRANCH}${branch}${dirty}${GLYPH_R}"
}

glyph_arrow_box() {
  if (( GLYPH_EXIT == 0 )); then
    print -rn -- "${GLYPH_C_OK}╰─❯${GLYPH_R} "
  else
    print -rn -- "${GLYPH_C_ERR}╰─✘ ${GLYPH_C_ERR}❯${GLYPH_R} "
  fi
  print -rn -- "${GLYPH_OSC_B}"
}

glyph_arrow_plain() {
  if (( GLYPH_EXIT == 0 )); then
    print -rn -- "${GLYPH_C_OK}❯${GLYPH_R} "
  else
    print -rn -- "${GLYPH_C_ERR}❯${GLYPH_R} "
  fi
  print -rn -- "${GLYPH_OSC_B}"
}

glyph_arrow_icon() {
  if (( GLYPH_EXIT == 0 )); then
    print -rn -- "${GLYPH_C_OK}➜${GLYPH_R}  "
  else
    print -rn -- "${GLYPH_C_ERR}✘ ➜${GLYPH_R}  "
  fi
}

glyph_arrow_block() {
  if (( GLYPH_EXIT == 0 )); then
    print -rn -- "${GLYPH_C_MUTED}└─[${GLYPH_C_OK}❯${GLYPH_C_MUTED}]${GLYPH_R} "
  else
    print -rn -- "${GLYPH_C_MUTED}└─[${GLYPH_C_ERR}✘${GLYPH_C_MUTED}]${GLYPH_R} "
  fi
  print -rn -- "${GLYPH_OSC_B}"
}
"##;

const ZSH_GLYPH: &str = r##"glyph_prompt_build() {
  print -rn -- "${GLYPH_OSC_A}${GLYPH_C_MUTED}╭─  $(glyph_seg_user)  $(glyph_seg_dir)$(glyph_seg_git)"
}

PROMPT='$(glyph_prompt_build)
$(glyph_arrow_box)'
RPROMPT=""
"##;

const ZSH_MINIMAL: &str = r##"glyph_prompt_build() {
  print -rn -- "${GLYPH_OSC_A}$(glyph_seg_dir) $(glyph_arrow_plain)"
}

PROMPT='$(glyph_prompt_build)'
RPROMPT=""
"##;

const ZSH_FLECHA: &str = r##"glyph_prompt_build() {
  print -rn -- "${GLYPH_OSC_A}$(glyph_arrow_icon)$(glyph_seg_dir)$(glyph_seg_git) ${GLYPH_OSC_B}"
}

PROMPT='$(glyph_prompt_build)'
RPROMPT=""
"##;

const ZSH_PRO: &str = r##"glyph_prompt_build() {
  print -rn -- "${GLYPH_OSC_A}${GLYPH_C_MUTED}╭─  $(glyph_seg_user)  $(glyph_seg_dir)$(glyph_seg_branch)"
}

PROMPT='$(glyph_prompt_build)
$(glyph_arrow_box)'
RPROMPT=""
"##;

const ZSH_BLOQUE: &str = r##"glyph_seg_git_block() {
  local branch dirty=""
  branch=$(git symbolic-ref --short HEAD 2>/dev/null) \
    || branch=$(git describe --tags --exact-match 2>/dev/null) \
    || return 0
  git diff --quiet --ignore-submodules --dirty 2>/dev/null || dirty=" *"
  print -rn -- "${GLYPH_C_MUTED}]─[${GLYPH_C_BRANCH}${branch}${dirty}${GLYPH_R}"
}

glyph_prompt_build() {
  print -rn -- "${GLYPH_OSC_A}${GLYPH_C_MUTED}┌─[${GLYPH_C_USER}%n@%m${GLYPH_C_MUTED}]─[${GLYPH_C_DIR}%~${GLYPH_R}$(glyph_seg_git_block)"
}

PROMPT='$(glyph_prompt_build)
$(glyph_arrow_block)'
RPROMPT=""
"##;

/// Common bash integration: user config + shared segments + style dispatcher.
const BASH_SHARED: &str = r##"# Generated by Glyph Terminal - unified prompt (@STYLE@), identical on every OS.
@LOGIN_PROFILE@
for _f in "$HOME/.bash_profile" "$HOME/.bash_login" "$HOME/.profile"; do
  [ -f "$_f" ] && . "$_f" && break
done
[ -f "$HOME/.bashrc" ] && . "$HOME/.bashrc"

# --- Glyph unified prompt --------------------------------------------------
GLYPH_C_MUTED=$'\[\e[@C_MUTED@m\]'
GLYPH_C_USER=$'\[\e[@C_USER@m\]'
GLYPH_C_DIR=$'\[\e[@C_DIR@m\]'
GLYPH_C_GIT=$'\[\e[@C_GIT@m\]'
GLYPH_C_BRANCH=$'\[\e[@C_BRANCH@m\]'
GLYPH_C_OK=$'\[\e[@C_OK@m\]'
GLYPH_C_ERR=$'\[\e[@C_ERR@m\]'
GLYPH_C_RESET=$'\[\e[0m\]'

_glyph_branch() {
  local branch
  branch=$(git symbolic-ref --short HEAD 2>/dev/null) \
    || branch=$(git describe --tags --exact-match 2>/dev/null) \
    || { printf ''; return; }
  printf '%s' "$branch"
}

_glyph_dirty() {
  git diff --quiet --ignore-submodules --dirty 2>/dev/null || printf ' *'
}

_glyph_box_arrow() {
  if [ "$1" -eq 0 ]; then printf '%s╰─❯%s ' "$GLYPH_C_OK" "$GLYPH_C_RESET"
  else printf '%s╰─✘ %s❯%s ' "$GLYPH_C_ERR" "$GLYPH_C_ERR" "$GLYPH_C_RESET"; fi
}

_glyph_plain_arrow() {
  if [ "$1" -eq 0 ]; then printf '%s❯%s ' "$GLYPH_C_OK" "$GLYPH_C_RESET"
  else printf '%s❯%s ' "$GLYPH_C_ERR" "$GLYPH_C_RESET"; fi
}

_glyph_icon_arrow() {
  if [ "$1" -eq 0 ]; then printf '%s➜%s  ' "$GLYPH_C_OK" "$GLYPH_C_RESET"
  else printf '%s✘ ➜%s  ' "$GLYPH_C_ERR" "$GLYPH_C_RESET"; fi
}

_glyph_block_arrow() {
  if [ "$1" -eq 0 ]; then printf '%s└─[%s❯%s] %s' "$GLYPH_C_MUTED" "$GLYPH_C_OK" "$GLYPH_C_MUTED" "$GLYPH_C_RESET"
  else printf '%s└─[%s✘%s] %s' "$GLYPH_C_MUTED" "$GLYPH_C_ERR" "$GLYPH_C_MUTED" "$GLYPH_C_RESET"; fi
}
"##;

const BASH_GLYPH: &str = r##"_glyph_build() {
  local status=$? branch dirty="" git_segment="" arrow
  branch=$(_glyph_branch)
  dirty=$(_glyph_dirty)
  if [ -n "$branch" ]; then
    git_segment=$(printf '%s git:(%s%s%s%s)' "$GLYPH_C_MUTED" "$GLYPH_C_BRANCH" "$branch" "$dirty" "$GLYPH_C_RESET")
  fi
  arrow=$(_glyph_box_arrow "$status")
  PS1="\[\e]133;A\a\]${GLYPH_C_MUTED}╭─  ${GLYPH_C_USER}\u@\h${GLYPH_C_RESET}  ${GLYPH_C_DIR}\w${GLYPH_C_RESET}${git_segment}
${arrow}\[\e]133;B\a\]"
}

PROMPT_COMMAND="_glyph_build${PROMPT_COMMAND:+;$PROMPT_COMMAND}"
"##;

const BASH_MINIMAL: &str = r##"_glyph_build() {
  local status=$? arrow
  arrow=$(_glyph_plain_arrow "$status")
  PS1="\[\e]133;A\a\]${GLYPH_C_DIR}\w${GLYPH_C_RESET} ${arrow}\[\e]133;B\a\]"
}

PROMPT_COMMAND="_glyph_build${PROMPT_COMMAND:+;$PROMPT_COMMAND}"
"##;

const BASH_FLECHA: &str = r##"_glyph_build() {
  local status=$? branch dirty="" git_segment="" arrow
  branch=$(_glyph_branch)
  dirty=$(_glyph_dirty)
  if [ -n "$branch" ]; then
    git_segment=$(printf '%s git:(%s%s%s%s)' "$GLYPH_C_MUTED" "$GLYPH_C_BRANCH" "$branch" "$dirty" "$GLYPH_C_RESET")
  fi
  arrow=$(_glyph_icon_arrow "$status")
  PS1="\[\e]133;A\a\]${arrow}${GLYPH_C_DIR}\w${GLYPH_C_RESET}${git_segment} \[\e]133;B\a\]"
}

PROMPT_COMMAND="_glyph_build${PROMPT_COMMAND:+;$PROMPT_COMMAND}"
"##;

const BASH_PRO: &str = r##"_glyph_build() {
  local status=$? branch dirty="" on_segment="" arrow
  branch=$(_glyph_branch)
  dirty=$(_glyph_dirty)
  if [ -n "$branch" ]; then
    on_segment=$(printf '%s  on %s%s%s%s' "$GLYPH_C_MUTED" "$GLYPH_C_BRANCH" "$branch" "$dirty" "$GLYPH_C_RESET")
  fi
  arrow=$(_glyph_box_arrow "$status")
  PS1="\[\e]133;A\a\]${GLYPH_C_MUTED}╭─  ${GLYPH_C_USER}\u@\h${GLYPH_C_RESET}  in ${GLYPH_C_DIR}\w${GLYPH_C_RESET}${on_segment}
${arrow}\[\e]133;B\a\]"
}

PROMPT_COMMAND="_glyph_build${PROMPT_COMMAND:+;$PROMPT_COMMAND}"
"##;

const BASH_BLOQUE: &str = r##"_glyph_build() {
  local status=$? branch dirty="" block_segment="" arrow
  branch=$(_glyph_branch)
  dirty=$(_glyph_dirty)
  if [ -n "$branch" ]; then
    block_segment=$(printf '%s─[%s%s%s%s]' "$GLYPH_C_MUTED" "$GLYPH_C_BRANCH" "$branch" "$dirty" "$GLYPH_C_RESET")
  fi
  arrow=$(_glyph_block_arrow "$status")
  PS1="\[\e]133;A\a\]${GLYPH_C_MUTED}┌─[${GLYPH_C_USER}\u@\h${GLYPH_C_RESET}${GLYPH_C_MUTED}]─[${GLYPH_C_DIR}\w${GLYPH_C_RESET}${GLYPH_C_MUTED}]${block_segment}
${arrow}\[\e]133;B\a\]"
}

PROMPT_COMMAND="_glyph_build${PROMPT_COMMAND:+;$PROMPT_COMMAND}"
"##;

/// The `@LOGIN_PROFILE@` token in the bash rcfile replays `/etc/profile` so
/// the spawned shell ends up with a login environment. Only macOS replays it:
/// there, login shells are the Terminal.app convention and GUI launches need
/// path_helper/Homebrew PATH entries. On Linux, terminal emulators spawn
/// non-login shells, and replaying /etc/profile re-runs distro hooks like
/// Kali's MOTD ("Message from Kali developers") on every new terminal.
pub(super) fn login_profile_snippet() -> &'static str {
    if cfg!(target_os = "linux") {
        "# Non-login shell: /etc/profile is not replayed (same as any other Linux terminal)."
    } else {
        "source /etc/profile 2>/dev/null"
    }
}

pub(super) fn zsh_integration(colors: &PromptColors, style: &str) -> String {
    let rgb = |c: Color32| format!("38;2;{};{};{}", c.r(), c.g(), c.b());
    let inject = |template: &str| -> String {
        let mut out = template.to_string();
        for (token, color) in [
            ("@C_MUTED@", colors.muted),
            ("@C_USER@", colors.user),
            ("@C_DIR@", colors.dir),
            ("@C_GIT@", colors.git),
            ("@C_BRANCH@", colors.branch),
            ("@C_OK@", colors.ok),
            ("@C_ERR@", colors.err),
        ] {
            let value = rgb(color);
            out = out.replace(token, &value);
        }
        out = out.replace("@STYLE@", style);
        out.replace("@LOGIN_PROFILE@", login_profile_snippet())
    };
    let body = match style {
        "minimal" => ZSH_MINIMAL,
        "flecha" => ZSH_FLECHA,
        "pro" => ZSH_PRO,
        "bloque" => ZSH_BLOQUE,
        _ => ZSH_GLYPH,
    };
    format!("{}\n{}", inject(ZSH_SHARED), inject(body))
}

pub(super) fn bash_integration(colors: &PromptColors, style: &str) -> String {
    let rgb = |c: Color32| format!("38;2;{};{};{}", c.r(), c.g(), c.b());
    let inject = |template: &str| -> String {
        let mut out = template.to_string();
        for (token, color) in [
            ("@C_MUTED@", colors.muted),
            ("@C_USER@", colors.user),
            ("@C_DIR@", colors.dir),
            ("@C_GIT@", colors.git),
            ("@C_BRANCH@", colors.branch),
            ("@C_OK@", colors.ok),
            ("@C_ERR@", colors.err),
        ] {
            let value = rgb(color);
            out = out.replace(token, &value);
        }
        out = out.replace("@STYLE@", style);
        out.replace("@LOGIN_PROFILE@", login_profile_snippet())
    };
    let body = match style {
        "minimal" => BASH_MINIMAL,
        "flecha" => BASH_FLECHA,
        "pro" => BASH_PRO,
        "bloque" => BASH_BLOQUE,
        _ => BASH_GLYPH,
    };
    format!("{}\n{}", inject(BASH_SHARED), inject(body))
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
    let content = config_text(cfg);
    let _ = std::fs::write(&path, content);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
}

fn config_text(cfg: &AppConfig) -> String {
    format!(
        "font_size={}\ntheme_name={}\nmax_scrollback={}\nstartup_dir={}\nshell_command={}\ncopy_on_select={}\nrendering={}\ncommand_history={}\ncursor_style={}\ncursor_style_version=2\nshortcuts_version=2\nwindow_width={}\nwindow_height={}\nwindow_maximized={}\nwindow_fullscreen={}\nglyph_prompt={}\nprompt_style={}\n{}",
        cfg.font_size,
        cfg.theme_name,
        cfg.max_scrollback,
        cfg.startup_dir,
        cfg.shell_command,
        cfg.copy_on_select,
        cfg.rendering.key(),
        cfg.command_history,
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
    cfg.rendering = crate::rendering::Mode::Software;
    let loaded = parse_config(&config_text(&cfg));
    assert!(!loaded.command_history);
    assert_eq!(loaded.rendering, crate::rendering::Mode::Software);
    assert!(loaded.copy_on_select);
}
