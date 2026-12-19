use crate::icons::{self, Icon};
use crate::pty::PtyHandle;
use crate::session;
use crate::shortcuts::{Action, Binding, Shortcuts};
use crate::terminal::{Cell, MouseMode, Terminal, Theme};
use eframe::egui::{
    self, Color32, FontData, FontDefinitions, FontFamily, FontId, Key, Modifiers, RichText, Stroke,
    TextEdit,
};
use std::collections::{HashMap, VecDeque};

mod config;

pub(crate) use config::{ensure_shell_integration, shell_integration};
#[cfg(windows)]
pub(crate) use config::ensure_powershell_cwd_integration;
use config::{
    cursor_style_label, load_config, prompt_colors, prompt_style_label, save_config, AppConfig,
    PromptColors, SettingsTab, CURSOR_STYLES, PROMPT_STYLES,
};

const TEXT: Color32 = Color32::from_rgb(0xe6, 0xe8, 0xeb);
const SUGGESTION: Color32 = Color32::from_rgb(0x5d, 0x64, 0x75);

/// Height of the custom tab/window bar. Kept compact to match the macOS
/// title bar feel across all platforms.
const TAB_BAR_HEIGHT: f32 = 38.0;

/// Settings dialog layout: a fixed-size modal with the category sidebar on
/// the left and the selected page on the right. Keeping the dialog size
/// constant means new settings never stretch it; the pages scroll instead.
const SETTINGS_MODAL_SIZE: egui::Vec2 = egui::Vec2::new(780.0, 540.0);
/// Lower bound for the dialog when the window is too small for the full size.
const SETTINGS_MODAL_MIN_SIZE: egui::Vec2 = egui::Vec2::new(420.0, 340.0);
/// Sidebar column width inside the settings dialog.
const SETTINGS_SIDEBAR_WIDTH: f32 = 172.0;
/// Vertical space taken by the dialog title row (incl. the spacing below it).
const SETTINGS_HEADER_RESERVE: f32 = 30.0;
/// Vertical space taken by the dialog footer (spacing + separator + row).
const SETTINGS_FOOTER_RESERVE: f32 = 42.0;
/// Sidebar entries of the settings dialog, in display order. Adding a new
/// category only needs a new `SettingsTab` variant and one entry here.
const SETTINGS_CATEGORIES: [(SettingsTab, Icon, &str); 5] = [
    (SettingsTab::Temas, Icon::Palette, "Temas"),
    (SettingsTab::Apariencia, Icon::Sliders, "Apariencia"),
    (SettingsTab::Configuracion, Icon::Gear, "Configuración"),
    (SettingsTab::Atajos, Icon::Keyboard, "Atajos"),
    (SettingsTab::Ayuda, Icon::Help, "Ayuda"),
];

/// Horizontal space reserved on macOS for the native close/minimize/zoom
/// buttons, which AppKit draws over our content view.
#[cfg(target_os = "macos")]
const TRAFFIC_LIGHTS_INSET: f32 = 78.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CellPos {
    row: usize,
    col: usize,
}

impl CellPos {
    // Mouse events are viewport-relative. Store both endpoints in buffer space.
    fn in_buffer(self, term: &Terminal) -> Self {
        Self { row: term.viewport_top() + self.row, ..self }
    }
}

#[derive(Default)]
struct PaneOut {
    focus: bool,
    copy_text: Option<String>,
    status: Option<String>,
    close: bool,
}

/// A single terminal pane (its own PTY + state) inside a tab.
struct Pane {
    id: usize,
    term: Terminal,
    pty: PtyHandle,
    line: String,
    history: CommandHistory,
    suggestion: Option<String>,
    sel_start: Option<CellPos>,
    sel_end: Option<CellPos>,
    sensitive_input: bool,
    last_mouse_cell: Option<(usize, usize)>,
    last_cols: usize,
    last_rows: usize,
    /// Fractional scroll distance (in points) not yet turned into lines.
    scroll_accum: f32,
    /// Animated cursor position (in cell coordinates) for smooth movement.
    cursor_anim_col: f32,
    cursor_anim_row: f32,
    cursor_anim_initialized: bool,
    /// Next cursor move should glide even if it is a single step. Set
    /// when the user types/pastes (text echo advancing the cursor feels
    /// best animated), and kept set if a navigation key arrives while a
    /// glide is already running so the movement isn't frozen mid-flight.
    /// Cleared once the animated cursor settles exactly on its target;
    /// plain navigation from a resting cursor snaps onto the character
    /// instead of trailing between letters.
    cursor_smooth_next: bool,
    /// After ↑/↓ history navigation (forwarded to the shell), resync the
    /// local `line` mirror from the terminal screen on the next render,
    /// once the shell has redrawn the recalled command.
    sync_line_from_screen: bool,
    /// Cached PTY-level working directory and when it was last resolved.
    /// Resolving spawns a subprocess (lsof on macOS), so refresh_tab_titles
    /// throttles it instead of calling it every frame.
    cwd_cache: Option<String>,
    cwd_checked_at: std::time::Instant,
}

/// Binary layout tree of panes inside a tab (split panes).
enum PaneNode {
    Leaf(usize),
    Split {
        /// true = divider is vertical (panes side by side)
        vertical: bool,
        ratio: f32,
        first: Box<PaneNode>,
        second: Box<PaneNode>,
    },
}

impl PaneNode {
    fn split_leaf(node: &mut PaneNode, id: usize, new_id: usize, vertical: bool) -> bool {
        match node {
            PaneNode::Leaf(x) if *x == id => {
                *node = PaneNode::Split {
                    vertical,
                    ratio: 0.5,
                    first: Box::new(PaneNode::Leaf(id)),
                    second: Box::new(PaneNode::Leaf(new_id)),
                };
                true
            }
            PaneNode::Leaf(_) => false,
            PaneNode::Split { first, second, .. } => {
                Self::split_leaf(first, id, new_id, vertical)
                    || Self::split_leaf(second, id, new_id, vertical)
            }
        }
    }

    fn prune(node: PaneNode, id: usize) -> Option<PaneNode> {
        match node {
            PaneNode::Leaf(x) => (x != id).then_some(node),
            PaneNode::Split {
                vertical,
                ratio,
                first,
                second,
            } => match (Self::prune(*first, id), Self::prune(*second, id)) {
                (Some(f), Some(s)) => Some(PaneNode::Split {
                    vertical,
                    ratio,
                    first: Box::new(f),
                    second: Box::new(s),
                }),
                (Some(f), None) => Some(f),
                (None, Some(s)) => Some(s),
                (None, None) => None,
            },
        }
    }

    fn contains(node: &PaneNode, id: usize) -> bool {
        match node {
            PaneNode::Leaf(x) => *x == id,
            PaneNode::Split { first, second, .. } => {
                Self::contains(first, id) || Self::contains(second, id)
            }
        }
    }

    /// Move the divider that bounds the active pane along `want_vertical`
    /// (true = left/right divider) in the direction of the arrow.
    ///
    /// The deepest matching split is resized first, so nested layouts behave
    /// naturally: the divider touching the focused pane moves, not the outer
    /// one. Returns true when a matching split was found.
    fn resize_pane(
        node: &mut PaneNode,
        target: usize,
        want_vertical: bool,
        positive: bool,
        step: f32,
    ) -> bool {
        match node {
            PaneNode::Leaf(_) => false,
            PaneNode::Split {
                vertical,
                ratio,
                first,
                second,
            } => {
                let in_first = Self::contains(first, target);
                let in_second = Self::contains(second, target);
                if !in_first && !in_second {
                    return false;
                }
                let deeper = if in_first {
                    Self::resize_pane(first, target, want_vertical, positive, step)
                } else {
                    Self::resize_pane(second, target, want_vertical, positive, step)
                };
                if deeper {
                    return true;
                }
                if *vertical == want_vertical {
                    // Arrows move the divider itself: right/down increase the
                    // ratio (the first child is the left/top one).
                    let delta = if positive { step } else { -step };
                    *ratio = (*ratio + delta).clamp(0.12, 0.88);
                    return true;
                }
                false
            }
        }
    }
}

struct Tab {
    /// Stable identity across reorders (for per-tab animation state).
    id: u64,
    panes: Vec<Pane>,
    root: PaneNode,
    active_pane_id: usize,
    next_pane_id: usize,
    title: String,
    custom_title: Option<String>,
    color: Option<Color32>,
    /// A freshly opened tab keeps the "Nueva Pestaña - <cwd>" title until
    /// its shell changes directory for the first time.
    new_tab_title_pending: bool,
    /// Directory the tab started in, used to detect that first `cd`.
    initial_cwd: Option<String>,
}

impl Pane {
    /// Whether the drawn cursor is still gliding toward the terminal's real
    /// cursor cell. Navigation keys use this to preserve an in-flight glide
    /// instead of cutting it short (and leaving the bar between letters).
    fn cursor_glide_in_flight(&self) -> bool {
        self.cursor_anim_initialized
            && ((self.cursor_anim_col - self.term.cursor.col as f32).abs() > 0.02
                || (self.cursor_anim_row - self.term.cursor.row as f32).abs() > 0.02)
    }

    fn new_with_history(
        id: usize,
        pty: PtyHandle,
        cols: usize,
        rows: usize,
        theme: &Theme,
        history: CommandHistory,
    ) -> Self {
        let mut term = Terminal::new(cols, rows);
        term.apply_theme(theme);
        Self {
            id,
            term,
            pty,
            line: String::new(),
            history,
            suggestion: None,
            sel_start: None,
            sel_end: None,
            sensitive_input: false,
            last_mouse_cell: None,
            last_cols: cols,
            last_rows: rows,
            scroll_accum: 0.0,
            cursor_anim_col: 0.0,
            cursor_anim_row: 0.0,
            cursor_anim_initialized: false,
            cursor_smooth_next: false,
            sync_line_from_screen: false,
            cwd_cache: None,
            cwd_checked_at: std::time::Instant::now(),
        }
    }
    fn push_input(&mut self, text: &str) {
        if self.sensitive_input {
            // Never store passwords / sensitive input
            self.sensitive_input = false;
            return;
        }
        self.history.record(text);
    }

    /// The text accepting the current ghost suggestion would insert:
    /// the whole suffix, or (with `word`) only its first word plus the
    /// following space — like fish's Ctrl+→. `None` when there is no
    /// suggestion, the input is sensitive, or the cursor is not at the
    /// end of the input line (accepting mid-line would insert at the
    /// wrong place; the arrow then just moves the cursor).
    fn accepted_suggestion(&self, word: bool) -> Option<String> {
        if self.sensitive_input || self.term.alt_screen.is_some() {
            return None;
        }
        let sug = self.suggestion.as_ref()?;
        let row = self.term.cursor.row.min(self.term.rows.saturating_sub(1));
        let line = &self.term.screen[row];
        let after = self.term.cursor.col.min(line.len());
        if line[after..].iter().any(|c| c.c != ' ') {
            return None;
        }
        let accepted = if word {
            accept_word_prefix(sug).to_string()
        } else {
            sug.clone()
        };
        (!accepted.is_empty()).then_some(accepted)
    }

    fn update_suggestion(&mut self) {
        if self.sensitive_input || self.term.alt_screen.is_some() {
            self.suggestion = None;
            return;
        }
        self.suggestion = self.history.suggest(&self.line);
    }
}

impl Tab {
    fn new_with_history(
        pty: PtyHandle,
        cols: usize,
        rows: usize,
        theme: &Theme,
        index: usize,
        id: u64,
        history: CommandHistory,
    ) -> Self {
        let pane = Pane::new_with_history(0, pty, cols, rows, theme, history);
        Self {
            id,
            panes: vec![pane],
            root: PaneNode::Leaf(0),
            active_pane_id: 0,
            next_pane_id: 1,
            title: format!("Shell {}", index + 1),
            custom_title: None,
            color: None,
            new_tab_title_pending: false,
            initial_cwd: None,
        }
    }

    fn active_pane(&self) -> &Pane {
        let id = self.active_pane_id;
        self.panes.iter().find(|p| p.id == id).unwrap_or(&self.panes[0])
    }

    fn active_pane_mut(&mut self) -> &mut Pane {
        let id = self.active_pane_id;
        let idx = self.panes.iter().position(|p| p.id == id).unwrap_or(0);
        &mut self.panes[idx]
    }

    fn pane_mut(&mut self, id: usize) -> Option<&mut Pane> {
        self.panes.iter_mut().find(|p| p.id == id)
    }

    fn remove_pane(&mut self, id: usize) {
        if let Some(new_root) = PaneNode::prune(std::mem::replace(&mut self.root, PaneNode::Leaf(0)), id) {
            self.root = new_root;
        }
        self.panes.retain(|p| p.id != id);
        if !self.panes.iter().any(|p| p.id == self.active_pane_id) {
            // Removing the last pane empties the tab (its shell exited and
            // drain_ptys drops the whole tab right after this call). Indexing
            // `panes[0]` here panicked — guard it instead.
            if let Some(first) = self.panes.first() {
                self.active_pane_id = first.id;
            }
        }
    }

    fn display_title(&self) -> String {
        self.custom_title
            .clone()
            .unwrap_or_else(|| self.title.clone())
    }
}

pub struct GlyphApp {
    tabs: Vec<Tab>,
    active: usize,
    font_size: f32,
    cell_w: f32,
    cell_h: f32,
    /// Font size and display scale both affect pixel rounding.
    cell_metrics_key: Option<(f32, f32)>,
    theme: Theme,
    themes: Vec<Theme>,
    startup_dir: String,
    startup_dir_edit: String,
    shell_command: String,
    shell_command_edit: String,
    copy_on_select: bool,
    rendering: crate::rendering::Mode,
    shell_history: CommandHistory,
    pending_history: Option<std::sync::mpsc::Receiver<CommandHistory>>,
    pending_fonts: Option<std::sync::mpsc::Receiver<FontDefinitions>>,
    first_frame: bool,
    cursor_style: String,
    show_settings: bool,
    settings_tab: SettingsTab,
    status_message: Option<(String, std::time::Instant)>,
    rename_open: bool,
    rename_text: String,
    /// One-shot flag: select all the rename text the first frame the modal
    /// is shown after opening it (consumed when applied, never re-applied).
    rename_select_all: bool,
    /// Tab color shown as selected inside the rename modal. Picks apply
    /// to the tab immediately (as in the old standalone color modal);
    /// "Guardar" writes the same pending value along with the name.
    pending_tab_color: Option<Color32>,
    split_open: bool,
    /// Index of the tab currently being dragged to reorder (updated as
    /// it swaps past neighbours), `None` when no tab drag is in flight.
    drag_tab_idx: Option<usize>,
    /// Last single tab click (tab id, egui time, position) for manual
    /// double-click detection: two quick clicks at nearly the same
    /// spot open the tab editor; a lone click on the active tab does
    /// nothing. Cleared when the editor opens, so a click right after
    /// closing the modal cannot instantly reopen it.
    last_tab_click: Option<(u64, f64, egui::Pos2)>,
    /// While dragging a tab: pointer x at grab time and the tab's slot
    /// left edge then. The dragged tab is painted following the pointer
    /// from the grab point (not just after the first swap), and its
    /// FLIP entry tracks the painted position so dropping glides it
    /// into its slot.
    drag_follow_start_pos: Option<f32>,
    drag_follow_origin_left: Option<f32>,
    /// Next stable tab id to hand out (see `Tab::id`).
    next_tab_id: u64,
    /// Per-tab animated left edge (screen coords) for smooth tab
    /// displacement (FLIP): eased toward the layout slot each frame so
    /// reorders/opens/closes slide instead of jumping.
    tab_anim_left: HashMap<u64, f32>,
    /// Tab bar scroll offset last frame; a change snaps the animation
    /// to the slots so scrolling never leaves tabs trailing behind.
    last_tab_scroll_offset: f32,
    /// Set when the last tab/pane is closed: the window itself should
    /// close (like Terminal.app ⌘W on the last tab). Processed at the
    /// top of `update`, where a viewport command can be sent.
    exit_requested: bool,
    custom_color: String,
    last_viewport_title: String,
    dragging_window: bool,
    drag_press_pos: Option<egui::Pos2>,
    window_state_restored: bool,
    saved_window: (f32, f32, bool, bool),
    saved_window_at: std::time::Instant,
    ctx: Option<egui::Context>,
    dock_icon_frames: u32,
    /// Last known window focus state, used to re-assert the Dock icon when the
    /// app becomes active again (AppKit may drop it while idle).
    window_focused: bool,
    glyph_prompt: bool,
    prompt_style: String,
    /// Set when a PTY produced output this frame; drives event-driven
    /// repaints so idle windows do not render at 60 FPS.
    pty_activity: bool,
    /// Rects of the active tab's panes from the last rendered frame; used to
    /// route file drops to the pane under the cursor (split panes).
    pane_rects: Vec<(usize, egui::Rect)>,
    /// Tab index the cached `pane_rects` belong to, so focus navigation never
    /// uses geometry from a tab that was just switched away from.
    pane_rects_tab: Option<usize>,
    shortcuts: Shortcuts,
    /// Action whose shortcut is being recorded in the settings UI.
    rebinding_shortcut: Option<Action>,
    /// Inline error shown while recording (duplicate combination).
    shortcut_error: Option<String>,
}

pub(crate) struct Startup {
    config: AppConfig,
    fonts: Option<std::sync::mpsc::Receiver<FontDefinitions>>,
    history: Option<std::sync::mpsc::Receiver<CommandHistory>>,
}

// Consume only completed results, including when a worker exited early.
fn ready<T>(slot: &mut Option<std::sync::mpsc::Receiver<T>>) -> Option<T> {
    match slot.as_ref()?.try_recv() {
        Ok(value) => { *slot = None; Some(value) }
        Err(std::sync::mpsc::TryRecvError::Disconnected) => { *slot = None; None }
        Err(std::sync::mpsc::TryRecvError::Empty) => None,
    }
}

fn background<T: Send + 'static>(name: &str, load: impl FnOnce() -> T + Send + 'static)
    -> std::sync::mpsc::Receiver<T>
{
    let (tx, rx) = std::sync::mpsc::channel();
    if let Err(err) = std::thread::Builder::new().name(name.into()).spawn(move || {
        let _ = tx.send(load());
    }) {
        log::warn!("Could not start {name}: {err}");
    }
    rx
}

impl Startup {
    pub(crate) fn new() -> Self {
        let config = load_config();
        #[cfg(target_os = "linux")]
        crate::rendering::configure(config.rendering);
        Self { config, fonts: None, history: None }
    }

    pub(crate) fn spawn_params(&self) -> (Option<String>, Option<String>) {
        config::initial_spawn_params(&self.config)
    }

    pub(crate) fn initial_size(&self) -> [f32; 2] {
        let [w, h] = [self.config.window_width, self.config.window_height];
        if w >= 500.0 && h >= 300.0 { [w, h] } else { [1100.0, 720.0] }
    }

    pub(crate) fn prepare(mut self) -> Self {
        self.fonts = Some(background("glyph-fonts", || {
            let fonts = build_font_definitions();
            crate::timing("fonts ready");
            fonts
        }));
        self.history = self.config.command_history.then(history_worker);
        self
    }
}

fn history_worker() -> std::sync::mpsc::Receiver<CommandHistory> {
    background("glyph-history", || {
        let history = CommandHistory::load(true, load_shell_history);
        crate::timing("history ready");
        history
    })
}

impl GlyphApp {
    fn poll_startup(&mut self, ctx: &egui::Context) {
        if let Some(history) = ready(&mut self.pending_history) {
            for tab in &mut self.tabs {
                for pane in &mut tab.panes {
                    pane.history.append_older(&history);
                    pane.update_suggestion();
                }
            }
            self.shell_history = history;
        }
        if let Some(fonts) = ready(&mut self.pending_fonts) {
            ctx.set_fonts(fonts);
            self.cell_metrics_key = None;
            ctx.request_repaint();
        }
        if self.pending_fonts.is_some() || self.pending_history.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(32));
        }
    }

    pub(crate) fn new(cc: &eframe::CreationContext<'_>, mut startup: Startup, pty: PtyHandle, cols: usize, rows: usize) -> Self {
        let cfg = startup.config;
        let fonts = ready(&mut startup.fonts).unwrap_or_else(primary_fonts);
        let shell_history = ready(&mut startup.history)
            .unwrap_or_else(|| CommandHistory::load(cfg.command_history, VecDeque::new));
        let themes = Theme::presets();
        let theme = themes.iter().find(|t| t.name == cfg.theme_name).cloned().unwrap_or_else(Theme::dracula);
        cc.egui_ctx.set_fonts(fonts);
        setup_style(&cc.egui_ctx, &theme);
        // Replace winit's minimal default menu with Glyph's native macOS menu
        // bar (Ajustes, terminal actions and window controls).
        #[cfg(target_os = "macos")]
        crate::macos_window::install_menu(&cc.egui_ctx);
        let mut first = Tab::new_with_history(pty, cols, rows, &theme, 0, 0, shell_history.clone());
        first.panes[0].term.max_scrollback = cfg.max_scrollback;
        first.new_tab_title_pending = true;
        first.initial_cwd = first.panes[0].pty.cwd();
        let cwd = first.initial_cwd.clone()
            .or_else(|| first.panes[0].term.cwd());
        let fallback = first.panes[0].term.title.clone();
        first.title = resolve_tab_title(
            &mut first.new_tab_title_pending,
            &mut first.initial_cwd,
            cwd,
            fallback,
        );
        let app = Self {
            tabs: vec![first],
            active: 0,
            font_size: cfg.font_size,
            cell_w: 0.0,
            cell_h: 0.0,
            cell_metrics_key: None,
            theme,
            themes,
            startup_dir: cfg.startup_dir.clone(),
            startup_dir_edit: cfg.startup_dir.clone(),
            shell_command: cfg.shell_command.clone(),
            shell_command_edit: cfg.shell_command.clone(),
            copy_on_select: cfg.copy_on_select,
            rendering: cfg.rendering,
            shell_history,
            pending_history: startup.history,
            pending_fonts: startup.fonts,
            first_frame: true,
            cursor_style: cfg.cursor_style.clone(),
            show_settings: false,
            settings_tab: SettingsTab::Temas,
            status_message: None,
            rename_open: false,
            rename_text: String::new(),
            rename_select_all: false,
            pending_tab_color: None,
            split_open: false,
            drag_tab_idx: None,
            last_tab_click: None,
            drag_follow_start_pos: None,
            drag_follow_origin_left: None,
            next_tab_id: 1,
            tab_anim_left: HashMap::new(),
            last_tab_scroll_offset: 0.0,
            exit_requested: false,
            custom_color: String::new(),
            last_viewport_title: String::new(),
            dragging_window: false,
            drag_press_pos: None,
            window_state_restored: false,
            saved_window: (
                cfg.window_width,
                cfg.window_height,
                cfg.window_maximized,
                cfg.window_fullscreen,
            ),
            saved_window_at: std::time::Instant::now(),
            ctx: Some(cc.egui_ctx.clone()),
            dock_icon_frames: 0,
            window_focused: false,
            glyph_prompt: cfg.glyph_prompt,
            prompt_style: cfg.prompt_style.clone(),
            pty_activity: false,
            pane_rects: Vec::new(),
            pane_rects_tab: None,
            shortcuts: cfg.shortcuts.clone(),
            rebinding_shortcut: None,
            shortcut_error: None,
        };
        for tab in &app.tabs {
            for pane in &tab.panes {
                app.wire_pty_wake(&pane.pty);
            }
        }
        app
    }

    /// Wake the UI thread whenever a PTY produces output so the app can sleep
    /// between frames while staying responsive to shell output.
    fn wire_pty_wake(&self, pty: &PtyHandle) {
        if let Some(ctx) = self.ctx.clone() {
            pty.set_wake(move || ctx.request_repaint());
        }
    }

    fn set_status(&mut self, msg: impl Into<String>) {
        self.status_message = Some((msg.into(), std::time::Instant::now()));
    }

    /// Restore the persisted window geometry/fullscreen state once, on the
    /// first rendered frame (viewport commands need a live context).
    fn restore_window_state(&mut self, ctx: &egui::Context) {
        let (_, _, maximized, fullscreen) = self.saved_window;
        if fullscreen {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
        } else if maximized {
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));

        }
    }

    /// Persist window size / maximized / fullscreen when they change (at most
    /// once per second, so a resize drag does not hammer the config file).
    fn sync_window_state(&mut self, ctx: &egui::Context) {
        let (maximized, fullscreen) = ctx
            .input(|i| (i.viewport().maximized.unwrap_or(false), i.viewport().fullscreen.unwrap_or(false)));
        let (mut w, mut h) = (self.saved_window.0, self.saved_window.1);
        if !maximized && !fullscreen {
            if let Some(rect) = ctx.input(|i| i.viewport().inner_rect) {
                w = rect.width();
                h = rect.height();
            }
        }
        let state = (w, h, maximized, fullscreen);
        if state == self.saved_window || self.saved_window_at.elapsed().as_secs() < 1 {
            return;
        }
        save_config(&AppConfig {
            font_size: self.font_size,
            theme_name: self.theme.name.clone(),
            max_scrollback: self.active_pane().term.max_scrollback,
            startup_dir: self.startup_dir.clone(),
            shell_command: self.shell_command.clone(),
            copy_on_select: self.copy_on_select,
            rendering: self.rendering,
            command_history: self.shell_history.0.is_some(),
            cursor_style: self.cursor_style.clone(),
            window_width: state.0,
            window_height: state.1,
            window_maximized: state.2,
            window_fullscreen: state.3,
            glyph_prompt: self.glyph_prompt,
            prompt_style: self.prompt_style.clone(),
            shortcuts: self.shortcuts.clone(),
        });
        self.saved_window = state;
        self.saved_window_at = std::time::Instant::now();
    }

    fn active_tab(&self) -> &Tab {
        &self.tabs[self.active]
    }

    fn active_pane(&self) -> &Pane {
        self.tabs[self.active].active_pane()
    }

    fn active_pane_mut(&mut self) -> &mut Pane {
        self.tabs[self.active].active_pane_mut()
    }

    fn split_active_pane(&mut self, vertical: bool) {
        // Inherit cwd from the current pane and halve its size
        let (cols, rows, cwd) = {
            let pane = self.active_pane();
            let mut c = pane.last_cols.max(20);
            let mut r = pane.last_rows.max(4);
            if vertical {
                c = (c / 2).max(20);
            } else {
                r = (r / 2).max(4);
            }
            // Fall back to the OSC-reported directory when the OS can't
            // resolve it (Windows has no /proc equivalent).
            (c, r, pane.pty.cwd().or_else(|| pane.term.cwd()))
        };
        let shell = if self.shell_command.trim().is_empty() {
            None
        } else {
            Some(self.shell_command.trim().to_string())
        };
        let cwd = if cwd.is_some() { cwd } else if self.startup_dir.trim().is_empty() { None } else { Some(self.startup_dir.trim().to_string()) };
        let cwd_for_cache = cwd.clone();
        match PtyHandle::spawn(shell, cwd, cols as u16, rows as u16) {
            Ok(pty) => {
                let theme = self.theme.clone();
                let new_id = {
                    let tab = &mut self.tabs[self.active];
                    let id = tab.next_pane_id;
                    tab.next_pane_id += 1;
                    PaneNode::split_leaf(&mut tab.root, tab.active_pane_id, id, vertical);
                    id
                };
                let history = self
                    .active_pane()
                    .history
                    .clone();
                self.tabs[self.active].panes.push(Pane::new_with_history(
                    new_id,
                    pty,
                    cols,
                    rows,
                    &theme,
                    history,
                ));
                // Seed the cwd cache with the spawn resolution (same reasoning
                // as in new_tab) so the title never shows a stale directory.
                self.tabs[self.active].panes.last_mut().unwrap().cwd_cache = cwd_for_cache;
                self.tabs[self.active].active_pane_id = new_id;
                let pane = self.tabs[self.active].panes.last().unwrap();
                self.wire_pty_wake(&pane.pty);
                self.set_status(if vertical { "Panel dividido (columnas)" } else { "Panel dividido (filas)" });
            }
            Err(e) => self.set_status(format!("No se pudo dividir: {e}")),
        }
    }

    fn close_active_pane(&mut self) {
        if self.tabs[self.active].panes.len() <= 1 {
            self.close_tab();
            return;
        }
        let id = self.tabs[self.active].active_pane_id;
        self.tabs[self.active].remove_pane(id);
        self.set_status("Panel cerrado".to_string());
    }

    /// Move keyboard focus to the nearest pane in the given direction
    /// (Shift+arrows by default). Uses the pane rectangles from the last
    /// rendered frame so nested split layouts behave spatially.
    fn focus_pane(&mut self, action: Action, ctx: &egui::Context) {
        if self.pane_rects_tab != Some(self.active) {
            return;
        }
        let current_id = self.tabs[self.active].active_pane_id;
        if self.tabs[self.active].panes.len() <= 1 {
            return;
        }
        let rects: Vec<(usize, egui::Rect)> = self
            .pane_rects
            .iter()
            .copied()
            .filter(|(id, _)| {
                self.tabs[self.active]
                    .panes
                    .iter()
                    .any(|p| p.id == *id)
            })
            .collect();
        let Some((_, current_rect)) = rects.iter().find(|(id, _)| *id == current_id) else {
            return;
        };
        let current_rect = *current_rect;
        let horizontal = matches!(action, Action::FocusLeft | Action::FocusRight);
        let mut best: Option<(usize, f32, f32)> = None;
        for (id, rect) in rects {
            if id == current_id {
                continue;
            }
            // Only panes sharing the perpendicular axis count as neighbors, so
            // focus never jumps diagonally across the layout.
            let overlaps = if horizontal {
                current_rect.top() < rect.bottom() && rect.top() < current_rect.bottom()
            } else {
                current_rect.left() < rect.right() && rect.left() < current_rect.right()
            };
            if !overlaps {
                continue;
            }
            let a = current_rect.center();
            let b = rect.center();
            let (primary, secondary) = match action {
                Action::FocusLeft => (a.x - b.x, (a.y - b.y).abs()),
                Action::FocusRight => (b.x - a.x, (a.y - b.y).abs()),
                Action::FocusUp => (a.y - b.y, (a.x - b.x).abs()),
                _ => (b.y - a.y, (a.x - b.x).abs()),
            };
            if primary <= 0.5 {
                continue;
            }
            // Nearest pane in the direction; ties break on the smallest
            // perpendicular offset so aligned panes win over diagonal ones.
            let better = match best {
                None => true,
                Some((_, best_primary, best_secondary)) => {
                    primary < best_primary - 0.5
                        || ((primary - best_primary).abs() <= 0.5
                            && secondary < best_secondary)
                }
            };
            if better {
                best = Some((id, primary, secondary));
            }
        }
        if let Some((id, _, _)) = best {
            self.tabs[self.active].active_pane_id = id;
            ctx.request_repaint();
        }
    }

    /// Keyboard resizing of the active split (Ctrl+Shift+arrows by default).
    fn resize_active_pane(&mut self, action: Action, ctx: &egui::Context) {
        let want_vertical = matches!(action, Action::ResizeLeft | Action::ResizeRight);
        let positive = matches!(action, Action::ResizeRight | Action::ResizeDown);
        let pane_id = self.tabs[self.active].active_pane_id;
        if PaneNode::resize_pane(
            &mut self.tabs[self.active].root,
            pane_id,
            want_vertical,
            positive,
            0.04,
        ) {
            ctx.request_repaint();
        }
    }

    /// Record the next key combination pressed while the settings UI is
    /// waiting for one. Escape cancels recording.
    fn capture_shortcut(&mut self, ctx: &egui::Context) {
        let Some(action) = self.rebinding_shortcut else {
            return;
        };
        let events = ctx.input(|i| i.events.clone());
        for ev in events {
            let egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } = ev
            else {
                continue;
            };
            if key == Key::Escape {
                self.rebinding_shortcut = None;
                self.shortcut_error = None;
                return;
            }
            let binding = Binding::new(key, modifiers.ctrl, modifiers.shift, modifiers.alt);
            // A shortcut without any modifier would make the terminal unusable
            // (every letter would trigger an app action); function keys are
            // still allowed on their own.
            let is_function_key = key.name().starts_with('F')
                && key.name().len() > 1
                && key.name()[1..].chars().all(|c| c.is_ascii_digit());
            if !binding.ctrl && !binding.shift && !binding.alt && !is_function_key {
                self.shortcut_error =
                    Some("Añade al menos Ctrl, Alt o Shift a la combinación".to_string());
                continue;
            }
            match self.shortcuts.try_set(action, binding) {
                Ok(()) => {
                    self.rebinding_shortcut = None;
                    self.shortcut_error = None;
                    self.save_settings();
                    self.set_status(format!("Atajo actualizado: {}", action.label()));
                }
                Err(other) => {
                    self.shortcut_error = Some(format!(
                        "Esa combinación ya está asignada a «{}»",
                        other.label()
                    ));
                }
            }
        }
    }

    fn new_tab(&mut self) {
        let cols = self.active_pane().last_cols.max(20);
        let rows = self.active_pane().last_rows.max(8);
        let shell = if self.shell_command.trim().is_empty() {
            None
        } else {
            Some(self.shell_command.trim().to_string())
        };
        let cwd = if self.startup_dir.trim().is_empty() {
            None
        } else {
            Some(self.startup_dir.trim().to_string())
        };
        // Windows: the shell reports its directory via OSC 9;9, so a new tab
        // inherits the current directory. When a startup_dir is
        // configured it still wins. Linux/macOS behavior is unchanged.
        let cwd = if cfg!(windows) && cwd.is_none() {
            self.active_pane().term.cwd()
        } else {
            cwd
        };
        match PtyHandle::spawn(shell, cwd, cols as u16, rows as u16) {
            Ok(pty) => {
                let initial_cwd = pty.cwd();
                self.wire_pty_wake(&pty);
                let index = self.tabs.len();
                let tab_id = self.next_tab_id;
                self.next_tab_id += 1;
                let mut tab = Tab::new_with_history(pty, cols, rows, &self.theme, index, tab_id, self.shell_history.clone());
                tab.panes[0].term.max_scrollback = self.active_pane().term.max_scrollback;
                tab.new_tab_title_pending = true;
                tab.initial_cwd = initial_cwd.clone();
                // Seed the pane's cwd cache with the spawn-time resolution so
                // the tab title is correct on the first frame instead of
                // waiting for the 500 ms throttle to re-run lsof.
                tab.panes[0].cwd_cache = initial_cwd;
                self.tabs.push(tab);
                self.active = self.tabs.len() - 1;
                self.refresh_tab_titles();
                self.set_status(format!("Nueva pestaña {}", index + 1));
            }
            Err(e) => self.set_status(format!("No se pudo crear pestaña: {e}")),
        }
    }

    fn refresh_tab_titles(&mut self) {
        for tab in self.tabs.iter_mut() {
            if tab.custom_title.is_some() {
                continue;
            }
            // The OSC-reported cwd (Windows PowerShell hook) is cheap and
            // always fresh. The PTY-level fallback (lsof on macOS) spawns a
            // subprocess on the UI thread, so it is cached per pane and
            // re-resolved at most every 500 ms — otherwise output bursts
            // (60 FPS frames) would spawn dozens of lsof per second.
            let (cwd, fallback) = {
                let pane = tab.active_pane_mut();
                let cwd = match pane.term.cwd() {
                    Some(cwd) => Some(cwd),
                    None => {
                        if pane.cwd_checked_at.elapsed() >= std::time::Duration::from_millis(500) {
                            pane.cwd_cache = pane.pty.cwd();
                            pane.cwd_checked_at = std::time::Instant::now();
                        }
                        pane.cwd_cache.clone()
                    }
                };
                (cwd, pane.term.title.clone())
            };
            tab.title = resolve_tab_title(
                &mut tab.new_tab_title_pending,
                &mut tab.initial_cwd,
                cwd,
                fallback,
            );
        }
    }

    /// Move the tab at `from` to final index `to`, keeping `active`
    /// pointing at the same tab. Used by drag-to-reorder.
    fn move_tab(&mut self, from: usize, to: usize) {
        if from == to || from >= self.tabs.len() || to >= self.tabs.len() {
            return;
        }
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active = moved_active_index(self.active, from, to);
    }

    fn close_tab(&mut self) {
        if self.tabs.len() == 1 {
            // Closing the last tab closes the window (handled in update).
            self.exit_requested = true;
            return;
        }
        self.tabs.remove(self.active);
        if self.active >= self.tabs.len() {
            self.active = self.tabs.len() - 1;
        }
        self.set_status("Pestaña cerrada".to_string());
    }

    fn save_settings(&self) {
        save_config(&AppConfig {
            font_size: self.font_size,
            theme_name: self.theme.name.clone(),
            max_scrollback: self.active_pane().term.max_scrollback,
            startup_dir: self.startup_dir.clone(),
            shell_command: self.shell_command.clone(),
            copy_on_select: self.copy_on_select,
            rendering: self.rendering,
            command_history: self.shell_history.0.is_some(),
            cursor_style: self.cursor_style.clone(),
            window_width: self.saved_window.0,
            window_height: self.saved_window.1,
            window_maximized: self.saved_window.2,
            window_fullscreen: self.saved_window.3,
            glyph_prompt: self.glyph_prompt,
            prompt_style: self.prompt_style.clone(),
            shortcuts: self.shortcuts.clone(),
        });
    }

    fn apply_theme(&mut self, theme: Theme, ctx: &egui::Context) {
        self.theme = theme.clone();
        for tab in self.tabs.iter_mut() {
            for pane in tab.panes.iter_mut() {
                pane.term.apply_theme(&theme);
            }
        }
        setup_style(ctx, &theme);
        // Regenerate the shell integration files so new tabs pick up the
        // prompt colors of the new theme (existing shells keep theirs).
        ensure_shell_integration(&theme, &self.prompt_style, self.glyph_prompt);
        self.set_status(format!("Tema aplicado: {}", theme.name));
        self.save_settings();
    }

    fn drain_ptys(&mut self) -> bool {
        // The window-closing path (Close viewport command) can let one more
        // frame run after every tab was removed in a previous call — guard
        // the empty state instead of indexing `self.tabs[self.active]`.
        if self.tabs.is_empty() {
            return false;
        }
        let mut dead = Vec::new();
        let mut dead_panes: Vec<usize> = Vec::new();
        let mut got_output = false;
        for (idx, tab) in self.tabs.iter_mut().enumerate() {
            for pane in tab.panes.iter_mut() {
                let mut disconnected = false;
                loop {
                    match pane.pty.rx.try_recv() {
                        Ok(chunk) => {
                            got_output = true;
                            if pane.term.alt_screen.is_none()
                                && chunk.len() <= 8192
                                && looks_like_password_prompt(&chunk)
                            {
                                pane.sensitive_input = true;
                                pane.suggestion = None;
                                pane.line.clear();
                            }
                            pane.term.advance_bytes(&chunk);
                            if [pane.sel_start, pane.sel_end].into_iter().flatten()
                                .any(|pos| pane.term.buffer_line(pos.row).is_none())
                            {
                                pane.sel_start = None;
                                pane.sel_end = None;
                            }
                        }
                        Err(std::sync::mpsc::TryRecvError::Empty) => break,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                            disconnected = true;
                            break;
                        }
                    }
                }
                let responses = std::mem::take(&mut pane.term.responses);
                for r in responses {
                    let _ = pane.pty.write(&r);
                }
                if disconnected {
                    dead_panes.push(pane.id);
                }
            }
            for id in dead_panes.drain(..) {
                tab.remove_pane(id);
            }
            if tab.panes.is_empty() {
                dead.push(idx);
            }
        }
        if !dead.is_empty() {
            let active_dead = dead.contains(&self.active);
            let dead_before_active = dead.iter().filter(|&&i| i < self.active).count();
            let keep: Vec<bool> = (0..self.tabs.len()).map(|i| !dead.contains(&i)).collect();
            let tabs = std::mem::take(&mut self.tabs);
            self.tabs = tabs
                .into_iter()
                .zip(keep)
                .filter_map(|(t, k)| k.then_some(t))
                .collect();
            if self.tabs.is_empty() {
                return false;
            }
            if active_dead {
                self.active = self.active.min(self.tabs.len() - 1);
            } else {
                self.active -= dead_before_active;
            }
            self.set_status("Un proceso de pestaña/panel terminó".to_string());
        }
        self.pty_activity = got_output;
        // Titles can only change when the shell emits something (OSC 7/9;9
        // cwd reports, OSC 0/2 titles, a new prompt). Refreshing every frame
        // was expensive: the PTY-level fallback spawns a subprocess (lsof on
        // macOS), so it must never run on idle or keystroke frames.
        if got_output {
            self.refresh_tab_titles();
        }
        self.active_pane_mut().update_suggestion();
        true
    }

    /// Open the unified tab-edit modal (name + color) for `tab_index`.
    /// The modal operates on `self.active`, so activate the tab first;
    /// this also covers the context-menu/double-click case on an inactive
    /// tab. Seeds the name text (preselected on first frame via
    /// `rename_select_all`) and the pending color from the tab's current
    /// color so Cancel/backdrop/Escape can discard both edits.
    fn open_tab_edit_modal(&mut self, tab_index: usize) {
        if tab_index >= self.tabs.len() {
            return;
        }
        self.active = tab_index;
        self.rename_text = self.tabs[tab_index].display_title();
        self.pending_tab_color = self.tabs[tab_index].color;
        self.custom_color = match self.tabs[tab_index].color {
            Some(c) => format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b()),
            None => "#7c6dff".to_string(),
        };
        self.rename_select_all = true;
        self.rename_open = true;
    }

    fn handle_escapes(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.key_pressed(Key::Escape)) {
            return;
        }
        if self.rename_open {
            self.rename_open = false;
        } else if self.split_open {
            self.split_open = false;
        } else if self.show_settings {
            self.show_settings = false;
        }
    }

    fn handle_window_resize(&mut self, ctx: &egui::Context) {
        // Manual resize for frameless window (needed on X11)
        let Some(pos) = ctx.input(|i| i.pointer.hover_pos().or_else(|| i.pointer.interact_pos())) else { return; };
        let rect = ctx.screen_rect();
        // Generous hit zones: native macOS resize borders are thin and hard
        // to grab on frameless windows, so corners get a wide square and the
        // edges a comfortable band.
        const EDGE: f32 = 8.0;
        const CORNER: f32 = 22.0;
        let left_e = pos.x - rect.left() <= EDGE;
        let right_e = rect.right() - pos.x <= EDGE;
        let top_e = pos.y - rect.top() <= EDGE;
        let bottom_e = rect.bottom() - pos.y <= EDGE;
        let left_c = pos.x - rect.left() <= CORNER;
        let right_c = rect.right() - pos.x <= CORNER;
        let top_c = pos.y - rect.top() <= CORNER;
        let bottom_c = rect.bottom() - pos.y <= CORNER;

        // Corners first (larger squares), then plain edges.
        let (dir, cursor) = match (left_c, right_c, top_c, bottom_c) {
            (true, _, true, _) => (Some(egui::viewport::ResizeDirection::NorthWest), egui::CursorIcon::ResizeNwSe),
            (_, true, true, _) => (Some(egui::viewport::ResizeDirection::NorthEast), egui::CursorIcon::ResizeNeSw),
            (true, _, _, true) => (Some(egui::viewport::ResizeDirection::SouthWest), egui::CursorIcon::ResizeNeSw),
            (_, true, _, true) => (Some(egui::viewport::ResizeDirection::SouthEast), egui::CursorIcon::ResizeNwSe),
            (true, _, _, _) => (Some(egui::viewport::ResizeDirection::West), egui::CursorIcon::ResizeHorizontal),
            (_, true, _, _) => (Some(egui::viewport::ResizeDirection::East), egui::CursorIcon::ResizeHorizontal),
            (_, _, true, _) => (Some(egui::viewport::ResizeDirection::North), egui::CursorIcon::ResizeVertical),
            (_, _, _, true) => (Some(egui::viewport::ResizeDirection::South), egui::CursorIcon::ResizeVertical),
            _ => (None, egui::CursorIcon::Default),
        };
        // Corners first (larger squares), then plain edges. Plain edges only
        // trigger inside their narrower band so clicks near the terminal
        // content (e.g. the bottom prompt row) are not stolen.
        let is_corner = matches!(
            dir,
            Some(egui::viewport::ResizeDirection::NorthWest)
                | Some(egui::viewport::ResizeDirection::NorthEast)
                | Some(egui::viewport::ResizeDirection::SouthWest)
                | Some(egui::viewport::ResizeDirection::SouthEast)
        );
        let within_edge_band = left_e || right_e || top_e || bottom_e;
        let (dir, cursor) = if dir.is_some() && (is_corner || within_edge_band) {
            (dir, cursor)
        } else {
            (None, egui::CursorIcon::Default)
        };

        if let Some(dir) = dir {
            ctx.set_cursor_icon(cursor);
            if ctx.input(|i| i.pointer.primary_pressed()) {
                ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
            }
        }
    }

    fn update_viewport_title(&mut self, ctx: &egui::Context) {
        let title = format!("{} — Glyph", self.active_tab().display_title());
        if title != self.last_viewport_title {
            self.last_viewport_title = title.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
        }
    }

    fn render_toast(&mut self, ctx: &egui::Context) {
        let Some((msg, at)) = self.status_message.clone() else {
            return;
        };
        let elapsed = at.elapsed().as_secs_f32();
        if elapsed > 2.5 {
            self.status_message = None;
            return;
        }
        // Program the next visual milestone (fade start, fade steps, hide)
        // so the toast animates without any periodic frame loop.
        let repaint_in = if elapsed < 2.0 {
            std::time::Duration::from_secs_f32(2.0 - elapsed)
        } else {
            std::time::Duration::from_millis(50)
        };
        ctx.request_repaint_after(repaint_in);
        let alpha = if elapsed > 2.0 {
            ((2.5 - elapsed) / 0.5 * 255.0) as u8
        } else {
            255
        };
        let bg = Color32::from_rgba_unmultiplied(0x14, 0x16, 0x1e, 225);
        egui::Area::new(egui::Id::new("glyph_status_toast"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-16.0, -48.0))
            .show(ctx, |ui| {
                egui::Frame::popup(&ctx.style())
                    .fill(Color32::from_rgba_unmultiplied(
                        bg.r(),
                        bg.g(),
                        bg.b(),
                        alpha,
                    ))
                    .inner_margin(egui::Margin::symmetric(12, 7))
                    .show(ui, |ui| {
                        ui.label(RichText::new(msg).color(TEXT).size(12.0));
                    });
            });
    }

    fn handle_global_shortcuts(&mut self, ctx: &egui::Context) {
        if self.show_settings || self.rename_open || self.split_open {
            return;
        }
        // Evaluate all shortcuts inside the input closure and act afterwards:
        // cloning the whole InputState (events, pointer state, …) every frame
        // was one of the largest per-frame allocations.
        let mut pressed: Vec<Action> = Vec::new();
        let mut ctrl_plus = false;
        let mut f11 = false;
        ctx.input(|i| {
            for action in crate::shortcuts::ACTIONS {
                if self.shortcuts.pressed(action, i) {
                    pressed.push(action);
                }
            }
            ctrl_plus = i.events.iter().any(|ev| {
                matches!(
                    ev,
                    egui::Event::Key {
                        key: Key::Plus,
                        pressed: true,
                        modifiers,
                        ..
                    } if modifiers.ctrl && !modifiers.alt && !modifiers.mac_cmd
                )
            });
            f11 = cfg!(windows) && i.key_pressed(Key::F11);
        });

        // Same semantics as the branch list this replaces: every matching
        // shortcut acts, and tabs/splits conditions are applied after.
        for &action in pressed.iter() {
            match action {
                Action::NewTab => self.new_tab(),
                Action::CloseTab => self.close_tab(),
                Action::SplitVertical => self.split_active_pane(true),
                Action::SplitHorizontal => self.split_active_pane(false),
                Action::SplitMenu => self.split_open = true,
                Action::ClosePane | Action::CloseWindow => self.close_active_pane(),
                Action::FocusLeft | Action::FocusRight | Action::FocusUp | Action::FocusDown => {
                    self.focus_pane(action, ctx);
                }
                Action::RenameTab => {
                    let active = self.active;
                    self.open_tab_edit_modal(active);
                }
                Action::ResizeLeft
                | Action::ResizeRight
                | Action::ResizeUp
                | Action::ResizeDown => {
                    self.resize_active_pane(action, ctx);
                }
                Action::NextTab => {
                    if self.tabs.len() > 1 {
                        self.active = (self.active + 1) % self.tabs.len();
                        ctx.request_repaint();
                    }
                }
                Action::PrevTab => {
                    if self.tabs.len() > 1 {
                        self.active = (self.active + self.tabs.len() - 1) % self.tabs.len();
                        ctx.request_repaint();
                    }
                }
                Action::ZoomOut => {
                    self.font_size = (self.font_size - 1.0).max(8.0);
                    self.save_settings();
                    ctx.request_repaint();
                }
                Action::ZoomReset => {
                    self.font_size = 14.0;
                    self.save_settings();
                    ctx.request_repaint();
                }
                Action::OpenSettings => {
                    self.show_settings = !self.show_settings;
                }
                // ZoomIn is handled below together with the raw Ctrl+Plus
                // event, like the original branch did.
                _ => {}
            }
        }
        if pressed.contains(&Action::ZoomIn) || ctrl_plus {
            self.font_size = (self.font_size + 1.0).min(32.0);
            self.save_settings();
            ctx.request_repaint();
        }
        // F11 toggles fullscreen (Windows convention). Registered as an app
        // shortcut in is_app_shortcut so it never reaches the PTY.
        if f11 {
            let fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fullscreen));
        }
    }

    /// Apply actions clicked in the native macOS menu bar.
    #[cfg(target_os = "macos")]
    fn handle_macos_menu(&mut self, ctx: &egui::Context) {
        use crate::macos_window::MenuCommand;

        let commands = crate::macos_window::take_pending_commands();
        if commands.is_empty() {
            return;
        }
        for command in commands {
            match command {
                MenuCommand::OpenSettings => {
                    self.show_settings = true;
                }
                MenuCommand::NewTab => self.new_tab(),
                MenuCommand::CloseTab => {
                    if self.tabs.len() > 1 {
                        self.close_tab();
                    } else {
                        // ⌘W on the last tab closes the window, like Terminal.app.
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
                MenuCommand::SplitVertical => self.split_active_pane(true),
                MenuCommand::SplitHorizontal => self.split_active_pane(false),
                MenuCommand::ZoomIn => {
                    self.font_size = (self.font_size + 1.0).min(32.0);
                    self.save_settings();
                }
                MenuCommand::ZoomOut => {
                    self.font_size = (self.font_size - 1.0).max(8.0);
                    self.save_settings();
                }
                MenuCommand::ZoomReset => {
                    self.font_size = 14.0;
                    self.save_settings();
                }
                MenuCommand::ToggleMaximized => {
                    let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
                }
                MenuCommand::ToggleFullscreen => {
                    let fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fullscreen));
                }
            }
        }
        // The command may have changed tab/split state after layout was
        // already skipped for this idle frame; render one more frame.
        ctx.request_repaint();
    }

    /// Shortcuts owned by the app chrome — never forwarded to the PTY.
    fn is_app_shortcut(&self, key: Key, m: egui::Modifiers) -> bool {
        // F11 toggles fullscreen on Windows.
        if cfg!(windows) && key == Key::F11 {
            return true;
        }
        if self.shortcuts.is_bound(key, m) {
            return true;
        }
        // Legacy Ctrl++ alias for zoom-in (Ctrl+= is the configurable binding).
        if m.ctrl && !m.alt && key == Key::Plus {
            return true;
        }
        false
    }

    /// True when the active pane has a non-empty text selection.
    fn pane_has_selection(&self) -> bool {
        let pane = self.active_pane();
        matches!((pane.sel_start, pane.sel_end), (Some(s), Some(e)) if s != e)
    }

    /// Copy the active pane's selection to the system clipboard. With no
    /// selection the clipboard is left untouched (and the status bar says so)
    /// instead of dumping the whole scrollback, so a later paste can never
    /// surface unrelated text.
    fn copy_selection_to_clipboard(&mut self, ctx: &egui::Context) -> bool {
        let text = {
            let pane = self.active_pane();
            match (pane.sel_start, pane.sel_end) {
                (Some(s), Some(e)) if s != e => selected_text(&pane.term, s, e),
                _ => String::new(),
            }
        };
        if text.trim().is_empty() {
            self.set_status("Nada seleccionado para copiar".to_string());
            return false;
        }
        ctx.copy_text(text);
        self.set_status("Contenido copiado".to_string());
        true
    }

    /// Delete the active pane's selection from the shell's input line by
    /// sending the equivalent editing keystrokes to the PTY (move to the
    /// selection end, then backspace over it). Returns true when the key
    /// was consumed. Only single-line selections on the live cursor line
    /// qualify — selections in scrollback output or multi-line drags
    /// fall through to normal key handling, since there is no shell
    /// buffer behind them to edit. The range is clamped to the line's
    /// content (prompt and trailing padding excluded) so the backspaces
    /// can never eat characters before the selection.
    fn delete_active_selection(&mut self) -> bool {
        let payload: Option<String> = {
            let pane = self.active_pane_mut();
            let (Some(ss), Some(se)) = (pane.sel_start, pane.sel_end) else {
                return false;
            };
            if pane.term.alt_screen.is_some()
                || pane.term.scroll_offset > 0
                || pane.term.mouse_mode != MouseMode::None
            {
                return false;
            }
            let (s, e) = normalize_selection(ss, se);
            if s.row != e.row || pane.term.live_top() + pane.term.cursor.row != s.row {
                return false;
            }
            let line = &pane.term.screen[pane.term.cursor.row];
            selection_deletion_payload(
                line,
                pane.term.cursor.col,
                s.col,
                e.col,
                pane.term.application_cursor,
            )
        };
        let Some(payload) = payload else {
            return false;
        };
        let pane = self.active_pane_mut();
        pane.sel_start = None;
        pane.sel_end = None;
        self.send_text(&payload);
        true
    }

    fn send_text(&mut self, text: &str) {
        let pane_id = self.tabs[self.active].active_pane_id;
        self.send_text_to_pane(pane_id, text);
    }

    /// Write text into a specific pane's PTY (same semantics as `send_text`).
    fn send_text_to_pane(&mut self, pane_id: usize, text: &str) {
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        let Some(pane) = tab.pane_mut(pane_id) else {
            return;
        };
        pane.term.scroll_view_to_bottom();
        if pane.term.bracketed_paste && text.contains('\n') {
            let mut buf = Vec::new();
            buf.extend_from_slice(b"\x1b[200~");
            buf.extend_from_slice(text.as_bytes());
            buf.extend_from_slice(b"\x1b[201~");
            let _ = pane.pty.write(&buf);
        } else {
            let _ = pane.pty.write(text.as_bytes());
        }
    }

    /// Drag & drop of files from the desktop/file manager: type the dropped
    /// paths into the pane under the cursor (or the focused pane), quoted so
    /// the shell parses them as single arguments (like iTerm2/Windows
    /// Terminal). Dropping is owned by the app, never forwarded as keystrokes.
    fn handle_file_drop(&mut self, ctx: &egui::Context) {
        let (dropped, pointer) = ctx
            .input(|i| (i.raw.dropped_files.clone(), i.pointer.latest_pos()));
        if dropped.is_empty() {
            return;
        }
        // Drops are ignored while a modal owns the window, like keyboard input.
        if self.show_settings || self.rename_open || self.split_open {
            return;
        }
        let Some(payload) = format_dropped_paths(&dropped) else {
            self.set_status("El elemento arrastrado no es un archivo");
            return;
        };
        // Route to the pane under the pointer when the tab has splits.
        let target = {
            let tab = &self.tabs[self.active];
            pointer
                .and_then(|pos| {
                    self.pane_rects
                        .iter()
                        .find(|(_, rect)| rect.contains(pos))
                        .map(|(id, _)| *id)
                })
                .filter(|id| tab.panes.iter().any(|p| p.id == *id))
                .unwrap_or(tab.active_pane_id)
        };
        self.tabs[self.active].active_pane_id = target;
        self.send_text_to_pane(target, &payload);
        let count = dropped.iter().filter(|f| f.path.is_some()).count();
        self.set_status(if count <= 1 {
            "Ruta insertada".to_string()
        } else {
            format!("{count} rutas insertadas")
        });
    }

    fn handle_input(&mut self, ctx: &egui::Context) {
        if self.show_settings || self.rename_open || self.split_open {
            return;
        }

        let events = ctx.input(|i| i.events.clone());
        let mut text_to_send = String::new();
        let mut paste_text: Option<String> = None;
        let mut copy_event = false;
        // Ctrl+Shift+C / Ctrl+Shift+V arrive as plain key events on macOS,
        // where egui-winit only maps Cmd+C/V to the clipboard events.
        let mut copy_key = false;
        let mut paste_key = false;
        // Full-screen apps (nano, vim, less, htop...) own the input:
        // forward everything, no local history/completion features.
        let in_alt_screen = self.active_pane().term.alt_screen.is_some();

        for ev in events {
            match ev {
                egui::Event::Text(t) => {
                    if t.is_empty() || t.chars().all(|c| c.is_control()) {
                        continue;
                    }
                    if t.len() == 1 && t.as_bytes()[0] < 0x20 {
                        continue;
                    }
                    // Typing: let the cursor glide as the echo advances it.
                    self.active_pane_mut().cursor_smooth_next = true;
                    if self.active_pane().term.bracketed_paste && t.contains('\n') {
                        self.send_text(&t);
                    } else {
                        text_to_send.push_str(&t);
                    }
                }
                egui::Event::Copy => {
                    copy_event = true;
                }
                egui::Event::Key {
                    key,
                    pressed: true,
                    repeat,
                    modifiers,
                    ..
                } => {
                    // Ctrl+Shift+C / Ctrl+Shift+V are not intercepted by
                    // egui-winit on macOS (there only Cmd+C/V are), so handle
                    // them here instead of letting them fall through.
                    if modifiers.ctrl && modifiers.shift && key == Key::C {
                        copy_key = true;
                        continue;
                    }
                    if modifiers.ctrl && modifiers.shift && key == Key::V {
                        paste_key = true;
                        continue;
                    }
                    // On Windows, Ctrl+C copies the selection when there is
                    // one (Windows Terminal convention); handled via
                    // Event::Copy below, so never forward it as ^C then.
                    if cfg!(windows)
                        && modifiers.ctrl
                        && !modifiers.alt
                        && key == Key::C
                        && self.pane_has_selection()
                    {
                        continue;
                    }
                    // On Windows, Ctrl+V is paste (Windows Terminal
                    // convention); the synthetic Event::Paste handles it below.
                    if cfg!(windows)
                        && modifiers.ctrl
                        && !modifiers.shift
                        && !modifiers.alt
                        && key == Key::V
                    {
                        continue;
                    }
                    if self.is_app_shortcut(key, modifiers) {
                        continue;
                    }
                    // Navigation from a resting cursor snaps exactly onto
                    // its cell (no trailing glide between letters). If a
                    // glide is already in flight, let it continue to the
                    // new target instead of freezing it mid-move; editing
                    // keys always keep the glide. Last event in a batch wins.
                    match key {
                        Key::ArrowUp
                        | Key::ArrowDown
                        | Key::ArrowLeft
                        | Key::ArrowRight
                        | Key::Home
                        | Key::End
                        | Key::PageUp
                        | Key::PageDown => {
                            let pane = self.active_pane_mut();
                            pane.cursor_smooth_next = pane.cursor_glide_in_flight();
                        }
                        Key::Backspace | Key::Delete => {
                            self.active_pane_mut().cursor_smooth_next = true;
                        }
                        _ => {}
                    }
                    // Quick tab switching by number: Cmd+1..9 on macOS (leaving
                    // Option+1..9 free for |, @, # on European layouts), Alt+1..9 elsewhere.
                    if !repeat {
                        if let Some(idx) =
                            tab_number_shortcut_index(key, modifiers, cfg!(target_os = "macos"))
                        {
                            if idx < self.tabs.len() {
                                self.active = idx;
                                continue;
                            }
                        }
                    }
                    // Accept the ghost suggestion: Tab or → completes it
                    // fully, Ctrl+→ completes one word (fish-style). The
                    // accepted text goes through the normal send path so
                    // it actually reaches the shell (previously Tab only
                    // mutated the local mirror, never the PTY).
                    if !in_alt_screen && !modifiers.alt && !modifiers.command {
                        let word_accept = key == Key::ArrowRight && modifiers.ctrl;
                        let full_accept = (key == Key::Tab && !modifiers.ctrl)
                            || (key == Key::ArrowRight && !modifiers.ctrl);
                        if full_accept || word_accept {
                            if let Some(accepted) =
                                self.active_pane().accepted_suggestion(word_accept)
                            {
                                text_to_send.push_str(&accepted);
                                continue;
                            }
                        }
                    }
                    // History navigation belongs to the shell (zsh/bash/
                    // fish all navigate their real history, including
                    // commands from previous sessions): always forward
                    // ↑/↓, never intercept. (The previous local-history
                    // interception swallowed the first ↑ invisibly, so
                    // navigation only started on the next press.) Just
                    // drop the ghost suggestion now and resync the local
                    // line mirror from the screen once the shell redraws.
                    if (key == Key::ArrowUp || key == Key::ArrowDown) && !in_alt_screen {
                        let pane = self.active_pane_mut();
                        pane.suggestion = None;
                        pane.sync_line_from_screen = true;
                    }
                    // Delete/Backspace with an active selection on the
                    // input line deletes the selection itself (like in
                    // an editor) instead of a single character.
                    if (key == Key::Delete || key == Key::Backspace)
                        && !modifiers.ctrl
                        && !modifiers.alt
                        && !modifiers.command
                        && self.delete_active_selection()
                    {
                        continue;
                    }
                    let is_ctrl_combo = modifiers.ctrl && !modifiers.alt;
                    let is_alt_combo = modifiers.alt;
                    let is_special = is_special_key(key);
                    // macOS composes Option+key into a printable character
                    // (e.g. Option+2 types "@" on Spanish layouts) and egui
                    // delivers it as `Event::Text`. Forwarding the Meta
                    // sequence too makes shells redraw the line, which showed
                    // the character twice ("@@").
                    let option_composes_text = option_composes_text(key, modifiers);
                    if is_ctrl_combo || is_alt_combo || is_special {
                        // Windows AltGr reports Ctrl+Alt together with a Text
                        // event carrying the composed character (@, €, {} on
                        // Spanish layouts). Forwarding the key here would send
                        // garbage bytes, so leave it to the Text event (same
                        // behavior as Windows Terminal).
                        let is_altgr = cfg!(windows) && modifiers.ctrl && modifiers.alt;
                        if !is_altgr && !option_composes_text {
                            if let Some(bytes) = key_to_bytes(
                                key,
                                modifiers,
                                self.active_pane().term.application_cursor,
                            ) {
                                let s = String::from_utf8_lossy(&bytes).to_string();
                                text_to_send.push_str(&s);
                            }
                        }
                    }
                }
                egui::Event::Cut => {
                    // Ctrl+X never arrives as a Key event: egui-winit turns it
                    // into Event::Cut. In a terminal this is ^X (nano: exit).
                    text_to_send.push('\u{18}');
                }
                egui::Event::Paste(text) => paste_text = Some(text),
                _ => {}
            }
        }

        // egui-winit intercepts Ctrl+C/X/V and delivers Event::Copy/Cut/Paste,
        // so those Key events never reach us. Disambiguate with modifiers:
        // Ctrl+C -> ^C (SIGINT), Ctrl+Shift+C -> copy, Ctrl+X -> ^X,
        // Ctrl+V -> ^V, Ctrl+Shift+V / Shift+Insert -> paste clipboard.
        // On macOS Cmd+C/V are the clipboard commands and plain Ctrl+C stays
        // a key event that already reaches the PTY as ^C.
        let (ctrl_held, shift_held) = ctx.input(|i| (i.modifiers.ctrl, i.modifiers.shift));
        let wants_copy = copy_key
            || (copy_event
                && copy_event_is_copy(
                    cfg!(target_os = "macos"),
                    cfg!(windows),
                    ctrl_held,
                    shift_held,
                    self.pane_has_selection(),
                ));
        if wants_copy {
            self.copy_selection_to_clipboard(ctx);
        } else if copy_event && ctrl_held && !text_to_send.contains('\u{03}') {
            // In a terminal, plain Ctrl+C must send SIGINT (ETX, 0x03), not copy.
            text_to_send.push('\u{03}');
        }

        // Ctrl+Shift+V on macOS: egui-winit does not produce Event::Paste for
        // it, so read the system clipboard directly (same helper the context
        // menu uses).
        if paste_key {
            if let Some(text) = read_clipboard_text() {
                paste_text = Some(text);
            } else {
                self.set_status("No se pudo leer el portapapeles".to_string());
            }
        }

        if let Some(text) = paste_text {
            if !paste_key && ctrl_held && !shift_held && !cfg!(windows) {
                // Unix convention: plain Ctrl+V must reach the app as ^V
                // (nano: page down). On Windows it pastes (Windows Terminal
                // convention).
                self.send_text("\u{16}");
            } else {
                let pane = self.active_pane_mut();
                pane.sel_start = None;
                pane.sel_end = None;
                pane.cursor_smooth_next = true;
                self.send_text(&text);
            }
        }

        if !text_to_send.is_empty() {
            {
                let pane = self.active_pane_mut();
                pane.sel_start = None;
                pane.sel_end = None;
                if text_to_send.contains('\u{03}') || text_to_send.contains('\u{04}') {
                    pane.sensitive_input = false;
                }
                if text_to_send.contains('\u{03}') {
                    pane.line.clear();
                    pane.suggestion = None;
                }
            }
            if self.active_pane().term.alt_screen.is_some() {
                // Full-screen app owns the input: no local line tracking
                let pane = self.active_pane_mut();
                if !pane.line.is_empty() {
                    pane.line.clear();
                }
                pane.suggestion = None;
            } else {
                if text_to_send.contains('\r') || text_to_send == "\r" {
                    let line = self.active_pane().line.clone();
                    if !line.trim().is_empty() {
                        self.active_pane_mut().push_input(&line);
                    }
                    self.active_pane_mut().line.clear();
                    self.active_pane_mut().suggestion = None;
                }
                if text_to_send.contains('\u{7f}') {
                    let mut line = self.active_pane().line.clone();
                    line.pop();
                    self.active_pane_mut().line = line;
                    self.active_pane_mut().update_suggestion();
                }
                let mut inserted = false;
                for ch in text_to_send.chars() {
                    if !ch.is_control() {
                        self.active_pane_mut().line.push(ch);
                        inserted = true;
                    }
                }
                // Recompute suggestion when the typed line changed (including backspace).
                if inserted || text_to_send.contains('\u{7f}') {
                    self.active_pane_mut().update_suggestion();
                }
            }
            self.send_text(&text_to_send);
        }
    }

    fn render_tab_bar(&mut self, ctx: &egui::Context) {
        let panel = to_color32(self.theme.panel);
        let term_bg = to_color32(self.theme.bg);
        let border = blend_color(to_color32(self.theme.fg), panel, 0.8);
        let text = to_color32(self.theme.fg);
        let accent = to_color32(self.theme.accent);
        // A tab double-click opens the rename modal; the bar background
        // double-click toggles maximize. Track it so both don't fire.
        let mut tab_double_clicked = false;
        let mut new_tab_clicked = false;
        let mut tab_bar_button_clicked = false;
        let bar_resp = egui::TopBottomPanel::top("tab_bar")
            .exact_height(TAB_BAR_HEIGHT)
            .frame(
                egui::Frame::NONE
                    .fill(panel)
                    .inner_margin(egui::Margin::symmetric(0, 0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let mut switch_to: Option<usize> = None;
                    let mut close_idx: Option<usize> = None;
                    let mut rename_idx: Option<usize> = None;
                    let mut uncolor_idx: Option<usize> = None;
                    let mut menu_split_cols = false;
                    let mut menu_split_rows = false;
                    let mut split_cols = false;
                    let mut split_rows = false;
                    let mut tab_state_changed = false;
                    // Drag-to-reorder state for this frame.
                    let mut tab_rects: Vec<egui::Rect> = Vec::new();
                    let mut drag_tab_idx: Option<usize> = self.drag_tab_idx;
                    let mut drag_started_idx: Option<usize> = None;
                    let mut drag_stopped = false;
                    let mut tab_animating = false;
                    let tab_click_now = ui.ctx().input(|i| i.time);

                    // On macOS the native traffic lights are drawn by AppKit
                    // over the top-left corner of this bar. Reserve their space
                    // so tabs never slide underneath them (in fullscreen the
                    // system hides the lights and tabs use the full width).
                    #[cfg(target_os = "macos")]
                    {
                        let fullscreen = ui.input(|i| i.viewport().fullscreen.unwrap_or(false));
                        ui.add_space(if fullscreen {
                            10.0
                        } else {
                            TRAFFIC_LIGHTS_INSET
                        });
                    }

                    let drag_pointer_x = ui
                        .input(|i| i.pointer.interact_pos().or_else(|| i.pointer.latest_pos()))
                        .map(|p| p.x);
                    let scroll_output = egui::ScrollArea::horizontal()
                        .id_salt("tabs_scroll")
                        .scroll_bar_visibility(egui::containers::scroll_area::ScrollBarVisibility::AlwaysHidden)
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            let bar_h = TAB_BAR_HEIGHT;
                            for (i, tab) in self.tabs.iter().enumerate() {
                                let active = i == self.active;
                                let title = tab.display_title();
                                let short = if title.chars().count() > 24 {
                                    let mut s: String = title.chars().take(22).collect();
                                    s.push('…');
                                    s
                                } else {
                                    title
                                };

                                let font_id = FontId::monospace(14.5);
                                let measure_galley = ui.painter().layout_no_wrap(
                                    short.clone(),
                                    font_id.clone(),
                                    text,
                                );

                                let icon_slot = 24.0;
                                let icon_area = icon_slot + 12.0; // only close button
                                let pad_x = 18.0;
                                let width = pad_x + measure_galley.size().x + icon_area + pad_x;
                                let height = bar_h;
                                let (rect, tab_resp) = ui.allocate_exact_size(
                                    egui::vec2(width, height),
                                    egui::Sense::click_and_drag(),
                                );
                                tab_rects.push(rect);
                                // FLIP animation: ease this tab's painted
                                // left edge toward its layout slot so
                                // reorders/opens/closes slide smoothly.
                                // Hit-testing stays on the layout rect;
                                // only painting is offset. The tab being
                                // dragged instead follows the pointer from
                                // the grab point, and its FLIP entry tracks
                                // the painted spot so dropping glides it
                                // into its slot from under the cursor.
                                let follow_dx: Option<f32> =
                                    if drag_tab_idx == Some(i) {
                                        match (
                                            self.drag_follow_start_pos,
                                            self.drag_follow_origin_left,
                                            drag_pointer_x,
                                        ) {
                                            (Some(sp), Some(ol), Some(px)) => {
                                                Some(ol + (px - sp) - rect.left())
                                            }
                                            _ => None,
                                        }
                                    } else {
                                        None
                                    };
                                let visual_left = {
                                    let entry =
                                        self.tab_anim_left.entry(tab.id).or_insert(rect.left());
                                    if let Some(dx) = follow_dx {
                                        *entry = rect.left() + dx;
                                    } else {
                                        let dt = ui.input(|i| i.stable_dt).clamp(0.0, 0.05);
                                        let t = 1.0 - (-22.0f32 * dt).exp();
                                        *entry += (rect.left() - *entry) * t;
                                        if (*entry - rect.left()).abs() < 0.5 {
                                            *entry = rect.left();
                                        }
                                    }
                                    *entry
                                };
                                let anim_dx = visual_left - rect.left();
                                if anim_dx.abs() >= 0.5 {
                                    tab_animating = true;
                                }
                                let draw_rect = rect.translate(egui::vec2(anim_dx, 0.0));
                                // Paint the dragged tab on its own layer so
                                // it slides over neighbours while following.
                                let painter = if follow_dx.is_some() {
                                    ui.painter().clone().with_layer_id(egui::LayerId::new(
                                        egui::Order::Foreground,
                                        egui::Id::new(("tab_drag_follow", tab.id)),
                                    ))
                                } else {
                                    ui.painter().clone()
                                };
                                let hovered = tab_resp.hovered();
                                let show_icons = active || hovered;
                                let vis = compute_tab_visuals(
                                    active,
                                    hovered,
                                    tab.color,
                                    panel,
                                    term_bg,
                                    text,
                                    accent,
                                );

                                painter.rect_filled(draw_rect, 0.0, vis.bg);

                                // Subtle vertical separator on inactive tabs; active tab paints its own frame.
                                if !active {
                                    painter.line_segment(
                                        [draw_rect.right_top(), draw_rect.right_bottom()],
                                        Stroke::new(1.0_f32, blend_color(border, panel, 0.55)),
                                    );
                                }

                                if let Some(top_color) = vis.top_accent {
                                    let accent_rect = egui::Rect::from_min_max(
                                        draw_rect.left_top(),
                                        egui::pos2(draw_rect.right(), draw_rect.top() + 3.0),
                                    );
                                    painter.rect_filled(accent_rect, 0.0, top_color);
                                }
                                if let Some(edge_color) = vis.side_border {
                                    let stroke = Stroke::new(1.0_f32, edge_color);
                                    painter
                                        .line_segment([draw_rect.left_top(), draw_rect.left_bottom()], stroke);
                                    painter
                                        .line_segment([draw_rect.right_top(), draw_rect.right_bottom()], stroke);
                                }
                                // The tab being dragged gets a stronger
                                // top accent so the grab is visible.
                                if drag_tab_idx == Some(i) {
                                    let grab_rect = egui::Rect::from_min_max(
                                        draw_rect.left_top(),
                                        egui::pos2(draw_rect.right(), draw_rect.top() + 3.0),
                                    );
                                    painter.rect_filled(grab_rect, 0.0, accent);
                                }

                                // title
                                painter.text(
                                    egui::pos2(draw_rect.left() + pad_x, draw_rect.center().y),
                                    egui::Align2::LEFT_CENTER,
                                    short,
                                    font_id,
                                    vis.text,
                                );

                                // action icon inside the tab (right side): only close
                                let icons_color = vis.text;
                                let icons_origin = rect.right() - icon_slot - 10.0;
                                let mut icon_clicked = false;
                                let slot_rect = egui::Rect::from_min_size(
                                    egui::pos2(icons_origin, rect.top()),
                                    egui::vec2(icon_slot, height),
                                );
                                let icon_id = ui.id().with(("tab_action", i, "close"));
                                let icon_resp = ui
                                    .interact(slot_rect, icon_id, egui::Sense::CLICK)
                                    .on_hover_text(if self.tabs.len() == 1 {
                                        "Cerrar terminal"
                                    } else {
                                        "Cerrar pestaña"
                                    });
                                if show_icons {
                                    let paint_slot =
                                        slot_rect.translate(egui::vec2(anim_dx, 0.0));
                                    if icon_resp.hovered() {
                                        let hover_rect = egui::Rect::from_center_size(
                                            paint_slot.center(),
                                            egui::vec2(20.0, 20.0),
                                        );
                                        painter.rect_filled(
                                            hover_rect,
                                            5.0,
                                            hover_overlay(panel, 18),
                                        );
                                    }
                                    let icon_rect = egui::Rect::from_center_size(
                                        paint_slot.center(),
                                        egui::vec2(15.0, 15.0),
                                    );
                                    icons::paint(
                                        &painter,
                                        Icon::Close,
                                        icon_rect,
                                        icons_color,
                                    );
                                }
                                if icon_resp.clicked_by(egui::PointerButton::Primary) {
                                    icon_clicked = true;
                                    close_idx = Some(i);
                                    tab_bar_button_clicked = true;
                                }

                                // Right-click context menu on tab
                                let mut menu_rename = false;
                                let mut menu_uncolor = false;
                                let mut menu_close = false;
                                tab_resp.context_menu(|ui| {
                                    ui.set_min_width(170.0);
                                    if ui.button("Renombrar pestaña").clicked() {
                                        menu_rename = true;
                                        ui.close_menu();
                                    }
                                    ui.separator();
                                    if ui.button("Dividir lado a lado").clicked() {
                                        menu_split_cols = true;
                                        ui.close_menu();
                                    }
                                    if ui.button("Dividir arriba y abajo").clicked() {
                                        menu_split_rows = true;
                                        ui.close_menu();
                                    }
                                    if tab.color.is_some() {
                                        ui.separator();
                                        if ui.button("Quitar color").clicked() {
                                            menu_uncolor = true;
                                            ui.close_menu();
                                        }
                                    }
                                    ui.separator();
                                    if ui.button("Cerrar pestaña").clicked() {
                                        menu_close = true;
                                        ui.close_menu();
                                    }
                                });
                                if menu_rename {
                                    rename_idx = Some(i);
                                }
                                if menu_uncolor {
                                    uncolor_idx = Some(i);
                                }
                                if menu_split_cols {
                                    split_cols = true;
                                }
                                if menu_split_rows {
                                    split_rows = true;
                                }
                                if menu_close {
                                    close_idx = Some(i);
                                }

                                if !icon_clicked && tab_resp.drag_started() {
                                    drag_tab_idx = Some(i);
                                    drag_started_idx = Some(i);
                                    self.last_tab_click = None;
                                }
                                if !icon_clicked && tab_resp.drag_stopped() {
                                    drag_stopped = true;
                                }

                                if !icon_clicked
                                    && tab_resp.clicked_by(egui::PointerButton::Primary)
                                {
                                    // Manual double-click detection (two
                                    // quick clicks at nearly the same spot
                                    // on the same tab). egui's built-in
                                    // count also fires triple-clicks and
                                    // keeps counting across a modal
                                    // open/close, which made a single click
                                    // on the already-active tab reopen the
                                    // editor — too sensitive. A lone click
                                    // just activates/focuses the tab.
                                    let click_pos = tab_resp.interact_pointer_pos();
                                    let is_double = match (self.last_tab_click, click_pos) {
                                        (Some((last_id, last_time, last_pos)), Some(pos))
                                            if last_id == tab.id
                                                && tab_click_now - last_time <= 0.5
                                                && pos.distance(last_pos) <= 24.0 =>
                                        {
                                            true
                                        }
                                        _ => false,
                                    };
                                    if is_double {
                                        rename_idx = Some(i);
                                        tab_double_clicked = true;
                                        self.last_tab_click = None;
                                    } else {
                                        switch_to = Some(i);
                                        if let Some(pos) = click_pos {
                                            self.last_tab_click =
                                                Some((tab.id, tab_click_now, pos));
                                        }
                                    }
                                }
                            }

                            // "+" new tab button next to last tab
                            let plus_w = 56.0;
                            let (plus_rect, plus_resp) = ui
                                .allocate_exact_size(egui::vec2(plus_w, bar_h), egui::Sense::CLICK);
                            let plus_hover = plus_resp.hovered();
                            let plus_bg = if plus_hover {
                                hover_overlay(panel, 10)
                            } else {
                                Color32::TRANSPARENT
                            };
                            ui.painter().rect_filled(plus_rect, 0.0, plus_bg);
                            ui.painter().line_segment(
                                [plus_rect.right_top(), plus_rect.right_bottom()],
                                Stroke::new(1.0, blend_color(border, panel, 0.55)),
                            );
                            let plus_icon_rect = egui::Rect::from_center_size(
                                plus_rect.center(),
                                egui::vec2(16.0, 16.0),
                            );
                            icons::paint(
                                &ui.painter(),
                                Icon::Plus,
                                plus_icon_rect,
                                if plus_hover { accent } else { text },
                            );
                            if plus_resp
                                .on_hover_text(format!(
                                    "Nueva pestaña ({})",
                                    self.shortcuts.binding(Action::NewTab).display()
                                ))
                                .clicked_by(egui::PointerButton::Primary)
                            {
                                new_tab_clicked = true;
                                tab_bar_button_clicked = true;
                            }
                        });

                    // On macOS the window controls are the native traffic
                    // lights and Ajustes lives in the native menu bar, so the
                    // custom buttons are only drawn on Linux/Windows.
                    #[cfg(not(target_os = "macos"))]
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        // Window controls (integrated)
                        let btn_h = ui.available_height();
                        let btn_size = egui::vec2(52.0, btn_h);
                        let close_resp =
                            window_control_button(ui, btn_size, WindowControl::Close, panel, text);
                        let max_resp =
                            window_control_button(ui, btn_size, WindowControl::Maximize, panel, text);
                        let min_resp =
                            window_control_button(ui, btn_size, WindowControl::Minimize, panel, text);

                        if close_resp.clicked_by(egui::PointerButton::Primary) {
                            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                            tab_bar_button_clicked = true;
                        }
                        if max_resp.clicked_by(egui::PointerButton::Primary) {
                            let maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
                            ui.ctx()
                                .send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
                            tab_bar_button_clicked = true;
                        }
                        if min_resp.clicked_by(egui::PointerButton::Primary) {
                            ui.ctx()
                                .send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                            tab_bar_button_clicked = true;
                        }

                        let (gear_rect, gear_resp) =
                            ui.allocate_exact_size(egui::vec2(50.0, ui.available_height()), egui::Sense::CLICK);
                        let hovered = gear_resp.hovered();
                        if hovered {
                            ui.painter()
                                .rect_filled(gear_rect, 0.0, hover_overlay(panel, 10));
                        }
                        ui.painter().line_segment(
                            [gear_rect.left_top(), gear_rect.left_bottom()],
                            Stroke::new(1.0_f32, blend_color(border, panel, 0.55)),
                        );
                        let icon_rect = egui::Rect::from_center_size(
                            gear_rect.center(),
                            egui::vec2(16.0, 16.0),
                        );
                        icons::paint(
                            &ui.painter(),
                            Icon::Gear,
                            icon_rect,
                            if hovered { accent } else { text },
                        );
                        if gear_resp
                            .on_hover_text(format!(
                                "Ajustes ({})",
                                self.shortcuts.binding(Action::OpenSettings).display()
                            ))
                            .clicked_by(egui::PointerButton::Primary)
                        {
                            self.show_settings = !self.show_settings;
                            tab_bar_button_clicked = true;
                        }
                    });

                    // Scrolling the tab strip snaps the FLIP animation to
                    // the slots (no trailing lag while scrolling), and
                    // stale per-tab animation entries are pruned.
                    if (scroll_output.state.offset.x - self.last_tab_scroll_offset).abs() > 0.5 {
                        for (idx, rect) in tab_rects.iter().enumerate() {
                            if let Some(tab) = self.tabs.get(idx) {
                                self.tab_anim_left.insert(tab.id, rect.left());
                            }
                        }
                        tab_state_changed = true;
                    }
                    self.last_tab_scroll_offset = scroll_output.state.offset.x;
                    self.tab_anim_left
                        .retain(|id, _| self.tabs.iter().any(|t| t.id == *id));
                    if tab_animating {
                        ctx.request_repaint_after(std::time::Duration::from_millis(16));
                    }

                    // Drag-to-reorder: grabbing a tab activates it, then
                    // it swaps past every tab whose centre the pointer
                    // has crossed (among the other tabs' current rects).
                    if let Some(started) = drag_started_idx {
                        self.active = started;
                        tab_state_changed = true;
                        // Anchor the follow-the-pointer painting at the
                        // grab point and the tab's pre-drag slot.
                        self.drag_follow_start_pos = drag_pointer_x;
                        self.drag_follow_origin_left =
                            tab_rects.get(started).map(|r| r.left());
                    }
                    if let Some(mut drag_idx) = drag_tab_idx {
                        if let Some(pos) = ctx
                            .input(|i| i.pointer.interact_pos().or_else(|| i.pointer.latest_pos()))
                        {
                            let in_bar_y = tab_rects
                                .get(drag_idx)
                                .map(|r| pos.y >= r.top() && pos.y <= r.bottom())
                                .unwrap_or(false);
                            if in_bar_y {
                                let mut target = 0usize;
                                for (j, rect) in tab_rects.iter().enumerate() {
                                    if j != drag_idx && pos.x > rect.center().x {
                                        target += 1;
                                    }
                                }
                                if target != drag_idx && target < self.tabs.len() {
                                    self.move_tab(drag_idx, target);
                                    drag_idx = target;
                                    tab_state_changed = true;
                                }
                            }
                        }
                        self.drag_tab_idx = if drag_stopped {
                            None
                        } else {
                            Some(drag_idx)
                        };
                        if drag_stopped {
                            // FLIP entry already tracks the painted spot,
                            // so the tab now glides into its slot.
                            self.drag_follow_start_pos = None;
                            self.drag_follow_origin_left = None;
                        }
                        if self.drag_tab_idx.is_some() {
                            ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                        }
                    }

                    if split_cols {
                        self.split_active_pane(true);
                        tab_state_changed = true;
                    }
                    if split_rows {
                        self.split_active_pane(false);
                        tab_state_changed = true;
                    }
                    if new_tab_clicked {
                        self.new_tab();
                        tab_state_changed = true;
                    }
                    if let Some(i) = switch_to {
                        self.active = i;
                        tab_state_changed = true;
                    }
                    if let Some(i) = close_idx {
                        self.active = i;
                        self.close_tab();
                        tab_state_changed = true;
                    }
                    if let Some(i) = uncolor_idx {
                        self.tabs[i].color = None;
                        self.set_status("Color de pestaña quitado".to_string());
                        tab_state_changed = true;
                    }
                    if let Some(i) = rename_idx {
                        self.open_tab_edit_modal(i);
                        tab_state_changed = true;
                    }
                    if tab_state_changed {
                        // Tab state is applied after the bar and terminal were
                        // laid out for this frame. Schedule one follow-up frame
                        // so the new selection/new/closed tab is visible
                        // immediately instead of waiting for the next input
                        // event (idle windows intentionally schedule no frames).
                        ctx.request_repaint();
                    }
                    let _ = rename_idx;
                });
            })
            .response;

        // Allow dragging/maximize by interacting with top bar empty space.
        // Send StartDrag only once per gesture to avoid X11 "stuck drag".
        let bar_rect = bar_resp.rect;
        let pointer_pos = ctx.input(|i| i.pointer.interact_pos().or_else(|| i.pointer.latest_pos()));
        let in_bar = pointer_pos.map(|p| bar_rect.contains(p)).unwrap_or(false);
        let primary_down = ctx.input(|i| i.pointer.primary_down());
        let fresh_press = ctx.input(|i| i.pointer.primary_pressed());
        let double_clicked = ctx.input(|i| {
            i.pointer
                .button_double_clicked(egui::PointerButton::Primary)
        });
        let wants_pointer = ctx.wants_pointer_input();
        // Right-side window controls (gear + min/max/close) are interactive
        // on non-macOS; don't let a double-click there trigger a bar toggle.
        #[cfg(not(target_os = "macos"))]
        let over_window_controls = pointer_pos
            .map(|p| p.x >= bar_rect.right() - 206.0)
            .unwrap_or(false);
        #[cfg(target_os = "macos")]
        let over_window_controls = false;
        // Re-arm on a fresh press or when the button is up. On X11 the WM can
        // swallow the release while a _NET_WM_MOVERESIZE grab is active, so we
        // never rely on seeing the release to allow the next drag.
        if !primary_down || fresh_press {
            self.dragging_window = false;
        }
        if !primary_down {
            self.drag_press_pos = None;
        }
        if in_bar {
            // Double-click maximize is only for empty bar background.
            // Skip when a tab double-click (rename) or any bar button
            // (close/+ /gear/window controls) was the actual target.
            if double_clicked
                && !tab_double_clicked
                && !new_tab_clicked
                && !tab_bar_button_clicked
                && !over_window_controls
            {
                self.dragging_window = false;
                self.drag_press_pos = None;
                // macOS convention: double-clicking the title bar fills the
                // screen; other platforms zoom the window.
                #[cfg(target_os = "macos")]
                {
                    let fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fullscreen));
                }
                #[cfg(not(target_os = "macos"))]
                {
                    let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
                }
            } else if !wants_pointer {
                if fresh_press {
                    // Remember where the press started; the native drag only
                    // begins once the pointer moves, so a double-click (two quick
                    // presses without movement) still reaches egui instead of
                    // being swallowed by the OS drag grab.
                    if let Some(p) = pointer_pos {
                        self.drag_press_pos = Some(p);
                    }
                } else if primary_down {
                    if let (Some(start), Some(p)) = (self.drag_press_pos, pointer_pos) {
                        if p.distance(start) >= 5.0 {
                            self.drag_press_pos = None;
                            self.dragging_window = true;
                            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                        }
                    }
                }
            }
        }
    }

    fn render_terminal(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(to_color32(self.theme.bg))
                    .inner_margin(egui::Margin::same(10)),
            )
            .show(ctx, |ui| {
                self.measure_cell(ui);

                let ctrl = ui.input(|i| i.modifiers.ctrl);
                let scroll_delta = ui.input(|i| i.raw_scroll_delta.y);
                if ctrl && scroll_delta != 0.0 {
                    // Ctrl+scroll: zoom de fuente solo en la terminal
                    let factor = if scroll_delta > 0.0 { 1.12 } else { 1.0 / 1.12 };
                    self.font_size = (self.font_size * factor).clamp(8.0, 32.0);
                    self.save_settings();
                    ui.ctx().request_repaint();
                }

                let (response, painter) = ui.allocate_painter(
                    ui.available_size(),
                    egui::Sense::CLICK | egui::Sense::DRAG,
                );
                let area = response.rect;
                let bg = to_color32(self.theme.bg);
                painter.rect_filled(area, 0.0, bg);

                let border_dim =
                    blend_color(to_color32(self.theme.fg), to_color32(self.theme.bg), 0.92);
                let border = blend_color(to_color32(self.theme.fg), to_color32(self.theme.bg), 0.82);
                let accent = to_color32(self.theme.accent);

                // 1) Layout del árbol de paneles + divisores arrastrables
                let mut pane_rects: Vec<(usize, egui::Rect)> = Vec::new();
                {
                    let tab = &mut self.tabs[self.active];
                    layout_interact(
                        ui,
                        &painter,
                        &mut tab.root,
                        area,
                        self.active,
                        0,
                        &mut pane_rects,
                        accent,
                        border,
                        border_dim,
                    );
                }
                // Fresh rects for the file-drop handler of the next frame
                // (drops must reach the pane under the cursor). Assigned
                // after the render loop below to avoid cloning per frame.
                self.pane_rects_tab = Some(self.active);

                // 2) Render de cada panel
                let mut focus_req: Option<usize> = None;
                let mut copy_text: Option<String> = None;
                let mut close_pane: Option<usize> = None;
                let mut statuses: Vec<String> = Vec::new();
                for (pane_id, rect) in &pane_rects {
                    let out = self.render_pane(
                        ui,
                        &painter,
                        *pane_id,
                        *rect,
                        self.active,
                        ctrl,
                        scroll_delta,
                    );
                    if out.focus {
                        focus_req = Some(*pane_id);
                    }
                    if let Some(t) = out.copy_text {
                        copy_text = Some(t);
                    }
                    if out.close {
                        close_pane = Some(*pane_id);
                    }
                    if let Some(st) = out.status {
                        statuses.push(st);
                    }
                }
                self.pane_rects = pane_rects;

                // 3) Drag & drop de archivos: overlay de feedback mientras un
                // archivo (o varios) del sistema operativo sobrevuela la
                // terminal; la inserción real la hace handle_file_drop.
                let overlays_open =
                    self.show_settings || self.rename_open || self.split_open;
                // Gate on emptiness first: the common frame has no hovered
                // files and must not clone the Vec at all.
                let has_hovered_files = ui.input(|i| !i.raw.hovered_files.is_empty());
                if has_hovered_files && !overlays_open {
                    let hovered_files = ui.input(|i| i.raw.hovered_files.clone());
                    let count = hovered_files.len();
                    let tint = Color32::from_rgba_unmultiplied(
                        accent.r(),
                        accent.g(),
                        accent.b(),
                        26,
                    );
                    painter.rect_filled(area, 12.0, tint);
                    painter.rect_stroke(
                        area.shrink(6.0),
                        12.0,
                        Stroke::new(1.6, accent),
                        egui::StrokeKind::Inside,
                    );
                    let hint = if count > 1 {
                        format!("Suelta para insertar {count} rutas")
                    } else {
                        "Suelta para insertar la ruta".to_string()
                    };
                    painter.text(
                        area.center(),
                        egui::Align2::CENTER_CENTER,
                        &hint,
                        FontId::proportional(self.font_size + 4.0),
                        to_color32(self.theme.fg),
                    );
                }

                if let Some(id) = focus_req {
                    let changed = self.tabs[self.active].active_pane_id != id;
                    self.tabs[self.active].active_pane_id = id;
                    if changed {
                        // The cursor/active-pane highlight is painted before
                        // this click is applied; repaint once to switch it.
                        ctx.request_repaint();
                    }
                }
                if let (Some(id), true) = (close_pane, !statuses.is_empty() || close_pane.is_some()) {
                    let _ = id;
                }
                if let Some(id) = close_pane {
                    if self.tabs[self.active].panes.len() > 1 {
                        self.tabs[self.active].remove_pane(id);
                        self.set_status("Panel cerrado".to_string());
                    }
                }
                if let Some(text) = copy_text {
                    ctx.copy_text(text);
                    statuses.push("Contenido copiado".to_string());
                }
                for st in statuses {
                    self.set_status(st);
                }
            });
    }

    #[allow(clippy::too_many_arguments)]
    fn render_pane(
        &mut self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        pane_id: usize,
        rect: egui::Rect,
        tab_index: usize,
        ctrl: bool,
        scroll_delta: f32,
    ) -> PaneOut {
        let mut out = PaneOut::default();
        let is_active = self.tabs[tab_index].active_pane_id == pane_id;
        let multiple_panes = self.tabs[tab_index].panes.len() > 1;
        let overlays_open = self.show_settings || self.rename_open || self.split_open;
        let copy_on_select = self.copy_on_select;
        let cursor_style = self.cursor_style.clone();
        let window_focused = ui.ctx().input(|i| i.focused);
        let theme = self.theme.clone();
        let font_id = FontId::monospace(self.font_size);
        let cell_w = self.cell_w;
        let cell_h = self.cell_h;
        let Some(pane) = self.tabs[tab_index].pane_mut(pane_id) else {
            return out;
        };

        // Fit the grid inside the padded area and round down: rounding up (or
        // ignoring the padding) pushed the last row past the pane edge,
        // clipping the bottom of the final line against the window border.
        let cell_pad = 6.0_f32;
        let cols = (((rect.width() - 2.0 * cell_pad) / cell_w).floor() as usize).max(10);
        let rows = (((rect.height() - 2.0 * cell_pad) / cell_h).floor() as usize).max(4);
        if pane.last_cols != cols || pane.last_rows != rows {
            pane.last_cols = cols;
            pane.last_rows = rows;
            pane.sel_start = None;
            pane.sel_end = None;
            pane.term.resize(cols, rows);
            let _ = pane.pty.resize(cols as u16, rows as u16);
        }

        // Center the leftover space within the padded area so every edge keeps
        // at least `cell_pad` of margin.
        let grid_w = cols as f32 * cell_w;
        let grid_h = rows as f32 * cell_h;
        let slack_x = ((rect.width() - grid_w - 2.0 * cell_pad) * 0.5).max(0.0);
        let slack_y = ((rect.height() - grid_h - 2.0 * cell_pad) * 0.5).max(0.0);
        let origin = rect.min + egui::vec2(slack_x + cell_pad, slack_y + cell_pad);

        let pane_resp = ui.interact(
            rect,
            egui::Id::new(("glyph_pane", tab_index, pane.id)),
            egui::Sense::CLICK | egui::Sense::DRAG,
        );
        if pane_resp.clicked_by(egui::PointerButton::Primary) {
            // ⌘/Ctrl+click on a URL opens it in the browser; plain clicks
            // keep focusing the pane and selecting text.
            if ui.input(|i| i.modifiers.command) {
                if let Some(pos) = pane_resp.interact_pointer_pos() {
                    let cell = pos_to_cell(pos, origin, cell_w, cell_h, cols, rows);
                    if let Some(url) = crate::session::url_at_cell(&pane.term, cell.row, cell.col)
                    {
                        crate::session::open_external_url(&url);
                        out.status = Some(format!("Abriendo {url}"));
                    }
                }
            }
            out.focus = true;
        }

        let bg = to_color32(theme.bg);

        // Wheel: app mouse reporting > alternate scroll > local scrollback
        if !ctrl && scroll_delta != 0.0 && pane_resp.hovered() {
            // Turn the smoothed pixel delta into whole lines, keeping the
            // remainder for the next frame. egui spreads a wheel notch over
            // many frames; rounding each frame up to a minimum of one line
            // (and multiplying by 3) made a single notch jump dozens of lines.
            let lines = scroll_lines(&mut pane.scroll_accum, scroll_delta, cell_h);
            let mouse_reporting = pane.term.mouse_mode != MouseMode::None;
            let in_alt = pane.term.alt_screen.is_some();
            if lines == 0 {
                // Sub-line movement: just keep accumulating.
            } else if mouse_reporting {
                let (mode, enc) = (pane.term.mouse_mode, pane.term.mouse_encoding);
                let (col, row) = ui
                    .input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()))
                    .map(|p| {
                        let c = pos_to_cell(p, origin, cell_w, cell_h, cols, rows);
                        (c.col, c.row)
                    })
                    .unwrap_or((0, 0));
                let mods = ui.input(|i| i.modifiers);
                let button = if scroll_delta > 0.0 { 64u8 } else { 65u8 };
                for _ in 0..lines {
                    if let Some(b) =
                        session::encode_mouse_event(mode, enc, button, col, row, true, false, mods)
                    {
                        let _ = pane.pty.write(&b);
                    }
                    if let Some(b) =
                        session::encode_mouse_event(mode, enc, button, col, row, false, false, mods)
                    {
                        let _ = pane.pty.write(&b);
                    }
                }
            } else if in_alt {
                // Alternate scroll: en pantalla alterna la rueda mueve la app
                let seq: &[u8] = if scroll_delta > 0.0 { b"\x1b[A" } else { b"\x1b[B" };
                for _ in 0..lines {
                    let _ = pane.pty.write(seq);
                }
            } else if scroll_delta > 0.0 {
                pane.term.scroll_view_up(lines);
            } else {
                pane.term.scroll_view_down(lines);
            }
        }

        // Mouse reporting: forward clicks/motion to this pane's PTY
        let mouse_reporting = pane.term.mouse_mode != MouseMode::None;
        if mouse_reporting {
            let (pos, mods, pp, pr, sp, sr, mp, mr, pdown) = ui.input(|i| {
                (
                    i.pointer.interact_pos().or_else(|| i.pointer.latest_pos()),
                    i.modifiers,
                    i.pointer.primary_pressed(),
                    i.pointer.primary_released(),
                    i.pointer.secondary_pressed(),
                    i.pointer.secondary_released(),
                    i.pointer.button_pressed(egui::PointerButton::Middle),
                    i.pointer.button_released(egui::PointerButton::Middle),
                    i.pointer.primary_down(),
                )
            });
            if let Some(pos) = pos {
                if rect.contains(pos) {
                    let cell = pos_to_cell(pos, origin, cell_w, cell_h, cols, rows);
                    let mode = pane.term.mouse_mode;
                    let enc = pane.term.mouse_encoding;

                    if pane.last_mouse_cell != Some((cell.col, cell.row)) {
                        let motion_active = matches!(mode, MouseMode::AnyEvent)
                            || (matches!(mode, MouseMode::ButtonEvent) && pdown);
                        if motion_active {
                            if let Some(b) = session::encode_mouse_event(
                                mode, enc, 0, cell.col, cell.row, true, true, mods,
                            ) {
                                let _ = pane.pty.write(&b);
                            }
                        }
                        pane.last_mouse_cell = Some((cell.col, cell.row));
                    }

                    let buttons = [(0u8, pp, pr), (1u8, mp, mr), (2u8, sp, sr)];
                    for (button, pressed, released) in buttons {
                        if pressed {
                            if let Some(b) = session::encode_mouse_event(
                                mode, enc, button, cell.col, cell.row, true, false, mods,
                            ) {
                                let _ = pane.pty.write(&b);
                            }
                        }
                        if released {
                            if let Some(b) = session::encode_mouse_event(
                                mode, enc, button, cell.col, cell.row, false, false, mods,
                            ) {
                                let _ = pane.pty.write(&b);
                            }
                        }
                    }
                }
            }
        } else {
            // Local selection (only meaningful when the app isn't eating the mouse)
            // Double-click selects a word; triple-click selects the whole
            // line content excluding the prompt (like editors, but the
            // prompt is not part of the command worth copying).
            if pane_resp.double_clicked() || pane_resp.triple_clicked() {
                if let Some(pos) = pane_resp.interact_pointer_pos().or_else(|| ui.input(|i| i.pointer.interact_pos())) {
                    let cell = pos_to_cell(pos, origin, cell_w, cell_h, cols, rows);
                    let lines = pane.term.visible_lines_ref();
                    if let Some((Some(line), _)) = lines.get(cell.row) {
                        let (start, end) = if pane_resp.triple_clicked() {
                            crate::session::line_content_range(line)
                        } else {
                            crate::session::word_range_at(line, cell.col)
                        };
                        if start != end || (start < line.len() && line[start].c != ' ') {
                            let cell = cell.in_buffer(&pane.term);
                            pane.sel_start = Some(CellPos { row: cell.row, col: start });
                            pane.sel_end = Some(CellPos { row: cell.row, col: end });
                            if copy_on_select {
                                let text = selected_text(
                                    &pane.term,
                                    CellPos { row: cell.row, col: start },
                                    CellPos { row: cell.row, col: end },
                                );
                                if !text.trim().is_empty() {
                                    out.copy_text = Some(text);
                                }
                            }
                        } else {
                            pane.sel_start = None;
                            pane.sel_end = None;
                        }
                    }
                }
            } else if pane_resp.drag_started() {
                if let Some(pos) = ui.input(|i| i.pointer.press_origin()).or_else(|| pane_resp.interact_pointer_pos()) {
                    let cell = pos_to_cell(pos, origin, cell_w, cell_h, cols, rows);
                    let cell = cell.in_buffer(&pane.term);
                    pane.sel_start = Some(cell);
                    pane.sel_end = Some(cell);
                }
            }
            // Extend selection while dragging. Also auto-scroll when the pointer is
            // held above/below the grid so drag-selection can reach scrollback lines.
            let selection_drag_active = pane.sel_start.is_some()
                && ui.input(|i| i.pointer.primary_down())
                && (pane_resp.dragged() || pane_resp.is_pointer_button_down_on());
            if selection_drag_active {
                if let Some(pos) = ui.input(|i| {
                    i.pointer
                        .interact_pos()
                        .or_else(|| i.pointer.latest_pos())
                        .or_else(|| i.pointer.hover_pos())
                }) {
                    let top_edge = origin.y;
                    let bottom_edge = origin.y + rows as f32 * cell_h;
                    let outside_vertically = pos.y < top_edge || pos.y > bottom_edge;
                    let moved = pane_resp.dragged() || outside_vertically
                        || pane.sel_start != pane.sel_end;
                    if moved {
                        let can_scroll = pane.term.alt_screen.is_none();
                        let offset_before = pane.term.scroll_offset;
                        if can_scroll && pos.y < top_edge && pane.term.scroll_offset < pane.term.scrollback.len() {
                            let dist = (top_edge - pos.y).max(0.0);
                            let lines = ((dist / cell_h).ceil() as usize).clamp(1, 5);
                            pane.term.scroll_view_up(lines);
                        } else if can_scroll && pos.y > bottom_edge && pane.term.scroll_offset > 0 {
                            let dist = (pos.y - bottom_edge).max(0.0);
                            let lines = ((dist / cell_h).ceil() as usize).clamp(1, 5);
                            pane.term.scroll_view_down(lines);
                        }

                        let clamped_y = pos.y.clamp(origin.y, bottom_edge - 0.001);
                        let clamped_pos = egui::pos2(pos.x, clamped_y);
                        let cell = pos_to_cell(clamped_pos, origin, cell_w, cell_h, cols, rows);
                        pane.sel_end = Some(cell.in_buffer(&pane.term));

                        // Only animate while the selection is actually scrolling.
                        // Pointer movement will wake egui again at either boundary.
                        if pane.term.scroll_offset != offset_before {
                            ui.ctx().request_repaint_after(std::time::Duration::from_millis(16));
                        }
                    }
                }
            }
            if pane_resp.drag_stopped() {
                let text = match (pane.sel_start, pane.sel_end) {
                    (Some(s), Some(e)) if s != e => selected_text(&pane.term, s, e),
                    _ => String::new(),
                };
                if text.trim().is_empty() {
                    pane.sel_start = None;
                    pane.sel_end = None;
                } else if copy_on_select {
                    out.copy_text = Some(text);
                }
            }
            if pane_resp.clicked()
                && !pane_resp.double_clicked()
                && !pane_resp.triple_clicked()
            {
                pane.sel_start = None;
                pane.sel_end = None;
            }
        }

        // After ↑/↓ history navigation, the shell has redrawn the
        // recalled line: resync the local mirror from the screen (and
        // refresh the ghost suggestion from the synced text).
        if pane.sync_line_from_screen && pane.term.alt_screen.is_none() {
            pane.sync_line_from_screen = false;
            let cursor_row = pane.term.cursor.row;
            pane.line = crate::session::input_line_text(&pane.term, cursor_row);
            pane.update_suggestion();
        }

        // Resync the line mirror from the screen so the ghost suggestion
        // stays precise: shell-side edits the mirror never sees
        // (Ctrl-W/U/K, shell Tab completion, mid-line edits) otherwise
        // make it stale or misaligned. Gated on a detected prompt (or a
        // blank line) so output lines from running programs are not
        // mistaken for input. Done before the row loop borrows the
        // terminal for painting.
        if !pane.sensitive_input && pane.term.alt_screen.is_none() {
            let term_row = pane.term.cursor.row.min(pane.term.rows.saturating_sub(1));
            let prompt_detected = {
                let row_line = &pane.term.screen[term_row];
                match row_line.iter().rposition(|c| c.c != ' ') {
                    Some(end) => {
                        crate::session::prompt_content_start(row_line, end).is_some()
                    }
                    None => true,
                }
            };
            if prompt_detected {
                pane.line = crate::session::input_line_text(&pane.term, term_row);
                let cursor_at_end = {
                    let row_line = &pane.term.screen[term_row];
                    let after = pane.term.cursor.col.min(row_line.len());
                    !row_line[after..].iter().any(|c| c.c != ' ')
                };
                if cursor_at_end {
                    pane.update_suggestion();
                } else {
                    pane.suggestion = None;
                }
            }
        }

        // Selection highlight range: the exact selection, normalized so the
        // highlight always matches the copied text cell-for-cell (no easing
        // — an animated highlight floated mid-word after double-click and
        // never looked delimited).
        let sel_display = pane.sel_start.zip(pane.sel_end)
            .map(|(s, e)| normalize_selection(s, e));
        let viewport_top = pane.term.viewport_top();

        // Paint rows
        let lines = pane.term.visible_lines_ref();
        for (row_idx, (line_opt, is_cursor_line)) in lines.iter().enumerate() {
            let empty_row: Vec<Cell> = Vec::new();
            let line: &[Cell] = line_opt.map(|l| &l[..]).unwrap_or(&empty_row);
            let y = origin.y + row_idx as f32 * cell_h;

            // background runs
            let mut col = 0usize;
            while col < line.len() {
                let bgc = line[col].effective_bg();
                let start = col;
                while col < line.len() && line[col].effective_bg() == bgc {
                    col += 1;
                }
                if bgc != theme.bg {
                    let x0 = origin.x + start as f32 * cell_w;
                    let x1 = origin.x + col as f32 * cell_w;
                    painter.rect_filled(
                        egui::Rect::from_min_max(
                            egui::pos2(x0, y),
                            egui::pos2(x1, y + cell_h),
                        ),
                        0.0,
                        to_color32(bgc),
                    );
                }
            }

            // selection highlight (exact selection range, cell-aligned)
            if let Some((start, end)) = sel_display {
                let row = viewport_top + row_idx;
                if (start.row..=end.row).contains(&row) {
                    let start_col = if row == start.row { start.col } else { 0 } as f32;
                    let end_col = if row == end.row { end.col } else { cols.saturating_sub(1) } as f32;
                    let x0 = origin.x + start_col * cell_w;
                    let x1 = (origin.x + (end_col + 1.0) * cell_w)
                        .min(origin.x + cols as f32 * cell_w);
                    if x1 > x0 + 0.5 {
                        let sel = to_color32(theme.selection);
                        painter.rect_filled(
                            egui::Rect::from_min_max(
                                egui::pos2(x0, y),
                                egui::pos2(x1, y + cell_h),
                            ),
                            0.0,
                            Color32::from_rgba_unmultiplied(sel.r(), sel.g(), sel.b(), 110),
                        );
                    }
                }
            }

            // text runs (batched)
            let default_fg = theme.fg;
            let mut col = 0usize;
            let line_len = line.len();
            while col < line_len {
                let cell = &line[col];
                if cell.c == ' '
                    && cell.effective_fg() == default_fg
                    && !cell.italic
                    && !cell.underline
                {
                    col += 1;
                    continue;
                }
                if cell.width == 0 {
                    col += 1;
                    continue;
                }
                let color = to_color32(cell.effective_fg());
                let mut fmt = egui::TextFormat::default();
                fmt.font_id = font_id.clone();
                fmt.color = color;
                fmt.italics = cell.italic;
                fmt.underline = if cell.underline {
                    Stroke::new(1.0_f32, color)
                } else {
                    Stroke::NONE
                };
                let fg = cell.effective_fg();
                let (ital, und) = (cell.italic, cell.underline);
                let mut job = egui::text::LayoutJob::default();
                let mut text_buf = String::new();
                cell.push_text(&mut text_buf);
                job.append(&text_buf, 0.0, fmt.clone());
                let start = col;
                col += 1;
                // Keep fallback fonts, combining marks and wide characters
                // from shifting the remainder of an otherwise monospace run.
                while cell.c.is_ascii() && cell.combining.is_none() && col < line_len {
                    let c = &line[col];
                    if !c.c.is_ascii() || c.combining.is_some() || c.width != 1 {
                        break;
                    }
                    if c.effective_fg() == fg && c.italic == ital && c.underline == und {
                        text_buf.clear();
                        c.push_text(&mut text_buf);
                        job.append(&text_buf, 0.0, fmt.clone());
                        col += 1;
                    } else {
                        break;
                    }
                }
                let galley = painter.layout_job(job);
                let x = origin.x + start as f32 * cell_w;
                painter.galley(egui::pos2(x, y), galley, color);
            }

            // cursor + suggestion ghost (active pane only)
            if *is_cursor_line
                && is_active
                && pane.term.cursor.visible
                && pane.term.scroll_offset == 0
                && !overlays_open
            {
                let cursor_col =
                    pane.term.cursor.col.min(cols.saturating_sub(1));
                let target_col = cursor_col as f32;
                let target_row = pane.term.cursor.row as f32;
                if !pane.cursor_anim_initialized {
                    pane.cursor_anim_col = target_col;
                    pane.cursor_anim_row = target_row;
                    pane.cursor_anim_initialized = true;
                } else if !pane.cursor_smooth_next {
                    // Navigation from a resting cursor (arrow keys, home/end,
                    // etc.): snap exactly to the cell. Smoothing these made
                    // the bar lag between letters and come to rest floating
                    // mid-glyph instead of on the character. Typing (or a
                    // navigation key pressed mid-glide) keeps
                    // `cursor_smooth_next` set, so the glide continues in the
                    // smoothing branch below and still settles exactly.
                    pane.cursor_anim_col = target_col;
                    pane.cursor_anim_row = target_row;
                } else {
                    // The glide flag is set on the keypress, before the
                    // PTY echo moves the cursor; only consume it once an
                    // actual move has happened and settled.
                    let was_off_target = pane.cursor_anim_col != target_col
                        || pane.cursor_anim_row != target_row;
                    let dt = ui.input(|i| i.stable_dt).clamp(0.0, 0.05);
                    // Exponential smoothing for larger jumps (click to
                    // position, programmatic cursor moves).
                    let speed = 34.0_f32;
                    let t = 1.0 - (-speed * dt).exp();
                    pane.cursor_anim_col += (target_col - pane.cursor_anim_col) * t;
                    pane.cursor_anim_row += (target_row - pane.cursor_anim_row) * t;

                    // Snap when very close to avoid endless tiny repaints.
                    if (target_col - pane.cursor_anim_col).abs() < 0.02 {
                        pane.cursor_anim_col = target_col;
                    }
                    if (target_row - pane.cursor_anim_row).abs() < 0.02 {
                        pane.cursor_anim_row = target_row;
                    }
                    let animating = (target_col - pane.cursor_anim_col).abs() >= 0.02
                        || (target_row - pane.cursor_anim_row).abs() >= 0.02;
                    if !animating && was_off_target {
                        // Settled after a real move: the next single-step
                        // move snaps again unless it comes from typing.
                        pane.cursor_smooth_next = false;
                    }
                    if animating {
                        // Time-based wake-ups (like the PTY path below)
                        // instead of immediate repaints, so the glide
                        // always runs to completion at ~60 FPS even
                        // while the terminal is otherwise idle.
                        ui.ctx()
                            .request_repaint_after(std::time::Duration::from_millis(16));
                    }
                }

                let cx = origin.x + pane.cursor_anim_col * cell_w;
                let cy = origin.y + pane.cursor_anim_row * cell_h;
                let cursor_rect =
                    egui::Rect::from_min_size(egui::pos2(cx, cy), egui::vec2(cell_w, cell_h));
                let cursor_color = to_color32(theme.cursor);
                let cursor_rgba = Color32::from_rgba_unmultiplied(
                    cursor_color.r(),
                    cursor_color.g(),
                    cursor_color.b(),
                    190,
                );
                let mut draw_block = true;
                match cursor_style.as_str() {
                    "bar" => {
                        draw_block = false;
                        // A thin, crisp bar reads better than a block,
                        // especially on high-DPI macOS screens.
                        let w = 2.0_f32;
                        // Offset the bar cursor slightly to the right for better visual alignment with text
                        let bar_offset = 1.0_f32;
                        let rect = egui::Rect::from_min_size(
                            egui::pos2(cx + bar_offset, cy),
                            egui::vec2(w, cell_h),
                        );
                        if window_focused {
                            painter.rect_filled(rect, 1.0, cursor_rgba);
                        } else {
                            painter.rect_stroke(
                                rect,
                                1.0,
                                Stroke::new(1.5_f32, cursor_color),
                                egui::StrokeKind::Inside,
                            );
                        }
                    }
                    "underline" => {
                        draw_block = false;
                        let h = (cell_h * 0.10).max(1.5);
                        let rect = egui::Rect::from_min_size(
                            egui::pos2(cx, cy + cell_h - h),
                            egui::vec2(cell_w, h),
                        );
                        if window_focused {
                            painter.rect_filled(rect, 1.0, cursor_rgba);
                        } else {
                            painter.rect_stroke(
                                rect,
                                1.0,
                                Stroke::new(1.5_f32, cursor_color),
                                egui::StrokeKind::Inside,
                            );
                        }
                    }
                    _ => {
                        if window_focused {
                            painter.rect_filled(cursor_rect, 2.0, cursor_rgba);
                        } else {
                            draw_block = false;
                            painter.rect_stroke(
                                cursor_rect,
                                2.0,
                                Stroke::new(1.5_f32, cursor_color),
                                egui::StrokeKind::Inside,
                            );
                        }
                    }
                }
                if draw_block {
                    if let Some(cell) = line.get(cursor_col) {
                        if cell.c != ' ' {
                            let mut text_buf = String::new();
                            cell.push_text(&mut text_buf);
                            let galley =
                                painter.layout_no_wrap(text_buf, font_id.clone(), bg);
                            painter.galley(egui::pos2(cx, cy), galley, bg);
                        }
                    }
                }

                // Ghost suggestion: only if nothing was painted there already.
                // It starts AT the cursor cell (the insertion point), not
                // one cell past it — the old +1 left a phantom blank cell
                // before the suggested text.
                if let Some(sug) = pane.suggestion.clone() {
                    let chars = sug.chars().count();
                    let overlap = ghost_overlaps_text(line, cursor_col, chars);
                    if !overlap {
                        let x = origin.x + cursor_col as f32 * cell_w;
                        let galley =
                            painter.layout_no_wrap(sug, font_id.clone(), SUGGESTION);
                        painter.galley(egui::pos2(x, cy), galley, SUGGESTION);
                    }
                }
            }
        }

        // Context menu (only when the app isn't consuming the mouse)
        if !mouse_reporting {
            let mut ctx_copy = false;
            let mut ctx_paste = false;
            let mut ctx_select_all = false;
            let mut ctx_clear_selection = false;
            let mut ctx_clear_terminal = false;
            pane_resp.context_menu(|ui| {
                ui.set_min_width(180.0);
                if multiple_panes && ui.button("Cerrar panel").clicked() {
                    out.close = true;
                    ui.close_menu();
                }
                if multiple_panes {
                    ui.separator();
                }
                if ui.button("Copiar        (Ctrl+Shift+C)").clicked() {
                    ctx_copy = true;
                    ui.close_menu();
                }
                if ui.button("Pegar         (Ctrl+Shift+V)").clicked() {
                    ctx_paste = true;
                    ui.close_menu();
                }
                ui.separator();
                if ui.button("Seleccionar todo").clicked() {
                    ctx_select_all = true;
                    ui.close_menu();
                }
                if ui.button("Limpiar selección").clicked() {
                    ctx_clear_selection = true;
                    ui.close_menu();
                }
                if ui.button("Limpiar").clicked() {
                    ctx_clear_terminal = true;
                    ui.close_menu();
                }
            });
            if ctx_copy {
                let text = match (pane.sel_start, pane.sel_end) {
                    (Some(s), Some(e)) if s != e => selected_text(&pane.term, s, e),
                    _ => String::new(),
                };
                if text.trim().is_empty() {
                    out.status = Some("Nada seleccionado para copiar".to_string());
                } else {
                    out.copy_text = Some(text);
                }
            }
            if ctx_paste {
                if let Some(text) = read_clipboard_text() {
                    pane.term.scroll_view_to_bottom();
                    pane.sel_start = None;
                    pane.sel_end = None;
                    let ok = if pane.term.bracketed_paste && text.contains('\n') {
                        let mut buf = Vec::new();
                        buf.extend_from_slice(b"\x1b[200~");
                        buf.extend_from_slice(text.as_bytes());
                        buf.extend_from_slice(b"\x1b[201~");
                        pane.pty.write(&buf).is_ok()
                    } else {
                        pane.pty.write(text.as_bytes()).is_ok()
                    };
                    out.status = Some(if ok {
                        "Texto pegado".to_string()
                    } else {
                        "No se pudo pegar".to_string()
                    });
                } else {
                    out.status =
                        Some("No se pudo leer el portapapeles (usa Ctrl+Shift+V)".to_string());
                }
            }
            if ctx_select_all {
                let last_row = pane.term.rows.saturating_sub(1);
                let last_col = pane.term.cols.saturating_sub(1);
                pane.sel_start = Some(CellPos { row: viewport_top, col: 0 });
                pane.sel_end = Some(CellPos {
                    row: viewport_top + last_row,
                    col: last_col,
                });
            }
            if ctx_clear_selection {
                pane.sel_start = None;
                pane.sel_end = None;
            }
            if ctx_clear_terminal {
                pane.sel_start = None;
                pane.sel_end = None;
                if pane.term.alt_screen.is_none() {
                    if pane.line.trim().is_empty() {
                        let _ = pane.pty.write(b"clear\r");
                    } else {
                        let _ = pane.pty.write(b"\x15clear\r");
                        pane.line.clear();
                        pane.suggestion = None;
                    }
                } else {
                    let _ = pane.pty.write(b"\x0c");
                }
            }
        }

        out
    }

    fn render_modals(&mut self, ctx: &egui::Context) {
        self.render_settings_modal(ctx);
        self.render_tab_modals(ctx);
        self.render_split_modal(ctx);
    }

    fn modal_close_button(ui: &mut egui::Ui, color: Color32) -> bool {
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), egui::Sense::click());
        if resp.hovered() {
            ui.painter()
                .rect_filled(rect, 5.0, Color32::from_white_alpha(18));
        }
        icons::paint(&ui.painter(), Icon::Close, rect.shrink(5.0), color);
        resp.on_hover_text("Cerrar (Esc)").clicked()
    }

    fn render_tab_modals(&mut self, ctx: &egui::Context) {
        let border = blend_color(to_color32(self.theme.fg), to_color32(self.theme.bg), 0.82);
        let text = to_color32(self.theme.fg);
        let muted = blend_color(to_color32(self.theme.fg), to_color32(self.theme.bg), 0.45);

        let frame = egui::Frame::popup(&ctx.style())
            .fill(to_color32(self.theme.bg))
            .stroke(Stroke::new(1.0_f32, border))
            .inner_margin(egui::Margin::same(14));

        if self.rename_open {
            let mut name_text = self.rename_text.clone();
            let mut pending_color = self.pending_tab_color;
            let mut custom = self.custom_color.clone();
            let select_all = self.rename_select_all;
            let mut select_applied = false;
            let mut pending_changed = false;
            let mut action: Option<bool> = None; // Some(true)=aplicar, Some(false)=cancelar
            let mut header_close = false;
            let resp = egui::Modal::new(egui::Id::new("glyph_rename_modal"))
                .frame(frame)
                .backdrop_color(Color32::from_black_alpha(140))
                .show(ctx, |ui| {
                    ui.set_min_width(320.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Renombrar pestaña")
                                .color(text)
                                .strong()
                                .size(14.0),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            header_close = Self::modal_close_button(ui, muted);
                        });
                    });
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new("Nombre visible para esta pestaña")
                            .color(muted)
                            .size(12.0),
                    );
                    let edit = styled_text_edit(
                        ui,
                        &mut name_text,
                        "Ej: frontend, logs, ssh",
                        290.0,
                        blend_color(text, to_color32(self.theme.bg), 0.7),
                    );
                    if select_all {
                        // egui 0.31: the TextEdit state is stored per widget
                        // id (`TextEditOutput.state`, persisted via
                        // `TextEditState::load`/`store`). Select the whole
                        // current name exactly once, so typing replaces it
                        // without a prior double-click or Ctrl+A. CCursor
                        // indices are character counts, not bytes.
                        let len_chars = name_text.chars().count();
                        let mut state = egui::widgets::text_edit::TextEditState::load(
                            ui.ctx(),
                            edit.id,
                        )
                        .unwrap_or_default();
                        state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                            egui::text::CCursor::new(0),
                            egui::text::CCursor::new(len_chars),
                        )));
                        state.store(ui.ctx(), edit.id);
                        select_applied = true;
                        ui.ctx().request_repaint();
                    }
                    if !ui.memory(|m| m.has_focus(edit.id)) {
                        edit.request_focus();
                    }
                    let enter_pressed = ui.input(|i| i.key_pressed(Key::Enter));
                    ui.add_space(12.0);
                    ui.separator();
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new("Color de pestaña")
                            .color(text)
                            .strong()
                            .size(13.0),
                    );
                    ui.label(
                        RichText::new("Elige un color para esta pestaña")
                            .color(muted)
                            .size(12.0),
                    );
                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        for c in TAB_COLORS {
                            let selected = pending_color == Some(c);
                            let (rect, swatch) = ui
                                .allocate_exact_size(egui::vec2(26.0, 26.0), egui::Sense::click());
                            ui.painter().rect_filled(rect, 6.0, c);
                            if selected {
                                ui.painter().rect_stroke(
                                    rect,
                                    6.0,
                                    Stroke::new(2.0_f32, text),
                                    egui::StrokeKind::Inside,
                                );
                            }
                            if swatch.clicked() {
                                pending_color = Some(c);
                                pending_changed = true;
                                // Apply immediately (as the old standalone
                                // color modal did) so the choice survives
                                // closing the dialog by any means; Guardar
                                // writes the same pending value again.
                                self.tabs[self.active].color = Some(c);
                            }
                        }
                    });
                    ui.add_space(8.0);
                    let mut custom_has_focus = false;
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Custom #RRGGBB").color(muted));
                        let custom_edit = styled_text_edit(
                            ui,
                            &mut custom,
                            "#7c6dff",
                            120.0,
                            blend_color(text, to_color32(self.theme.bg), 0.7),
                        );
                        custom_has_focus = custom_edit.has_focus();
                        if ui.button("Aplicar").clicked()
                            || (enter_pressed && custom_edit.has_focus())
                        {
                            if let Some(c) = parse_hex_color(&custom) {
                                pending_color = Some(c);
                                pending_changed = true;
                                self.tabs[self.active].color = Some(c);
                            } else {
                                self.set_status("Color inválido, usa #RRGGBB".to_string());
                            }
                        }
                    });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button("Quitar color").clicked() {
                            pending_color = None;
                            pending_changed = true;
                            self.tabs[self.active].color = None;
                        }
                        if pending_color.is_none() {
                            ui.label(RichText::new("Sin color").color(muted).size(12.0));
                        }
                    });
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        // Enter saves from anywhere except the custom
                        // color field (where it means "apply this hex").
                        // The name field check alone missed saves after
                        // clicking a swatch, which moves focus off it.
                        if ui.button("Guardar").clicked()
                            || (enter_pressed && !custom_has_focus)
                        {
                            action = Some(true);
                        }
                        if ui.button("Usar ruta").clicked() {
                            action = Some(false);
                            self.tabs[self.active].custom_title = None;
                            self.refresh_tab_titles();
                            self.set_status("Nombre restablecido a la ruta actual".to_string());
                        }
                        if ui.button("Cancelar").clicked() {
                            action = Some(false);
                        }
                    });
                });
            if resp.backdrop_response.clicked() {
                action = Some(false);
            }
            if header_close {
                action = Some(false);
            }
            if let Some(apply) = action {
                if apply {
                    let t = name_text.trim().to_string();
                    if !t.is_empty() {
                        self.tabs[self.active].custom_title = Some(t);
                        self.set_status("Pestaña renombrada".to_string());
                    } else {
                        self.tabs[self.active].custom_title = None;
                        self.refresh_tab_titles();
                        self.set_status("Nombre restablecido a la ruta actual".to_string());
                    }
                    self.tabs[self.active].color = pending_color;
                }
                // Cancelar/cerrar/fondo and "Usar ruta" (whose name reset
                // already happened inside the closure) discard only the
                // name edit: color picks were already applied when made.
                self.rename_open = false;
                // The tab bar was already painted this frame (before the
                // modals), and this app schedules no idle frames: without
                // an explicit repaint the new name/color would not show
                // until the next input/PTY event, looking unapplied.
                ctx.request_repaint();
            } else {
                self.rename_text = name_text;
                self.custom_color = custom;
                self.pending_tab_color = pending_color;
            }
            if select_applied {
                self.rename_select_all = false;
            }
            if pending_changed && self.rename_open {
                ctx.request_repaint();
            }
        }
    }

    fn render_split_modal(&mut self, ctx: &egui::Context) {
        if !self.split_open {
            return;
        }
        let border = blend_color(to_color32(self.theme.fg), to_color32(self.theme.bg), 0.82);
        let text = to_color32(self.theme.fg);
        let muted = blend_color(to_color32(self.theme.fg), to_color32(self.theme.bg), 0.45);
        let accent = to_color32(self.theme.accent);
        let frame = egui::Frame::popup(&ctx.style())
            .fill(to_color32(self.theme.bg))
            .stroke(Stroke::new(1.0_f32, border))
            .inner_margin(egui::Margin::same(14));
        let mut close = false;
        let mut choice: Option<bool> = None; // Some(true)=columnas, Some(false)=filas
        let mut header_close = false;
        let resp = egui::Modal::new(egui::Id::new("glyph_split_modal"))
            .frame(frame)
            .backdrop_color(Color32::from_black_alpha(140))
            .show(ctx, |ui| {
                ui.set_min_width(340.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Dividir panel")
                            .color(text)
                            .strong()
                            .size(14.0),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        header_close = Self::modal_close_button(ui, muted);
                    });
                });
                ui.add_space(6.0);
                ui.label(
                    RichText::new("El panel activo se dividirá en dos con su propia shell.")
                        .color(muted)
                        .size(12.0),
                );
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let big = egui::Button::new(
                        RichText::new("▢  Lado a lado").color(text).size(13.0),
                    );
                    if ui
                        .add(big)
                        .on_hover_text("Divisor vertical: dos paneles en columnas")
                        .clicked()
                    {
                        choice = Some(true);
                    }
                    let big2 = egui::Button::new(
                        RichText::new("▤  Arriba y abajo").color(text).size(13.0),
                    );
                    if ui
                        .add(big2)
                        .on_hover_text("Divisor horizontal: dos paneles apilados")
                        .clicked()
                    {
                        choice = Some(false);
                    }
                });
                ui.add_space(6.0);
                ui.label(
                    RichText::new("Arrastra el divisor para cambiar el tamaño cuando quieras.")
                        .color(accent.gamma_multiply(0.9))
                        .size(11.5),
                );
            });
        if resp.backdrop_response.clicked() {
            close = true;
        }
        if header_close {
            close = true;
        }
        if let Some(vertical) = choice {
            self.split_active_pane(vertical);
            self.split_open = false;
        } else if close {
            self.split_open = false;
        }
    }

    /// Settings dialog: fixed-size two-column layout. The category sidebar
    /// lives on the left; the right side shows the page of the selected
    /// category and scrolls when it outgrows the dialog. Keeping the dialog
    /// size constant means new settings never stretch it, and every category
    /// renders in its own method so adding sections stays cheap.
    fn render_settings_modal(&mut self, ctx: &egui::Context) {
        if !self.show_settings {
            return;
        }
        if self.settings_tab == SettingsTab::Atajos {
            self.capture_shortcut(ctx);
        }

        let colors = SettingsColors::from_theme(&self.theme);
        // Never let the dialog exceed the window (small viewports).
        let screen = ctx.screen_rect().size();
        let modal_size = SETTINGS_MODAL_SIZE
            .min(screen - egui::vec2(40.0, 40.0))
            .max(SETTINGS_MODAL_MIN_SIZE);
        let body_height =
            (modal_size.y - SETTINGS_HEADER_RESERVE - SETTINGS_FOOTER_RESERVE).max(200.0);

        let mut header_close = false;
        let mut close = false;
        let frame = egui::Frame::popup(&ctx.style())
            .fill(colors.bg)
            .stroke(Stroke::new(1.0_f32, colors.border))
            .inner_margin(egui::Margin::same(14));
        let resp = egui::Modal::new(egui::Id::new("glyph_settings_modal"))
            .area(
                // Full size from the very first frame (no layout jump on open).
                egui::Modal::default_area(egui::Id::new("glyph_settings_modal"))
                    .default_size(modal_size),
            )
            .frame(frame)
            .backdrop_color(Color32::from_black_alpha(140))
            .show(ctx, |ui| {
                ui.set_min_size(modal_size);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Ajustes")
                            .color(colors.text)
                            .strong()
                            .size(15.0),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        header_close = Self::modal_close_button(ui, colors.muted);
                    });
                });
                ui.add_space(8.0);

                ui.horizontal(|ui| {
                    // Sidebar: one entry per category. Fixed width so the
                    // list stays readable no matter how many sections are
                    // added later.
                    ui.vertical(|ui| {
                        ui.set_width(SETTINGS_SIDEBAR_WIDTH);
                        ui.set_min_height(body_height);
                        let sidebar_rect = egui::Rect::from_min_size(
                            ui.cursor().min,
                            egui::vec2(SETTINGS_SIDEBAR_WIDTH, body_height),
                        );
                        ui.painter().rect_filled(
                            sidebar_rect,
                            4.0,
                            blend_color(colors.panel, colors.bg, 0.45),
                        );
                        for (value, icon, label) in SETTINGS_CATEGORIES {
                            settings_nav_item(
                                ui,
                                icon,
                                label,
                                self.settings_tab == value,
                                &mut self.settings_tab,
                                value,
                                &colors,
                            );
                            ui.add_space(2.0);
                        }
                    });
                    ui.separator();
                    // Content: the page of the selected category. It scrolls
                    // when its settings no longer fit the fixed dialog size.
                    // The explicit `vertical` is required: the ScrollArea
                    // inherits the horizontal layout of this row and would
                    // otherwise stack the page side-ways.
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .max_height(body_height)
                        .show(ui, |ui| {
                            ui.vertical(|ui| {
                                match self.settings_tab {
                                    SettingsTab::Temas => self.settings_page_temas(ui, &colors),
                                    SettingsTab::Apariencia => {
                                        self.settings_page_apariencia(ui, &colors)
                                    }
                                    SettingsTab::Configuracion => {
                                        self.settings_page_configuracion(ui, &colors)
                                    }
                                    SettingsTab::Atajos => self.settings_page_atajos(ui, &colors),
                                    SettingsTab::Ayuda => self.settings_page_ayuda(ui, &colors),
                                }
                            });
                        });
                });

                ui.add_space(10.0);
                ui.separator();
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("Glyph Terminal v{}", env!("CARGO_PKG_VERSION")))
                            .color(colors.muted)
                            .size(11.0),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Cerrar").clicked() {
                            close = true;
                        }
                    });
                });
            });
        if resp.backdrop_response.clicked() {
            close = true;
        }
        self.show_settings = !(header_close || close);
    }

    /// Settings page: theme picker.
    fn settings_page_temas(&mut self, ui: &mut egui::Ui, c: &SettingsColors) {
        ui.label(RichText::new("Temas").color(c.accent).strong().size(14.0));
        ui.label(
            RichText::new(
                "Elige los colores de la terminal; el prompt unificado siempre usa los del tema activo.",
            )
            .color(c.muted)
            .size(11.5),
        );
        ui.add_space(10.0);
        // Index-based loop: cloning `self.themes` every frame while the
        // settings are open was a per-frame allocation for nothing. The
        // selected theme is only cloned when Aplicar is clicked.
        for index in 0..self.themes.len() {
            let selected = self.theme.name == self.themes[index].name;
            let mut apply = false;
            let mut frame = egui::Frame::group(ui.style())
                .fill(c.panel)
                .inner_margin(egui::Margin::same(10));
            frame = frame.stroke(Stroke::new(1.0_f32, if selected { c.accent } else { c.border }));
            frame.show(ui, |ui| {
                let theme = &self.themes[index];
                ui.horizontal(|ui| {
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(54.0, 28.0), egui::Sense::hover());
                    ui.painter().rect_filled(rect, 4.0, to_color32(theme.bg));
                    ui.painter().rect_filled(
                        egui::Rect::from_min_size(
                            rect.min + egui::vec2(6.0, 7.0),
                            egui::vec2(14.0, 4.0),
                        ),
                        1.0,
                        to_color32(theme.accent),
                    );
                    ui.painter().rect_filled(
                        egui::Rect::from_min_size(
                            rect.min + egui::vec2(6.0, 15.0),
                            egui::vec2(22.0, 4.0),
                        ),
                        1.0,
                        to_color32(theme.fg),
                    );
                    ui.painter().rect_stroke(
                        rect,
                        4.0,
                        Stroke::new(1.0_f32, c.border),
                        egui::StrokeKind::Inside,
                    );
                    ui.vertical(|ui| {
                        ui.label(RichText::new(&theme.name).color(c.text).strong());
                        ui.label(
                            RichText::new(theme_description(&theme.name))
                                .color(c.muted)
                                .size(12.0),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let btn = if selected { "Activo" } else { "Aplicar" };
                        if ui.add_enabled(!selected, egui::Button::new(btn)).clicked() {
                            apply = true;
                        }
                    });
                });
            });
            if apply {
                let t = self.themes[index].clone();
                self.apply_theme(t, ui.ctx());
            }
            ui.add_space(6.0);
        }
    }

    /// Settings page: visual settings (font size, cursor, prompt, tabs).
    fn settings_page_apariencia(&mut self, ui: &mut egui::Ui, c: &SettingsColors) {
        ui.label(
            RichText::new("Apariencia")
                .color(c.accent)
                .strong()
                .size(14.0),
        );
        ui.label(
            RichText::new("Fuente, cursor, prompt y pestañas.")
                .color(c.muted)
                .size(11.5),
        );
        ui.add_space(10.0);

        settings_section(ui, "Tamaño de fuente", c, |ui| {
            ui.horizontal(|ui| {
                if ui.button("A-").clicked() {
                    self.font_size = (self.font_size - 1.0).max(8.0);
                    self.save_settings();
                    ui.ctx().request_repaint();
                }
                ui.label(
                    RichText::new(format!("{:.0} px", self.font_size))
                        .color(c.accent)
                        .strong(),
                );
                if ui.button("A+").clicked() {
                    self.font_size = (self.font_size + 1.0).min(32.0);
                    self.save_settings();
                    ui.ctx().request_repaint();
                }
                if ui.button("Restablecer").clicked() {
                    self.font_size = 14.0;
                    self.save_settings();
                    ui.ctx().request_repaint();
                }
            });
        });
        ui.add_space(8.0);

        settings_section(ui, "Cursor", c, |ui| {
            ui.label(
                RichText::new(
                    "Estilo del cursor en el panel activo. Se vuelve hueco cuando la ventana pierde el foco.",
                )
                .color(c.muted)
                .size(11.5),
            );
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                for style in CURSOR_STYLES {
                    let selected = self.cursor_style == *style;
                    if ui
                        .selectable_label(
                            selected,
                            RichText::new(cursor_style_label(style))
                                .color(if selected { c.accent } else { c.text }),
                        )
                        .clicked()
                    {
                        self.cursor_style = style.to_string();
                        self.save_settings();
                    }
                }
            });
        });
        ui.add_space(8.0);

        settings_section(ui, "Prompt", c, |ui| {
            ui.label(
                RichText::new(
                    "Prompt unificado de Glyph con los colores del tema activo: idéntico en macOS, Ubuntu, Pop!_OS, Kali, etc. Muestra usuario@host, ruta y rama de git, y el ❯ se vuelve rojo si el comando anterior falló. Aplica a zsh y bash en nuevas pestañas; fish mantiene el suyo.",
                )
                .color(c.muted)
                .size(11.5),
            );
            ui.add_space(4.0);
            if ui
                .checkbox(&mut self.glyph_prompt, "Usar el prompt unificado de Glyph")
                .changed()
            {
                ensure_shell_integration(&self.theme, &self.prompt_style, self.glyph_prompt);
                self.save_settings();
                self.set_status(
                    if self.glyph_prompt {
                        "Prompt unificado activado (nuevas pestañas)"
                    } else {
                        "Prompt del sistema activado (nuevas pestañas)"
                    }
                    .to_string(),
                );
            }
            if self.glyph_prompt {
                ui.add_space(6.0);
                ui.label(RichText::new("Estilo").color(c.muted));
                ui.horizontal(|ui| {
                    for style in PROMPT_STYLES {
                        let selected = self.prompt_style == style;
                        if ui
                            .selectable_label(
                                selected,
                                RichText::new(prompt_style_label(style))
                                    .color(if selected { c.accent } else { c.text }),
                            )
                            .clicked()
                        {
                            self.prompt_style = style.to_string();
                            ensure_shell_integration(&self.theme, &self.prompt_style, true);
                            self.save_settings();
                        }
                    }
                });
                ui.add_space(4.0);
                ui.label(RichText::new("Vista previa").color(c.muted));
                render_prompt_preview(ui, &self.prompt_style, &prompt_colors(&self.theme));
            }
        });
        ui.add_space(8.0);

        settings_section(ui, "Pestañas", c, |ui| {
            ui.label(
                RichText::new(
                    "Doble clic en una pestaña para renombrarla y cambiar su color en el mismo editor.",
                )
                .color(c.muted)
                .size(11.5),
            );
            if ui.button("Abrir editor de pestaña").clicked() {
                let active = self.active;
                self.open_tab_edit_modal(active);
            }
        });
    }

    /// Settings page: behavior settings (startup dir, shell, selection,
    /// scrollback).
    fn settings_page_configuracion(&mut self, ui: &mut egui::Ui, c: &SettingsColors) {
        ui.label(
            RichText::new("Configuración")
                .color(c.accent)
                .strong()
                .size(14.0),
        );
        ui.label(
            RichText::new("Comportamiento de la terminal: arranque, shell y selección.")
                .color(c.muted)
                .size(11.5),
        );
        ui.add_space(10.0);

        #[cfg(target_os = "linux")]
        {
            use crate::rendering::Mode;
            settings_section(ui, "Renderizado", c, |ui| {
                let previous = self.rendering;
                egui::ComboBox::from_id_salt("linux_rendering")
                    .width(210.0)
                    .selected_text(previous.label())
                    .show_ui(ui, |ui| {
                        for mode in [Mode::Auto, Mode::Hardware, Mode::Software] {
                            ui.selectable_value(&mut self.rendering, mode, mode.label());
                        }
                    });
                if previous != self.rendering {
                    self.save_settings();
                }
                let hint = match self.rendering {
                    Mode::Auto => "Usa la CPU en máquinas virtuales detectadas y el controlador del sistema en los demás equipos. Respeta LIBGL_ALWAYS_SOFTWARE.",
                    Mode::Hardware => "Prefiere la aceleración gráfica si el controlador la admite.",
                    Mode::Software => "Usa la CPU. Puede acelerar el arranque en máquinas virtuales.",
                };
                ui.label(RichText::new(hint).color(c.muted).size(11.5));
                ui.label(RichText::new("El cambio se aplica al volver a abrir Glyph.").color(c.text).size(11.5));
            });
            ui.add_space(8.0);
        }

        settings_section(ui, "Directorio inicial", c, |ui| {
            ui.label(
                RichText::new(
                    "Ruta donde se ubicará la shell al abrir la terminal o nuevas pestañas. Vacío = carpeta de usuario.",
                )
                .color(c.muted)
                .size(11.5),
            );
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Ruta").color(c.muted));
                styled_text_edit(
                    ui,
                    &mut self.startup_dir_edit,
                    if cfg!(windows) {
                        "Opcional · ej: C:\\Users\\tu-usuario\\proyectos"
                    } else {
                        "Opcional · ej: /home/tu-usuario/proyectos"
                    },
                    300.0,
                    blend_color(c.text, c.bg, 0.7),
                );
                if ui.button("Aplicar").clicked() {
                    let p = self.startup_dir_edit.trim().to_string();
                    if p.is_empty() {
                        self.startup_dir.clear();
                        self.save_settings();
                        self.set_status("Directorio inicial: carpeta de usuario".to_string());
                    } else if std::path::Path::new(&p).is_dir() {
                        self.startup_dir = p;
                        self.save_settings();
                        self.set_status("Directorio inicial actualizado".to_string());
                    } else {
                        self.set_status("La ruta no existe o no es un directorio".to_string());
                    }
                }
                if ui.button("Restablecer").clicked() {
                    self.startup_dir.clear();
                    self.startup_dir_edit.clear();
                    self.save_settings();
                    self.set_status("Directorio inicial: carpeta de usuario".to_string());
                }
            });
        });
        ui.add_space(8.0);

        settings_section(ui, "Shell", c, |ui| {
            ui.label(
                RichText::new(
                    "Comando de shell para nuevas pestañas. Vacío = shell por defecto del sistema.",
                )
                .color(c.muted)
                .size(11.5),
            );
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Ruta").color(c.muted));
                styled_text_edit(
                    ui,
                    &mut self.shell_command_edit,
                    if cfg!(windows) {
                        "Opcional · ej: pwsh.exe"
                    } else {
                        "Opcional · ej: /usr/bin/fish"
                    },
                    300.0,
                    blend_color(c.text, c.bg, 0.7),
                );
                if ui.button("Aplicar").clicked() {
                    let p = self.shell_command_edit.trim().to_string();
                    if p.is_empty() {
                        self.shell_command.clear();
                        self.save_settings();
                        self.set_status("Shell por defecto del sistema".to_string());
                    } else if std::path::Path::new(&p).exists() {
                        self.shell_command = p;
                        self.save_settings();
                        self.set_status("Shell actualizada (se usa en nuevas pestañas)".to_string());
                    } else {
                        self.set_status("El ejecutable no existe".to_string());
                    }
                }
                if ui.button("Restablecer").clicked() {
                    self.shell_command.clear();
                    self.shell_command_edit.clear();
                    self.save_settings();
                    self.set_status("Shell por defecto del sistema".to_string());
                }
            });
        });
        ui.add_space(8.0);

        settings_section(ui, "Selección", c, |ui| {
            if ui
                .checkbox(
                    &mut self.copy_on_select,
                    "Copiar automáticamente al seleccionar",
                )
                .changed()
            {
                self.save_settings();
            }
        });
        ui.add_space(8.0);

        settings_section(ui, "Historial de comandos", c, |ui| {
            let mut enabled = self.shell_history.0.is_some();
            if ui.checkbox(&mut enabled, "Habilitar historial de comandos y sugerencias").changed() {
                // Drop the previous receiver so stale results cannot re-enable history.
                self.pending_history = enabled.then(history_worker);
                self.shell_history = CommandHistory::load(enabled, VecDeque::new);
                for tab in &mut self.tabs {
                    for pane in &mut tab.panes {
                        pane.history = self.shell_history.clone();
                        pane.suggestion = None;
                    }
                }
                self.save_settings();
            }
            ui.label(RichText::new("Al desactivarlo, Glyph olvida los comandos de la sesión y deja de leer el historial de la shell. No modifica la shell ni sus archivos.").color(c.muted).size(11.5));
        });
        ui.add_space(8.0);

        settings_section(ui, "Scrollback", c, |ui| {
            ui.label(
                RichText::new("Líneas de historial que conserva cada panel.")
                    .color(c.muted)
                    .size(11.5),
            );
            ui.add_space(4.0);
            ui.label(RichText::new(format!("Líneas máximas: {}", self.active_pane().term.max_scrollback)).color(c.text));
            ui.horizontal(|ui| {
                if ui.button("2000").clicked() {
                    self.active_pane_mut().term.max_scrollback = 2000;
                    self.save_settings();
                }
                if ui.button("5000").clicked() {
                    self.active_pane_mut().term.max_scrollback = 5000;
                    self.save_settings();
                }
                if ui.button("10000").clicked() {
                    self.active_pane_mut().term.max_scrollback = 10000;
                    self.save_settings();
                }
            });
        });
    }

    /// Settings page: keyboard shortcut editor.
    fn settings_page_atajos(&mut self, ui: &mut egui::Ui, c: &SettingsColors) {
        ui.label(
            RichText::new("Atajos de teclado")
                .color(c.accent)
                .strong()
                .size(14.0),
        );
        ui.label(
            RichText::new(
                "Haz clic en una combinación y pulsa la nueva. Esc cancela la grabación. Los atajos se guardan al instante.",
            )
            .color(c.muted)
            .size(11.5),
        );
        if let Some(action) = self.rebinding_shortcut {
            ui.add_space(6.0);
            ui.label(
                RichText::new(format!(
                    "Grabando «{}»: pulsa la combinación (Esc para cancelar).",
                    action.label()
                ))
                .color(c.accent)
                .size(11.5),
            );
        }
        if let Some(err) = &self.shortcut_error {
            ui.add_space(2.0);
            ui.label(
                RichText::new(err)
                    .color(Color32::from_rgb(0xe8, 0x4b, 0x4b))
                    .size(11.5),
            );
        }
        ui.add_space(8.0);
        let groups: [(&str, &[Action]); 5] = [
            (
                "Pestañas",
                &[
                    Action::NewTab,
                    Action::CloseTab,
                    Action::NextTab,
                    Action::PrevTab,
                    Action::RenameTab,
                ],
            ),
            (
                "División de paneles",
                &[
                    Action::SplitVertical,
                    Action::SplitHorizontal,
                    Action::SplitMenu,
                    Action::ClosePane,
                    Action::CloseWindow,
                ],
            ),
            (
                "Moverse entre paneles",
                &[
                    Action::FocusLeft,
                    Action::FocusRight,
                    Action::FocusUp,
                    Action::FocusDown,
                ],
            ),
            (
                "Redimensionar paneles",
                &[
                    Action::ResizeLeft,
                    Action::ResizeRight,
                    Action::ResizeUp,
                    Action::ResizeDown,
                ],
            ),
            (
                "Aplicación",
                &[
                    Action::OpenSettings,
                    Action::ZoomIn,
                    Action::ZoomOut,
                    Action::ZoomReset,
                ],
            ),
        ];
        for (title, actions) in groups {
            settings_section(ui, title, c, |ui| {
                for action in actions {
                    ui.horizontal(|ui| {
                        ui.add_sized(
                            [250.0, 22.0],
                            egui::Label::new(
                                RichText::new(action.label())
                                    .color(c.text)
                                    .size(11.5),
                            ),
                        );
                        let capturing = self.rebinding_shortcut == Some(*action);
                        let label = if capturing {
                            "Pulsa una combinación…".to_string()
                        } else {
                            self.shortcuts.binding(*action).display()
                        };
                        let btn = egui::Button::new(
                            RichText::new(label).monospace().color(
                                if capturing { c.accent } else { c.text },
                            ),
                        )
                        .min_size(egui::vec2(180.0, 24.0));
                        if ui.add(btn).clicked() {
                            self.rebinding_shortcut = Some(*action);
                            self.shortcut_error = None;
                        }
                        let is_default =
                            self.shortcuts.binding(*action) == action.default_binding();
                        if ui
                            .add_enabled(
                                !is_default,
                                egui::Button::new(
                                    RichText::new("↺")
                                        .color(if is_default { c.muted } else { c.text }),
                                ),
                            )
                            .on_hover_text("Restablecer atajo predeterminado")
                            .clicked()
                        {
                            self.shortcuts.reset(*action);
                            self.rebinding_shortcut = None;
                            self.shortcut_error = None;
                            self.save_settings();
                            self.set_status(format!(
                                "Atajo restablecido: {}",
                                action.label()
                            ));
                        }
                    });
                }
            });
            ui.add_space(6.0);
        }
        ui.add_space(4.0);
        if ui.button("Restablecer todos los atajos").clicked() {
            self.shortcuts = Shortcuts::default();
            self.rebinding_shortcut = None;
            self.shortcut_error = None;
            self.save_settings();
            self.set_status("Atajos restablecidos".to_string());
        }
    }

    /// Settings page: quick help.
    fn settings_page_ayuda(&mut self, ui: &mut egui::Ui, c: &SettingsColors) {
        ui.label(RichText::new("Ayuda").color(c.accent).strong().size(14.0));
        ui.label(
            RichText::new("Guía rápida de atajos, ratón y funciones de Glyph.")
                .color(c.muted)
                .size(11.5),
        );
        ui.add_space(10.0);

        settings_section(ui, "Atajos de teclado", c, |ui| {
            let items: [(String, &str); 17] = [
                (self.shortcuts.binding(Action::NewTab).display(), "Nueva pestaña"),
                (
                    self.shortcuts.binding(Action::CloseTab).display(),
                    "Cerrar pestaña",
                ),
                (
                    format!(
                        "{} / {}",
                        self.shortcuts.binding(Action::NextTab).display(),
                        self.shortcuts.binding(Action::PrevTab).display()
                    ),
                    "Cambiar de pestaña",
                ),
                ("Alt+1..9".to_string(), "Ir a pestaña específica"),
                (
                    self.shortcuts.binding(Action::RenameTab).display(),
                    "Renombrar pestaña",
                ),
                (
                    self.shortcuts.binding(Action::SplitVertical).display(),
                    "Dividir en vertical",
                ),
                (
                    self.shortcuts.binding(Action::SplitHorizontal).display(),
                    "Dividir en horizontal",
                ),
                (
                    self.shortcuts.binding(Action::CloseWindow).display(),
                    "Cerrar ventana actual",
                ),
                (
                    format!(
                        "{} / {} / {} / {}",
                        self.shortcuts.binding(Action::FocusLeft).display(),
                        self.shortcuts.binding(Action::FocusRight).display(),
                        self.shortcuts.binding(Action::FocusUp).display(),
                        self.shortcuts.binding(Action::FocusDown).display()
                    ),
                    "Moverse entre paneles",
                ),
                (
                    format!(
                        "{} / {} / {} / {}",
                        self.shortcuts.binding(Action::ResizeLeft).display(),
                        self.shortcuts.binding(Action::ResizeRight).display(),
                        self.shortcuts.binding(Action::ResizeUp).display(),
                        self.shortcuts.binding(Action::ResizeDown).display()
                    ),
                    "Mover divisores",
                ),
                ("Clic derecho".to_string(), "Menú de pestaña"),
                ("Doble clic en pestaña".to_string(), "Renombrar"),
                ("Tab".to_string(), "Aceptar sugerencia inline"),
                ("↑ / ↓".to_string(), "Historial de comandos"),
                ("Ctrl+Shift+C / V".to_string(), "Copiar / pegar"),
                (
                    self.shortcuts.binding(Action::OpenSettings).display(),
                    "Abrir ajustes",
                ),
                ("Ctrl+scroll".to_string(), "Zoom continuo"),
            ];
            ui.columns(2, |cols| {
                for (i, (k, v)) in items.iter().enumerate() {
                    let col = if i < items.len() / 2 { &mut cols[0] } else { &mut cols[1] };
                    // Wrapped: long combinations ("Ctrl+Shift+← / …") must
                    // never overflow their column, or the ScrollArea grows
                    // frame after frame until it swallows the window.
                    col.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(k).color(c.accent).monospace().size(11.5));
                        ui.label(RichText::new("—").color(c.muted));
                        ui.label(RichText::new(*v).color(c.text).size(11.5));
                    });
                    col.add_space(4.0);
                }
            });
        });
        ui.add_space(8.0);

        settings_section(ui, "Ratón y selección", c, |ui| {
            let items = [
                ("Arrastrar", "Seleccionar texto"),
                ("Doble clic", "Renombrar pestaña"),
                ("Clic derecho", "Menú contextual de pestaña"),
                ("Scroll", "Desplazar historial"),
                ("Ctrl+scroll", "Zoom de fuente"),
            ];
            for (k, v) in items {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(k).color(c.accent).monospace().size(11.5));
                    ui.label(RichText::new("—").color(c.muted));
                    ui.label(RichText::new(v).color(c.text).size(11.5));
                });
                ui.add_space(3.0);
            }
        });
        ui.add_space(8.0);

        settings_section(ui, "Sugerencias inline", c, |ui| {
            ui.label(
                RichText::new(
                    "Puedes activar o desactivar las sugerencias del historial en Configuración → Historial de comandos.",
                )
                .color(c.text)
                .size(11.5),
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new("Pulsa Tab para aceptar la sugerencia, o sigue escribiendo para ignorarla.")
                    .color(c.muted)
                    .size(11.5),
            );
        });
        ui.add_space(8.0);

        settings_section(ui, "Personalización", c, |ui| {
            ui.label(RichText::new("• Temas: 15 temas predefinidos con colores armónicos").color(c.text).size(11.5));
            ui.label(RichText::new("• Fuente: ajusta el tamaño con Ctrl+=/- o los botones A-/A+").color(c.text).size(11.5));
            ui.label(RichText::new("• Pestañas: renombra y asigna colores personalizados").color(c.text).size(11.5));
            ui.label(RichText::new("• Scrollback: hasta 10.000 líneas de historial").color(c.text).size(11.5));
        });
        ui.add_space(8.0);

        settings_section(ui, "Autoría", c, |ui| {
            ui.label(
                RichText::new("Glyph Terminal creado por Maalfer.")
                    .color(c.text)
                    .size(11.5),
            );
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("LinkedIn:").color(c.muted).size(11.5));
                ui.hyperlink_to(
                    "linkedin.com/in/maalfer1",
                    "https://www.linkedin.com/in/maalfer1",
                );
            });
        });
    }

    fn measure_cell(&mut self, ui: &egui::Ui) {
        let key = (self.font_size, ui.ctx().pixels_per_point());
        if self.cell_metrics_key == Some(key) {
            return;
        }
        let font_id = FontId::monospace(self.font_size);
        let galley = ui
            .painter()
            .layout_no_wrap("M".repeat(65), font_id, Color32::WHITE);
        self.cell_w = grid_advance(&galley);
        self.cell_h = (galley.rect.height() + 2.0).max(1.0);
        self.cell_metrics_key = Some(key);
    }
}

impl eframe::App for GlyphApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.exit_requested {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        self.poll_startup(ctx);
        if !self.drain_ptys() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        #[cfg(target_os = "macos")]
        {
            // Keep the Dock icon permanent: AppKit can reset the application
            // icon on activations, fullscreen transitions or space changes,
            // so re-assert it whenever the app regains focus and, as a slow
            // fallback, about once a second while it keeps rendering.
            let focused = ctx.input(|i| i.viewport().focused.unwrap_or(false));
            if focused && !self.window_focused {
                crate::macos_window::set_dock_icon();
            }
            self.window_focused = focused;
            if self.dock_icon_frames % 60 == 0 {
                crate::macos_window::set_dock_icon();
            }
            self.dock_icon_frames = self.dock_icon_frames.wrapping_add(1);
        }
        if !self.window_state_restored {
            self.window_state_restored = true;
            self.restore_window_state(ctx);
        }
        // Native menu bar actions (Ajustes, new tab, splits, zoom…) are queued
        // from AppKit callbacks and applied at the start of the frame so their
        // effect is rendered immediately.
        #[cfg(target_os = "macos")]
        self.handle_macos_menu(ctx);
        self.handle_escapes(ctx);
        // Prevent egui keyboard focus navigation (Tab / Arrow keys) from landing
        // on chrome widgets while typing commands in the terminal.
        if !self.show_settings && !self.rename_open && !self.split_open {
            if let Some(id) = ctx.memory(|m| m.focused()) {
                ctx.memory_mut(|m| m.surrender_focus(id));
            }
        }
        self.handle_global_shortcuts(ctx);
        self.handle_input(ctx);
        self.handle_file_drop(ctx);
        self.update_viewport_title(ctx);

        self.render_tab_bar(ctx);
        self.render_terminal(ctx);
        self.render_modals(ctx);
        self.render_toast(ctx);
        self.handle_window_resize(ctx);
        self.sync_window_state(ctx);
        if self.first_frame {
            self.first_frame = false;
            crate::timing("first UI frame prepared");
        }

        // Last tab/pane closed during this frame: close the window now
        // rather than relying on a further frame being scheduled (the
        // top-of-update check covers any path that still gets one).
        if self.exit_requested {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        // Event-driven rendering: when a PTY produced output during this
        // frame, coalesce the burst at ~60 FPS for smooth output without
        // running unbounded (the PTY reader's wake callback triggers frames
        // as data arrives). While an app holds a synchronized-output lock,
        // keep a fast tick so the 150 ms expiry is enforced promptly.
        // When fully idle, NO frames are scheduled at all: input, focus and
        // PTY events wake the UI on their own, and the status toast programs
        // its own fade/hide wake-ups (see render_toast). This keeps idle
        // CPU/GPU use at effectively zero, which matters a lot on software-
        // rendered setups (VMs without GPU passthrough).
        let sync_pending = self
            .tabs
            .iter()
            .any(|t| t.panes.iter().any(|p| p.term.synchronized_output));
        if std::mem::take(&mut self.pty_activity) {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        } else if sync_pending {
            ctx.request_repaint_after(std::time::Duration::from_millis(60));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Final flush so quitting right after a resize still remembers it.
        let ctx = self.ctx.clone();
        if let Some(ctx) = ctx {
            self.sync_window_state(&ctx);
        }
    }
}

const TAB_COLORS: [Color32; 8] = [
    Color32::from_rgb(0x7c, 0x6d, 0xff),
    Color32::from_rgb(0x4c, 0xc9, 0xf0),
    Color32::from_rgb(0x54, 0xd1, 0x8f),
    Color32::from_rgb(0xf0, 0xb4, 0x29),
    Color32::from_rgb(0xff, 0x6b, 0x6b),
    Color32::from_rgb(0xff, 0x7a, 0xb8),
    Color32::from_rgb(0x8a, 0x93, 0x9e),
    Color32::from_rgb(0x2d, 0xd4, 0xbf),
];

/// Format a filesystem path so a shell parses it as a single argument:
/// unquoted when safe, quoted only when it contains characters the shell
/// would interpret (spaces, quotes, `$`, globs...).
fn path_for_shell(path: &std::path::Path) -> String {
    let text = path.to_string_lossy().into_owned();
    if text.is_empty() || text.chars().any(|c| c.is_control()) {
        // Control characters would corrupt the command line; drop the file.
        return String::new();
    }
    #[cfg(windows)]
    {
        // PowerShell/cmd quote with double quotes (single quotes are literal
        // in cmd). An embedded double quote cannot appear in a real path.
        if text.contains(' ') || text.contains('\t') {
            return format!("\"{text}\"");
        }
        text
    }
    #[cfg(not(windows))]
    {
        // POSIX shells: single-quote, escaping embedded quotes ('it'\''s').
        let safe = text.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(c, '/' | '.' | '_' | '-' | ':' | '@' | '%' | '+' | '=' | ',')
        });
        if safe {
            text
        } else {
            format!("'{}'", text.replace('\'', "'\\''"))
        }
    }
}

/// Build the text to type when files are dropped on the terminal: one
/// shell-ready path per file, space separated. Returns `None` when the drop
/// carried no usable file path (e.g. in-memory data from a web browser).
fn format_dropped_paths(files: &[egui::DroppedFile]) -> Option<String> {
    let parts: Vec<String> = files
        .iter()
        .filter_map(|file| file.path.as_ref())
        .map(|path| path_for_shell(path))
        .filter(|p| !p.is_empty())
        .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" "))
    }
}



fn parse_hex_color(s: &str) -> Option<Color32> {
    let t = s.trim().trim_start_matches('#');
    if t.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&t[0..2], 16).ok()?;
    let g = u8::from_str_radix(&t[2..4], 16).ok()?;
    let b = u8::from_str_radix(&t[4..6], 16).ok()?;
    Some(Color32::from_rgb(r, g, b))
}

#[cfg(not(target_os = "macos"))]
#[derive(Clone, Copy)]
enum WindowControl {
    Minimize,
    Maximize,
    Close,
}

#[cfg(not(target_os = "macos"))]
fn window_control_button(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    kind: WindowControl,
    panel: Color32,
    fg: Color32,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::CLICK);
    let hovered = resp.hovered();
    let bg = match (kind, hovered) {
        (WindowControl::Close, true) => Color32::from_rgb(0xE8, 0x4B, 0x4B),
        (_, true) => hover_overlay(panel, 24),
        _ => Color32::TRANSPARENT,
    };
    let icon = match (kind, hovered) {
        (WindowControl::Close, true) => Color32::WHITE,
        _ => ensure_contrast(fg, panel, 4.5),
    };

    ui.painter().rect_filled(rect, 0.0, bg);

    let c = rect.center();
    let stroke = Stroke::new(1.2_f32, icon);
    match kind {
        WindowControl::Minimize => {
            ui.painter().line_segment(
                [
                    egui::pos2(c.x - 5.0, c.y + 0.5),
                    egui::pos2(c.x + 5.0, c.y + 0.5),
                ],
                stroke,
            );
        }
        WindowControl::Maximize => {
            let r = egui::Rect::from_center_size(c, egui::vec2(10.0, 10.0));
            ui.painter()
                .rect_stroke(r, 2.0, stroke, egui::StrokeKind::Inside);
        }
        WindowControl::Close => {
            ui.painter().line_segment(
                [
                    egui::pos2(c.x - 4.5, c.y - 4.5),
                    egui::pos2(c.x + 4.5, c.y + 4.5),
                ],
                stroke,
            );
            ui.painter().line_segment(
                [
                    egui::pos2(c.x + 4.5, c.y - 4.5),
                    egui::pos2(c.x - 4.5, c.y + 4.5),
                ],
                stroke,
            );
        }
    }

    resp.on_hover_text(match kind {
        WindowControl::Minimize => "Minimizar",
        WindowControl::Maximize => "Maximizar / Restaurar",
        WindowControl::Close => "Cerrar",
    })
}

// None disables both importing shell history and recording new commands.
#[derive(Clone)]
struct CommandHistory(Option<VecDeque<String>>);

impl CommandHistory {
    fn load(enabled: bool, read: impl FnOnce() -> VecDeque<String>) -> Self {
        Self(enabled.then(read))
    }

    fn append_older(&mut self, older: &Self) {
        let (Some(entries), Some(saved)) = (&mut self.0, &older.0) else { return; };
        let recent: std::collections::HashSet<_> = entries.iter().cloned().collect();
        let remaining = 2000usize.saturating_sub(entries.len());
        entries.extend(saved.iter().filter(|cmd| !recent.contains(*cmd)).take(remaining).cloned());
    }

    fn record(&mut self, text: &str) {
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

    fn suggest(&self, line: &str) -> Option<String> {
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

fn load_shell_history() -> VecDeque<String> {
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
                    line.splitn(2, ';').nth(1).unwrap_or(line)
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

fn is_sensitive_command(cmd: &str) -> bool {
    let l = cmd.to_lowercase();
    // Direct secret/password entry patterns
    let sensitive_prefixes = [
        "sudo -s", "sudo su", "su ", "su\n", "passwd", "sshpass ",
        "mysql ", "psql ", "redis-cli -a", "gpg --passphrase",
    ];
    if sensitive_prefixes.iter().any(|p| l.starts_with(p)) {
        // allow normal sudo command recording? no, the password is entered later; command itself is fine
        // but keep only obvious sensitive commands
    }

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

fn looks_like_password_prompt(chunk: &[u8]) -> bool {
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

/// Compute the visible title for a tab that is not manually renamed.
///
/// A freshly created tab keeps a temporary "Nueva Pestaña - <dir>" label. As
/// soon as the shell changes directory for the first time, the label drops the
/// prefix and starts following the current directory like older tabs do.
fn resolve_tab_title(
    new_tab_title_pending: &mut bool,
    initial_cwd: &mut Option<String>,
    cwd: Option<String>,
    fallback: String,
) -> String {
    let default_name = match cwd
        .as_deref()
        .map(short_cwd_name)
        .filter(|s| !s.is_empty())
    {
        Some(name) => name,
        // A brand-new tab starts in the home directory. If the OS has not
        // reported the cwd yet, show "~" instead of a generic window title.
        None if *new_tab_title_pending => "~".to_string(),
        None if fallback.trim().is_empty() => "Shell".to_string(),
        None => fallback,
    };
    if *new_tab_title_pending {
        match (initial_cwd.as_deref(), cwd.as_deref()) {
            // The shell changed directory: stop showing the temporary
            // "Nueva Pestaña - <dir>" label and follow the cwd again.
            (Some(initial), Some(current)) if initial != current => {
                *new_tab_title_pending = false;
            }
            // The OS did not report a cwd at spawn time (e.g. Windows). Treat
            // the first report as the startup directory, not a `cd`.
            (None, Some(current)) => {
                *initial_cwd = Some(current.to_string());
            }
            _ => {}
        }
    }
    if *new_tab_title_pending {
        format!("Nueva Pestaña - {default_name}")
    } else {
        default_name
    }
}

fn short_cwd_name(path: &str) -> String {
    if path.is_empty() {
        return "Shell".to_string();
    }
    let home = std::env::var("HOME")
        .ok()
        .or_else(|| std::env::var("USERPROFILE").ok());
    if let Some(home) = home.as_deref() {
        if path == home {
            return "~".to_string();
        }
    }
    let normalized = path.replace('\\', "/");
    normalized
        .trim_end_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .last()
        .map(|s| s.to_string())
        .unwrap_or_else(|| path.to_string())
}

fn theme_description(name: &str) -> &'static str {
    match name {
        "Oscuro" => "Oscuro moderno y limpio",
        "Tokyo Night" => "Azul noche inspirado en Tokio",
        "Catppuccin Mocha" => "Suave, pastel y cómodo",
        "Dracula" => "El clásico púrpura vibrante",
        "Gruvbox Dark" => "Retro cálido de contraste medio",
        "One Dark" => "El gris azulado de Atom",
        "Rosé Pine" => "Elegante, apagado y rosado",
        "Everforest" => "Verde bosque relajante",
        "Kanagawa" => "Tinta japonesa azul y crema",
        "Nord" => "Azules fríos del norte",
        "Monokai" => "Contraste cálido clásico",
        "Cyberpunk" => "Neón rosa y verde sobre negro",
        "Solarized Dark" => "Paleta Solarized para sesiones largas",
        "Claro" => "Tema claro para entornos iluminados",
        "Solarized Light" => "Solarized en versión clara",
        _ => "Tema personalizado",
    }
}

fn to_color32(c: crate::terminal::Color) -> Color32 {
    Color32::from_rgb(c.r, c.g, c.b)
}

#[allow(clippy::too_many_arguments)]
fn layout_interact(
    ui: &egui::Ui,
    painter: &egui::Painter,
    node: &mut PaneNode,
    rect: egui::Rect,
    tab_index: usize,
    depth: usize,
    out: &mut Vec<(usize, egui::Rect)>,
    accent: Color32,
    border: Color32,
    border_dim: Color32,
) {
    const GAP: f32 = 4.0;
    match node {
        PaneNode::Leaf(id) => out.push((*id, rect)),
        PaneNode::Split {
            vertical,
            ratio,
            first,
            second,
        } => {
            let total = if *vertical { rect.width() } else { rect.height() };
            let first_len = (total * ratio.clamp(0.15, 0.85))
                .round()
                .clamp(GAP, (total - GAP).max(GAP));
            let divider = if *vertical {
                egui::Rect::from_min_size(
                    egui::pos2(rect.left() + first_len - GAP * 0.5, rect.top()),
                    egui::vec2(GAP, rect.height()),
                )
            } else {
                egui::Rect::from_min_size(
                    egui::pos2(rect.left(), rect.top() + first_len - GAP * 0.5),
                    egui::vec2(rect.width(), GAP),
                )
            };
            let id = egui::Id::new(("glyph_split", tab_index, depth));
            let resp = ui.interact(divider, id, egui::Sense::CLICK | egui::Sense::DRAG);
            let delta = resp.drag_delta();
            let dragged = resp.dragged();
            let hovered = resp.hovered();
            let color = if dragged {
                accent
            } else if hovered {
                border
            } else {
                border_dim
            };
            painter.rect_filled(divider, 2.0, color);
            let d = if *vertical { delta.x } else { delta.y };
            if d != 0.0 {
                *ratio = (*ratio + d / total.max(1.0)).clamp(0.15, 0.85);
            }
            resp.on_hover_cursor(if *vertical {
                egui::CursorIcon::ResizeHorizontal
            } else {
                egui::CursorIcon::ResizeVertical
            });
            let (r1, r2) = if *vertical {
                (
                    egui::Rect::from_min_max(
                        rect.left_top(),
                        egui::pos2(divider.left(), rect.bottom()),
                    ),
                    egui::Rect::from_min_max(
                        egui::pos2(divider.right(), rect.top()),
                        rect.right_bottom(),
                    ),
                )
            } else {
                (
                    egui::Rect::from_min_max(
                        rect.left_top(),
                        egui::pos2(rect.right(), divider.top()),
                    ),
                    egui::Rect::from_min_max(
                        egui::pos2(rect.left(), divider.bottom()),
                        rect.right_bottom(),
                    ),
                )
            };
            layout_interact(
                ui, painter, first, r1, tab_index, depth * 2 + 1, out, accent, border, border_dim,
            );
            layout_interact(
                ui, painter, second, r2, tab_index, depth * 2 + 2, out, accent, border, border_dim,
            );
        }
    }
}

/// True when the cells the ghost suggestion would cover already hold text.
fn ghost_overlaps_text(line: &[Cell], start_col: usize, chars: usize) -> bool {
    if chars == 0 {
        return false;
    }
    let end = (start_col + chars).min(line.len());
    (start_col..end).any(|i| line[i].c != ' ')
}

fn pos_to_cell(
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
fn selection_deletion_payload(
    line: &[Cell],
    cursor_col: usize,
    sel_start: usize,
    sel_end: usize,
    app_cursor: bool,
) -> Option<String> {
    let (content_start, content_end) = crate::session::line_content_range(line);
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

/// Where the active-tab index lands after the tab at `from` is moved to
/// final index `to` (Vec remove+insert semantics).
fn moved_active_index(active: usize, from: usize, to: usize) -> usize {
    if active == from {
        to
    } else if from < active && active <= to {
        active - 1
    } else if to <= active && active < from {
        active + 1
    } else {
        active
    }
}

/// Prefix of an autosuggestion suffix up to and including the first
/// space after a word (fish-style Ctrl+→ acceptance), or the whole
/// suffix when it contains no such space.
fn accept_word_prefix(suffix: &str) -> &str {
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

fn normalize_selection(a: CellPos, b: CellPos) -> (CellPos, CellPos) {
    if (a.row, a.col) <= (b.row, b.col) {
        (a, b)
    } else {
        (b, a)
    }
}

fn selected_text(term: &Terminal, start: CellPos, end: CellPos) -> String {
    let (start, end) = normalize_selection(start, end);
    let mut out = String::new();
    for row in start.row..=end.row {
        let Some(line) = term.buffer_line(row) else { return String::new(); };
        let c0 = if row == start.row { start.col } else { 0 };
        let c1 = if row == end.row {
            end.col.min(line.len().saturating_sub(1))
        } else {
            line.len().saturating_sub(1)
        };
        if line.is_empty() {
            continue;
        }
        let mut s = String::new();
        for c in c0..=c1.min(line.len().saturating_sub(1)) {
            line[c].push_text(&mut s);
        }
        if row != end.row {
            while s.ends_with(' ') {
                s.pop();
            }
            out.push_str(&s);
            out.push('\n');
        } else {
            // last line: trim trailing spaces only past selection end intent? keep as selected
            while s.ends_with(' ') {
                s.pop();
            }
            out.push_str(&s);
        }
    }
    out
}

fn read_clipboard_text() -> Option<String> {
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

/// Whether an `egui::Event::Copy` command should copy the selection instead
/// of sending SIGINT.
///
/// On macOS egui-winit only emits `Event::Copy` for Cmd+C (plain Ctrl+C stays
/// a key event that reaches the PTY as `^C`), so it is always a copy. On
/// Windows/Linux both Ctrl+C and Ctrl+Shift+C become `Event::Copy`; only the
/// Shift variant copies (plus Windows Terminal's Ctrl+C-with-selection
/// convention and the dedicated Copy key, which carries no Ctrl).
fn copy_event_is_copy(
    is_mac: bool,
    is_windows: bool,
    ctrl: bool,
    shift: bool,
    has_selection: bool,
) -> bool {
    if is_mac || shift || !ctrl {
        return true;
    }
    is_windows && has_selection
}

/// Keys that need terminal escape sequences instead of printable text.
fn is_special_key(key: Key) -> bool {
    matches!(
        key,
        Key::Enter
            | Key::Backspace
            | Key::Tab
            | Key::Escape
            | Key::ArrowUp
            | Key::ArrowDown
            | Key::ArrowLeft
            | Key::ArrowRight
            | Key::Home
            | Key::End
            | Key::Insert
            | Key::Delete
            | Key::PageUp
            | Key::PageDown
            | Key::F1
            | Key::F2
            | Key::F3
            | Key::F4
            | Key::F5
            | Key::F6
            | Key::F7
            | Key::F8
            | Key::F9
            | Key::F10
            | Key::F11
            | Key::F12
    )
}

/// On macOS, Option composes printable characters (`Option+2` → `@` on
/// Spanish layouts). egui delivers the composed character as `Event::Text`,
/// so forwarding the Meta sequence for the same press would type it twice.
/// Keys without a composed character (arrows, F-keys, Enter…) still send
/// their escape sequences.
fn option_composes_text(key: Key, modifiers: Modifiers) -> bool {
    cfg!(target_os = "macos")
        && modifiers.alt
        && !modifiers.ctrl
        && !modifiers.command
        && !modifiers.mac_cmd
        && !is_special_key(key)
}

/// Convert a smoothed scroll delta (in points) into whole terminal lines,
/// keeping the fractional remainder in `accum`. Trackpads report many tiny
/// per-frame deltas, so they must add up instead of rounding to a full line
/// on every frame.
fn scroll_lines(accum: &mut f32, delta: f32, px_per_line: f32) -> usize {
    let px_per_line = px_per_line.max(1.0);
    if *accum * delta < 0.0 {
        // Direction changed: drop the stale remainder.
        *accum = 0.0;
    }
    *accum += delta;
    let lines = (*accum / px_per_line).trunc();
    if lines == 0.0 {
        return 0;
    }
    *accum -= lines * px_per_line;
    lines.abs() as usize
}

fn key_to_bytes(key: Key, modifiers: Modifiers, app_cursor: bool) -> Option<Vec<u8>> {
    if modifiers.ctrl && modifiers.shift && (key == Key::C || key == Key::V) {
        return None;
    }

    // xterm modifier parameter: 1 + shift + alt*2 + ctrl*4
    let m: u8 = 1
        + u8::from(modifiers.shift)
        + 2 * u8::from(modifiers.alt)
        + 4 * u8::from(modifiers.ctrl);

    // CSI-capable keys: (first parameter, final byte)
    let csi: Option<(u8, u8)> = match key {
        Key::ArrowUp => Some((1, b'A')),
        Key::ArrowDown => Some((1, b'B')),
        Key::ArrowRight => Some((1, b'C')),
        Key::ArrowLeft => Some((1, b'D')),
        Key::Home => Some((1, b'H')),
        Key::End => Some((1, b'F')),
        Key::Insert => Some((2, b'~')),
        Key::Delete => Some((3, b'~')),
        Key::PageUp => Some((5, b'~')),
        Key::PageDown => Some((6, b'~')),
        Key::F1 => Some((1, b'P')),
        Key::F2 => Some((1, b'Q')),
        Key::F3 => Some((1, b'R')),
        Key::F4 => Some((1, b'S')),
        Key::F5 => Some((15, b'~')),
        Key::F6 => Some((17, b'~')),
        Key::F7 => Some((18, b'~')),
        Key::F8 => Some((19, b'~')),
        Key::F9 => Some((20, b'~')),
        Key::F10 => Some((21, b'~')),
        Key::F11 => Some((23, b'~')),
        Key::F12 => Some((24, b'~')),
        _ => None,
    };

    if let Some((p, fin)) = csi {
        if m == 1 {
            // Plain encodings (legacy forms)
            let seq: &[u8] = match key {
                Key::ArrowUp => {
                    if app_cursor {
                        b"\x1bOA"
                    } else {
                        b"\x1b[A"
                    }
                }
                Key::ArrowDown => {
                    if app_cursor {
                        b"\x1bOB"
                    } else {
                        b"\x1b[B"
                    }
                }
                Key::ArrowRight => {
                    if app_cursor {
                        b"\x1bOC"
                    } else {
                        b"\x1b[C"
                    }
                }
                Key::ArrowLeft => {
                    if app_cursor {
                        b"\x1bOD"
                    } else {
                        b"\x1b[D"
                    }
                }
                Key::Home => {
                    if app_cursor {
                        b"\x1bOH"
                    } else {
                        b"\x1b[H"
                    }
                }
                Key::End => {
                    if app_cursor {
                        b"\x1bOF"
                    } else {
                        b"\x1b[F"
                    }
                }
                Key::Insert => b"\x1b[2~",
                Key::Delete => b"\x1b[3~",
                Key::PageUp => b"\x1b[5~",
                Key::PageDown => b"\x1b[6~",
                Key::F1 => b"\x1bOP",
                Key::F2 => b"\x1bOQ",
                Key::F3 => b"\x1bOR",
                Key::F4 => b"\x1bOS",
                Key::F5 => b"\x1b[15~",
                Key::F6 => b"\x1b[17~",
                Key::F7 => b"\x1b[18~",
                Key::F8 => b"\x1b[19~",
                Key::F9 => b"\x1b[20~",
                Key::F10 => b"\x1b[21~",
                Key::F11 => b"\x1b[23~",
                Key::F12 => b"\x1b[24~",
                _ => return None,
            };
            return Some(seq.to_vec());
        }
        // Modified encoding: CSI p ; m <final>
        return Some(format!("\x1b[{};{}{}", p, m, fin as char).into_bytes());
    }

    // Ctrl combos (with or without shift / alt) -> C0 control bytes
    if modifiers.ctrl {
        if let Some(b) = ctrl_byte(key) {
            let mut out = Vec::with_capacity(2);
            if modifiers.alt {
                out.push(0x1b);
            }
            out.push(b);
            return Some(out);
        }
    }

    // Enter / Backspace / Tab / Escape (optionally Meta-prefixed)
    let base: Vec<u8> = match key {
        Key::Enter => b"\r".to_vec(),
        Key::Backspace => vec![0x7f],
        Key::Tab => {
            if modifiers.shift {
                b"\x1b[Z".to_vec()
            } else {
                b"\t".to_vec()
            }
        }
        Key::Escape => vec![0x1b],
        _ => {
            // Meta (Alt) + printable key -> ESC + char (nano M- combos, etc.)
            if modifiers.alt && !modifiers.ctrl {
                if let Some(c) = meta_char(key) {
                    return Some(vec![0x1b, c]);
                }
            }
            return None;
        }
    };
    if modifiers.alt {
        let mut out = vec![0x1b];
        out.extend_from_slice(&base);
        return Some(out);
    }
    Some(base)
}

fn ctrl_byte(key: Key) -> Option<u8> {
    let byte = match key {
        Key::A => 0x01,
        Key::B => 0x02,
        Key::C => 0x03,
        Key::D => 0x04,
        Key::E => 0x05,
        Key::F => 0x06,
        Key::G => 0x07,
        Key::H => 0x08,
        Key::I => 0x09,
        Key::J => 0x0a,
        Key::K => 0x0b,
        Key::L => 0x0c,
        Key::M => 0x0d,
        Key::N => 0x0e,
        Key::O => 0x0f,
        Key::P => 0x10,
        Key::Q => 0x11,
        Key::R => 0x12,
        Key::S => 0x13,
        Key::T => 0x14,
        Key::U => 0x15,
        Key::V => 0x16,
        Key::W => 0x17,
        Key::X => 0x18,
        Key::Y => 0x19,
        Key::Z => 0x1a,
        Key::OpenBracket => 0x1b,
        Key::Backslash => 0x1c,
        Key::CloseBracket => 0x1d,
        Key::Space => 0x00,
        Key::Num2 => 0x00,
        Key::Num3 => 0x1b,
        Key::Num4 => 0x1c,
        Key::Num5 => 0x1d,
        Key::Num6 => 0x1e,
        Key::Num7 => 0x1f,
        Key::Num8 => 0x7f,
        Key::Backspace => 0x08,
        _ => return None,
    };
    Some(byte)
}

fn meta_char(key: Key) -> Option<u8> {
    let c = match key {
        Key::A => 'a',
        Key::B => 'b',
        Key::C => 'c',
        Key::D => 'd',
        Key::E => 'e',
        Key::F => 'f',
        Key::G => 'g',
        Key::H => 'h',
        Key::I => 'i',
        Key::J => 'j',
        Key::K => 'k',
        Key::L => 'l',
        Key::M => 'm',
        Key::N => 'n',
        Key::O => 'o',
        Key::P => 'p',
        Key::Q => 'q',
        Key::R => 'r',
        Key::S => 's',
        Key::T => 't',
        Key::U => 'u',
        Key::V => 'v',
        Key::W => 'w',
        Key::X => 'x',
        Key::Y => 'y',
        Key::Z => 'z',
        Key::Num0 => '0',
        Key::Num1 => '1',
        Key::Num2 => '2',
        Key::Num3 => '3',
        Key::Num4 => '4',
        Key::Num5 => '5',
        Key::Num6 => '6',
        Key::Num7 => '7',
        Key::Num8 => '8',
        Key::Num9 => '9',
        Key::Minus => '-',
        Key::Plus | Key::Equals => '=',
        Key::Comma => ',',
        Key::Period => '.',
        Key::Slash => '/',
        Key::Semicolon => ';',
        Key::Quote => '\'',
        Key::Backtick => '`',
        Key::OpenBracket => '[',
        Key::CloseBracket => ']',
        Key::Backslash => '\\',
        Key::Space => ' ',
        _ => return None,
    };
    Some(c as u8)
}

/// Bundled symbol fallback (Noto Sans Symbols 2, SIL OFL 1.1; see
/// `assets/fonts/NotoSansSymbols2-OFL.txt`). It covers the glyphs plain
/// monospace fonts lack and TUIs rely on for spinners and status icons:
/// Braille (U+2800-U+28FF, e.g. OpenCode's default "dots" spinner and its
/// title shimmer), arcs/quadrants (U+25DC-U+25DF, U+25F4-U+25F7), geometric
/// shapes, dingbats and the U+1FB00 octants. Without a fallback covering
/// these, egui renders its replacement box (tofu) instead.
/// Subsetted to terminal symbol ranges and gzipped by
/// `scripts/subset-bundled-fonts.py` (269 KB raw / 115 KB embedded,
/// down from 1.2 MB upstream; retained glyphs are unchanged).
const BUNDLED_SYMBOL_FONT: &[u8] =
    include_bytes!("../../assets/fonts/NotoSansSymbols2-Regular.ttf.gz");

/// Bundled Nerd Font symbols (Symbols Nerd Font Mono; see
/// `assets/fonts/SymbolsNerdFontMono-LICENSE.txt` and
/// `SymbolsNerdFontMono-ATTRIBUTION.txt`). Covers the Private Use Area
/// icon glyphs TUIs such as starship/eza/yazi emit (powerline separators
/// U+E0B0..., Font Awesome, codicons...), which no plain monospace or
/// symbol font provides. Bundled so icons work with no system Nerd Font
/// installed; a system Nerd Font still fills any gaps it has.
/// Subsetted to the BMP (the SMP Material Design set, ~6.9k glyphs, is
/// left to a system Nerd Font) and gzipped by
/// `scripts/subset-bundled-fonts.py` (1.2 MB raw / 795 KB embedded,
/// down from 2.5 MB upstream; retained glyphs are unchanged).
const BUNDLED_NERD_FONT: &[u8] =
    include_bytes!("../../assets/fonts/SymbolsNerdFontMono-Regular.ttf.gz");

/// System fallback fonts larger than this are skipped. egui parses every
/// font in a family at first use and keeps the bytes around, so loading
/// e.g. a 19 MB Noto CJK collection on every start would tax every user
/// for a script most never display; smaller per-script fallbacks (such
/// as Droid Sans Fallback) are still picked up.
const MAX_FALLBACK_FONT_BYTES: u64 = 8 * 1024 * 1024;

/// Filename substrings (compared lowercase, with spaces/`_`/`-` removed) of
/// system fallback fonts, in priority order. The first matching file for
/// each pattern is loaded once. Nerd Font / icon fonts come first because
/// they are the only common source of Private Use Area glyphs (powerline
/// separators, file icons, Font Awesome, ...); broad symbol fonts follow.
const FALLBACK_FONT_PATTERNS: &[&str] = &[
    "symbolsnerdfontmono",
    "symbolsnerdfont",
    "nerdfont",
    // Meslo is the classic Powerline-patched family; its Nerd Font files
    // are named e.g. "MesloLGSNF-Regular" with no "nerd" in the name.
    "meslo",
    "fontawesome",
    "materialdesignicons",
    "powerline",
    "notosanssymbols2",
    "notosanssymbols",
    "freemono",
    "dejavusans",
    "freesans",
    "notosansmath",
    // CJK: the huge multi-face collections are size-guarded out (see
    // MAX_FALLBACK_FONT_BYTES); smaller fallbacks still load.
    "notosanscjk",
    "notoserifcjk",
    "droidsansfallback",
    "symbola",
    "unifont",
    "seguisym",
    "segoeuisymbol",
    "applesymbols",
    "arialunicode",
    "opensymbol",
];

/// Lowercase a font file name and drop separators so patterns match names
/// like "Segoe UI Symbol.ttf" and "SymbolsNerdFontMono-Regular.ttf" alike.
fn normalize_font_file_name(name: &str) -> String {
    name.to_lowercase()
        .chars()
        .filter(|c| !matches!(c, ' ' | '_' | '-'))
        .collect()
}

fn fallback_pattern_matches(normalized_name: &str, pattern: &str) -> bool {
    // DejaVu Sans Mono is a primary-font candidate, not a fallback; the
    // plain (proportional) DejaVu Sans is the one with Braille coverage.
    if pattern == "dejavusans" && normalized_name.contains("dejavusansmono") {
        return false;
    }
    normalized_name.contains(pattern)
}

/// Prefer regular faces over bold/italic/oblique variants of a fallback
/// font, then shorter paths (system truetype dirs over nested copies).
fn fallback_variant_penalty(path: &str) -> (usize, usize) {
    let lower = normalize_font_file_name(path);
    let penalty = if lower.contains("bold") {
        2
    } else if lower.contains("italic") || lower.contains("oblique") {
        1
    } else {
        0
    };
    (penalty, path.len())
}

// The last glyph's bounding box can include a fractional pixel that
// egui rounds away between glyphs. Measure the actual pen movement.
fn grid_advance(galley: &egui::Galley) -> f32 {
    let glyphs = &galley.rows[0].glyphs;
    let last = glyphs.len() - 1;
    ((glyphs[last].pos.x - glyphs[0].pos.x) / last as f32).max(1.0)
}

fn primary_fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let mut candidates: Vec<String> = Vec::new();

    #[cfg(target_os = "linux")]
    {
        candidates.extend(
            [
                "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
                "/usr/share/fonts/TTF/DejaVuSansMono.ttf",
                "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf",
                "/usr/share/fonts/liberation-mono/LiberationMono-Regular.ttf",
                "/usr/share/fonts/truetype/ubuntu/UbuntuMono-R.ttf",
                "/usr/share/fonts/noto/NotoSansMono-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoSansMono-Regular.ttf",
            ]
            .into_iter()
            .map(|s| s.to_string()),
        );
    }

    #[cfg(target_os = "macos")]
    {
        candidates.extend(
            [
                "/System/Library/Fonts/Menlo.ttc",
                "/System/Library/Fonts/SFNSMono.ttf",
                "/Library/Fonts/Menlo.ttf",
                "/System/Library/Fonts/Supplemental/Menlo.ttc",
            ]
            .into_iter()
            .map(|s| s.to_string()),
        );
    }

    #[cfg(target_os = "windows")]
    {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".to_string());
        for name in ["consola.ttf", "CascadiaMono.ttf", "lucon.ttf", "cour.ttf"] {
            candidates.push(format!("{}\\Fonts\\{}", windir, name));
        }
    }

    // First found monospace becomes the primary font; the rest join the
    // fallback chain so missing glyphs can resolve from other mono fonts.
    let mut inserted_primary = false;
    let mut mono_slot = 0usize;
    for path in &candidates {
        if let Ok(data) = std::fs::read(path) {
            let name = if !inserted_primary {
                inserted_primary = true;
                "mono".to_owned()
            } else {
                mono_slot += 1;
                format!("mono{}", mono_slot)
            };
            fonts.font_data.insert(
                name.clone(),
                std::sync::Arc::new(FontData::from_owned(data)),
            );
            if name == "mono" {
                fonts
                    .families
                    .get_mut(&FontFamily::Monospace)
                    .unwrap()
                    .insert(0, name.clone());
                fonts
                    .families
                    .get_mut(&FontFamily::Proportional)
                    .unwrap()
                    .insert(0, name);
            } else {
                fonts
                    .families
                    .get_mut(&FontFamily::Monospace)
                    .unwrap()
                    .push(name.clone());
                fonts
                    .families
                    .get_mut(&FontFamily::Proportional)
                    .unwrap()
                    .push(name);
            }
        }
    }

    // Symbol fallback fonts so exotic prompt glyphs (kali `㉿`, powerline,
    // nerd icons, Braille spinners, CJK punctuation...) never render as
    // tofu boxes. egui walks each family in order and uses the first font
    // that has the glyph, so append fallbacks after the mono candidates.
    // Order among fallbacks decides whose glyph wins (and its advance
    // width), so it is deliberate:
    //
    // 1. Bundled Nerd Font symbols: monospaced PUA icons (powerline,
    //    Font Awesome...). Before system fonts so the monospaced variant
    //    wins over a proportional Nerd Font's double-width icons.
    insert_bundled_font(&mut fonts, "bundled_nerd_symbols_mono", BUNDLED_NERD_FONT);

    fonts
}

fn build_font_definitions() -> FontDefinitions {
    let mut fonts = primary_fonts();
    // 2. System symbol/icon fonts, notably a user-installed Nerd Font for
    //    Private Use Area icons a bundled font lacks, and monospaced
    //    symbol fonts such as FreeMono whose advances match the cell
    //    width exactly. One file per pattern, regular faces first.
    let system_fonts = find_symbol_fonts();
    let mut inserted_paths: Vec<&str> = Vec::new();
    for pattern in FALLBACK_FONT_PATTERNS {
        // The bundled symbol font (step 3) is this pattern's canonical
        // copy; loading a second full one would only duplicate it.
        // (Symbols Nerd Font Mono is *not* skipped: a full system copy
        // fills the SMP Material Design set the bundle omits.)
        if *pattern == "notosanssymbols2" {
            continue;
        }
        let mut candidates: Vec<&String> = system_fonts
            .iter()
            .filter(|path| !inserted_paths.contains(&path.as_str()))
            .filter(|path| {
                let name = std::path::Path::new(path.as_str())
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default();
                fallback_pattern_matches(&normalize_font_file_name(name), pattern)
            })
            .collect();
        if candidates.is_empty() {
            continue;
        }
        candidates.sort_by_key(|path| fallback_variant_penalty(path.as_str()));
        // Size guard: never load a huge collection at startup. Walk the
        // candidates in preference order so an oversized first choice
        // (e.g. a Regular .ttc) does not block a usable smaller face.
        for font_path in candidates {
            if std::fs::metadata(font_path).map(|m| m.len()).unwrap_or(u64::MAX)
                > MAX_FALLBACK_FONT_BYTES
            {
                continue;
            }
            if let Ok(data) = std::fs::read(font_path.as_str()) {
                let name = format!("sym_{pattern}");
                if fonts.font_data.contains_key(&name) {
                    break;
                }
                inserted_paths.push(font_path.as_str());
                fonts.font_data.insert(
                    name.clone(),
                    std::sync::Arc::new(FontData::from_owned(data)),
                );
                fonts
                    .families
                    .get_mut(&FontFamily::Monospace)
                    .unwrap()
                    .push(name.clone());
                fonts
                    .families
                    .get_mut(&FontFamily::Proportional)
                    .unwrap()
                    .push(name);
                break;
            }
        }
    }

    // 3. Bundled symbol font last: always present, even on systems with
    //    no symbol font installed (minimal Linux, stock macOS/Windows),
    //    but behind system fonts so a monospaced face (FreeMono) wins
    //    glyphs like Braille and keeps advances cell-aligned.
    insert_bundled_font(&mut fonts, "bundled_noto_symbols2", BUNDLED_SYMBOL_FONT);

    fonts
}

/// Decompress a gzipped bundled font (see `BUNDLED_*_FONT`). These are
/// fallback-only: on any decompression failure the font is skipped and
/// the remaining fallback chain still applies (the glyph-coverage test
/// in this module guards against a corrupted asset shipping unnoticed).
fn gunzip_font(gzipped: &[u8]) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut data = Vec::new();
    flate2::read::GzDecoder::new(gzipped)
        .read_to_end(&mut data)
        .ok()?;
    Some(data)
}

/// Register a gzipped font embedded with `include_bytes!` in both families.
fn insert_bundled_font(fonts: &mut FontDefinitions, name: &str, gzipped: &'static [u8]) {
    let Some(data) = gunzip_font(gzipped) else {
        return;
    };
    fonts.font_data.insert(
        name.to_string(),
        std::sync::Arc::new(FontData::from_owned(data)),
    );
    fonts
        .families
        .get_mut(&FontFamily::Monospace)
        .unwrap()
        .push(name.to_string());
    fonts
        .families
        .get_mut(&FontFamily::Proportional)
        .unwrap()
        .push(name.to_string());
}

/// Font directories searched for system fallback fonts.
fn font_search_roots() -> Vec<std::path::PathBuf> {
    let mut roots: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(home) = std::env::var("HOME") {
        roots.push(std::path::PathBuf::from(&home).join(".fonts"));
        roots.push(std::path::PathBuf::from(&home).join(".local/share/fonts"));
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Ok(xdg_data_home) = std::env::var("XDG_DATA_HOME") {
            if !xdg_data_home.is_empty() {
                roots.push(std::path::PathBuf::from(xdg_data_home).join("fonts"));
            }
        }
    }
    roots.push(std::path::PathBuf::from("/usr/share/fonts"));
    roots.push(std::path::PathBuf::from("/usr/local/share/fonts"));
    #[cfg(target_os = "windows")]
    {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".to_string());
        roots.push(std::path::PathBuf::from(windir).join("Fonts"));
        if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
            roots.push(
                std::path::PathBuf::from(local_app_data)
                    .join("Microsoft/Windows/Fonts"),
            );
        }
    }
    #[cfg(target_os = "macos")]
    {
        roots.push(std::path::PathBuf::from("/System/Library/Fonts"));
        roots.push(std::path::PathBuf::from("/Library/Fonts"));
        if let Ok(home) = std::env::var("HOME") {
            roots.push(std::path::PathBuf::from(home).join("Library/Fonts"));
        }
    }
    roots
}

/// Best-effort recursive search for system symbol/icon fallback fonts.
///
/// The depth travels with each directory on the stack (a subdirectory is
/// one level deeper than its parent). An earlier version counted *visited*
/// directories instead, so the walk stopped after a handful of unrelated
/// folders and never reached e.g. `truetype/noto/` — no fallback font was
/// ever found and missing glyphs rendered as tofu.
fn find_symbol_fonts() -> Vec<String> {
    find_symbol_fonts_in(&font_search_roots())
}

fn find_symbol_fonts_in(roots: &[std::path::PathBuf]) -> Vec<String> {
    const MAX_DEPTH: usize = 4;
    const MAX_DIRS: usize = 4096;
    let mut found: Vec<String> = Vec::new();
    let mut stack: Vec<(std::path::PathBuf, usize)> =
        roots.iter().map(|root| (root.clone(), 0)).collect();
    let mut visited_dirs = 0usize;
    while let Some((dir, depth)) = stack.pop() {
        visited_dirs += 1;
        if visited_dirs > MAX_DIRS {
            break;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if entry.file_type().map(|t| t.is_dir() || (t.is_symlink() && path.is_dir())).unwrap_or(false) {
                if depth < MAX_DEPTH {
                    stack.push((path, depth + 1));
                }
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let lname = name.to_lowercase();
            if !lname.ends_with(".ttf") && !lname.ends_with(".ttc") && !lname.ends_with(".otf") {
                continue;
            }
            // Colour emoji fonts (CBDT bitmaps) cannot be rasterised
            // by egui; including them would only add more tofu boxes.
            if lname.contains("emoji") {
                continue;
            }
            let normalized = normalize_font_file_name(name);
            if FALLBACK_FONT_PATTERNS
                .iter()
                .any(|pattern| fallback_pattern_matches(&normalized, pattern))
            {
                found.push(path.to_string_lossy().to_string());
            }
        }
    }
    found.sort();
    found.dedup();
    found
}

fn setup_style(ctx: &egui::Context, theme: &Theme) {
    ctx.options_mut(|o| {
        o.zoom_with_keyboard = false;
        // egui's default 0.3 s double-click window is shorter than a
        // typical human double-click (~0.35-0.5 s), which made tab
        // double-clicks (rename) and word selection feel flaky. 0.5 s
        // matches common OS defaults.
        o.input_options.max_double_click_delay = 0.5;
    });
    let mut style = (*ctx.style()).clone();
    // Detect light themes by their panel luminance, not by name, so themes
    // like Solarized Light also get light menus, tooltips and hovers.
    let is_light = is_light_theme(to_color32(theme.panel));
    style.visuals = if is_light {
        egui::Visuals::light()
    } else {
        egui::Visuals::dark()
    };
    style.visuals.panel_fill = to_color32(theme.panel);
    style.visuals.window_fill = to_color32(theme.bg);
    style.visuals.extreme_bg_color = to_color32(theme.panel);
    style.visuals.widgets.noninteractive.fg_stroke.color = to_color32(theme.fg);
    style.visuals.widgets.inactive.fg_stroke.color = to_color32(theme.fg);
    style.visuals.override_text_color = Some(to_color32(theme.fg));
    ctx.set_style(style);
}

/// Live preview of a prompt style, drawn with the active theme colors.
fn render_prompt_preview(ui: &mut egui::Ui, style: &str, c: &PromptColors) {
    let mono = |text: &str, color: Color32| RichText::new(text.to_string()).color(color).monospace();
    let muted = |text: &str| mono(text, c.muted);

    match style {
        "minimal" => {
            ui.horizontal(|ui| {
                ui.label(mono("~/proyecto", c.dir));
                ui.label(mono("  ", c.muted));
                ui.label(mono("❯", c.ok));
            });
        }
        "flecha" => {
            ui.horizontal(|ui| {
                ui.label(mono("➜  ", c.ok));
                ui.label(mono("~/proyecto", c.dir));
                ui.label(muted(" git:("));
                ui.label(mono("main", c.branch));
                ui.label(muted(")"));
            });
        }
        "pro" => {
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.label(muted("╭─  "));
                    ui.label(mono("mario@macbook", c.user));
                    ui.label(muted("  in  "));
                    ui.label(mono("~/proyecto", c.dir));
                    ui.label(muted("  on  "));
                    ui.label(mono("main", c.branch));
                });
                ui.horizontal(|ui| {
                    ui.label(mono("╰─", c.ok));
                    ui.label(mono(" ❯ ", c.muted));
                });
            });
        }
        "bloque" => {
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.label(muted("┌─["));
                    ui.label(mono("mario@macbook", c.user));
                    ui.label(muted("]─["));
                    ui.label(mono("~/proyecto", c.dir));
                    ui.label(muted("]─["));
                    ui.label(mono("main", c.branch));
                    ui.label(muted("]"));
                });
                ui.horizontal(|ui| {
                    ui.label(muted("└─["));
                    ui.label(mono("❯", c.ok));
                    ui.label(muted("]"));
                });
            });
        }
        _ => {
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.label(muted("╭─  "));
                    ui.label(mono("mario@macbook", c.user));
                    ui.label(muted("  "));
                    ui.label(mono("~/proyecto", c.dir));
                    ui.label(muted(" git:("));
                    ui.label(mono("main", c.branch));
                    ui.label(muted(")"));
                });
                ui.horizontal(|ui| {
                    ui.label(mono("╰─", c.ok));
                    ui.label(mono(" ❯ ", c.muted));
                });
            });
        }
    }
}

/// TextEdit with a subtle placeholder drawn in a very muted gray.
fn styled_text_edit(
    ui: &mut egui::Ui,
    text: &mut String,
    hint: &str,
    width: f32,
    hint_color: Color32,
) -> egui::Response {
    let response = ui.add(TextEdit::singleline(text).desired_width(width));
    if text.is_empty() && !response.has_focus() {
        let pos = egui::pos2(response.rect.left() + 8.0, response.rect.center().y);
        // Clip the hint to the field so long hints never paint over the
        // widgets that follow (e.g. the Aplicar button).
        let painter = ui
            .painter()
            .with_clip_rect(response.rect.intersect(ui.clip_rect()));
        painter.text(pos, egui::Align2::LEFT_CENTER, hint, FontId::proportional(13.0), hint_color);
    }
    response
}

/// Palette used by the settings dialog, derived from the active theme so it
/// follows light and dark themes alike.
struct SettingsColors {
    bg: Color32,
    panel: Color32,
    border: Color32,
    text: Color32,
    muted: Color32,
    accent: Color32,
}

impl SettingsColors {
    fn from_theme(theme: &Theme) -> Self {
        Self {
            bg: to_color32(theme.bg),
            panel: to_color32(theme.panel),
            border: blend_color(to_color32(theme.fg), to_color32(theme.bg), 0.82),
            text: to_color32(theme.fg),
            muted: blend_color(to_color32(theme.fg), to_color32(theme.bg), 0.45),
            accent: to_color32(theme.accent),
        }
    }
}

/// Sidebar entry of the settings dialog: full-width row with icon + label.
/// The selected entry gets a subtle accent tint and a left accent bar, as in
/// modern settings UIs (macOS System Settings, VS Code).
fn settings_nav_item(
    ui: &mut egui::Ui,
    icon: Icon,
    label: &str,
    selected: bool,
    current: &mut SettingsTab,
    value: SettingsTab,
    c: &SettingsColors,
) {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 30.0), egui::Sense::click());

    if selected {
        let bg = blend_color(c.accent, c.bg, 0.88);
        ui.painter().rect_filled(rect, 6.0, bg);
        let bar = egui::Rect::from_min_size(
            egui::pos2(rect.left() + 1.0, rect.center().y - 9.0),
            egui::vec2(3.0, 18.0),
        );
        ui.painter().rect_filled(bar, 1.5, c.accent);
    } else if response.hovered() {
        let bg = blend_color(c.text, c.bg, 0.94);
        ui.painter().rect_filled(rect, 6.0, bg);
    }

    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(rect.left() + 16.0, rect.center().y),
        egui::vec2(14.0, 14.0),
    );
    icons::paint(
        &ui.painter(),
        icon,
        icon_rect,
        if selected { c.accent } else { c.muted },
    );

    let font_id = FontId::proportional(13.0);
    let label_color = if selected {
        c.text
    } else {
        blend_color(c.text, c.bg, 0.3)
    };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font_id, label_color);
    let text_pos = egui::pos2(rect.left() + 28.0, rect.center().y - galley.size().y * 0.5);
    ui.painter().galley(text_pos, galley, label_color);

    if response.clicked() {
        *current = value;
    }
}

/// Titled group used by every block of a settings page. Centralizes the look
/// so adding a new setting is just one more section call.
fn settings_section(
    ui: &mut egui::Ui,
    title: &str,
    c: &SettingsColors,
    body: impl FnOnce(&mut egui::Ui),
) {
    ui.group(|ui| {
        // Every section spans the full page width, no matter how narrow its
        // content is, so all groups line up visually.
        ui.set_min_width(ui.available_width().max(0.0));
        ui.label(RichText::new(title).color(c.text).strong().size(13.0));
        ui.add_space(4.0);
        body(ui);
    });
}

fn blend_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

fn relative_luminance(c: Color32) -> f32 {
    let channel = |v: u8| {
        let v = v as f32 / 255.0;
        if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * channel(c.r()) + 0.7152 * channel(c.g()) + 0.0722 * channel(c.b())
}

fn contrast_ratio(a: Color32, b: Color32) -> f32 {
    let (light, dark) = {
        let (la, lb) = (relative_luminance(a), relative_luminance(b));
        if la >= lb { (la, lb) } else { (lb, la) }
    };
    (light + 0.05) / (dark + 0.05)
}

/// Nudge `fg` toward white (dark backgrounds) or black (light backgrounds)
/// until it clears a readable contrast against `bg`. Keeps icon strokes such
/// as the window controls visible on every theme.
fn ensure_contrast(fg: Color32, bg: Color32, min_ratio: f32) -> Color32 {
    if contrast_ratio(fg, bg) >= min_ratio {
        return fg;
    }
    let target = if contrast_ratio(Color32::WHITE, bg) >= contrast_ratio(Color32::BLACK, bg) {
        Color32::WHITE
    } else {
        Color32::BLACK
    };
    let mut color = fg;
    for step in 1..=10 {
        color = blend_color(fg, target, step as f32 * 0.1);
        if contrast_ratio(color, bg) >= min_ratio {
            break;
        }
    }
    color
}

#[derive(Debug, Clone, Copy)]
struct TabVisuals {
    /// Fill color painted over the tab rectangle (may be `TRANSPARENT` when inactive and uncolored).
    bg: Color32,
    /// Actual opaque background behind the tab (equals `panel` when `bg` is `TRANSPARENT`).
    #[cfg_attr(not(test), allow(dead_code))]
    effective_bg: Color32,
    /// Text and close-icon color with readable contrast against `effective_bg`.
    text: Color32,
    /// Top highlight bar shown on the active tab (both uncolored and colored).
    top_accent: Option<Color32>,
    /// Subtle left/right border framing the active tab.
    side_border: Option<Color32>,
}

/// Compute high-contrast, theme-aware visuals for a single tab so the active tab
/// stands out clearly from inactive tabs across both dark and light themes.
fn compute_tab_visuals(
    active: bool,
    hovered: bool,
    custom_color: Option<Color32>,
    panel: Color32,
    term_bg: Color32,
    fg: Color32,
    accent: Color32,
) -> TabVisuals {
    let light = is_light_theme(panel);
    if active {
        let base_accent = custom_color.unwrap_or(accent);
        let bg = match custom_color {
            Some(c) => {
                let anchor = if light { Color32::WHITE } else { term_bg };
                blend_color(c, anchor, 0.45)
            }
            None if light => blend_color(blend_color(term_bg, Color32::WHITE, 0.65), accent, 0.06),
            None => blend_color(blend_color(panel, fg, 0.14), accent, 0.09),
        };
        let text = ensure_contrast(fg, bg, 5.5);
        let top_accent = Some(ensure_contrast(base_accent, bg, 2.4));
        let side_border = Some(blend_color(base_accent, bg, 0.45));
        TabVisuals {
            bg,
            effective_bg: bg,
            text,
            top_accent,
            side_border,
        }
    } else {
        let (bg, effective_bg) = match custom_color {
            Some(c) => {
                let tinted = blend_color(c, panel, if hovered { 0.80 } else { 0.91 });
                (tinted, tinted)
            }
            None if hovered => {
                let overlay = hover_overlay(panel, 16);
                let target = if light { Color32::BLACK } else { Color32::WHITE };
                let eff = blend_color(panel, target, 16.0 / 255.0);
                (overlay, eff)
            }
            None => (Color32::TRANSPARENT, panel),
        };
        let text = if hovered {
            ensure_contrast(blend_color(fg, effective_bg, 0.25), effective_bg, 4.5)
        } else {
            ensure_contrast(blend_color(fg, effective_bg, 0.64), effective_bg, 3.0)
        };
        TabVisuals {
            bg,
            effective_bg,
            text,
            top_accent: None,
            side_border: None,
        }
    }
}

/// Translucent hover fill that works on both dark and light bars.
fn hover_overlay(bg: Color32, alpha: u8) -> Color32 {
    if relative_luminance(bg) < 0.5 {
        Color32::from_white_alpha(alpha)
    } else {
        Color32::from_black_alpha(alpha)
    }
}

fn is_light_theme(panel: Color32) -> bool {
    relative_luminance(panel) >= 0.5
}

/// Resolve quick tab-switching shortcut (`Cmd+1..9` on macOS, `Alt+1..9` elsewhere).
/// Leaves `Option+1..9` free on macOS so European keyboards can type `|`, `@`, `#`.
fn tab_number_shortcut_index(
    key: Key,
    modifiers: egui::Modifiers,
    is_macos: bool,
) -> Option<usize> {
    let valid_mods = if is_macos {
        modifiers.mac_cmd && !modifiers.ctrl && !modifiers.alt && !modifiers.shift
    } else {
        modifiers.alt && !modifiers.ctrl && !modifiers.shift && !modifiers.mac_cmd
    };
    if !valid_mods {
        return None;
    }
    match key {
        Key::Num1 => Some(0),
        Key::Num2 => Some(1),
        Key::Num3 => Some(2),
        Key::Num4 => Some(3),
        Key::Num5 => Some(4),
        Key::Num6 => Some(5),
        Key::Num7 => Some(6),
        Key::Num8 => Some(7),
        Key::Num9 => Some(8),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::config::{bash_integration, zsh_integration};
    use crate::terminal::Terminal;

    #[test]
    fn cursor_tracks_long_monospace_runs_across_scales() {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let ctx = egui::Context::default();
            ctx.set_fonts(primary_fonts());
            ctx.set_pixels_per_point(scale);
            let _ = ctx.run(Default::default(), |ctx| {
                let painter = ctx.debug_painter();
                for size in [13.0, 14.0, 17.0, 23.0, 24.0] {
                    let layout = |text| painter.layout_no_wrap(
                        text, FontId::monospace(size), Color32::WHITE,
                    );
                    let width = grid_advance(&layout("M".repeat(65)));
                    let line = layout("sudo apt install --allow-downgrades ./glyph-tdeb".repeat(4));
                    let glyphs = &line.rows[0].glyphs;
                    assert_eq!(glyphs.len(), 192);
                    for (col, glyph) in glyphs.iter().enumerate() {
                        let error = glyph.pos.x - glyphs[0].pos.x - col as f32 * width;
                        assert!(error.abs() * ctx.pixels_per_point() <= 1.0,
                            "scale {scale}, size {size}, col {col}, error {error}");
                    }
                }
            });
        }
    }

    #[test]
    fn resize_pane_moves_nearest_matching_divider() {
        let mut root = PaneNode::Split {
            vertical: true,
            ratio: 0.5,
            first: Box::new(PaneNode::Split {
                vertical: false,
                ratio: 0.5,
                first: Box::new(PaneNode::Leaf(0)),
                second: Box::new(PaneNode::Leaf(1)),
            }),
            second: Box::new(PaneNode::Leaf(2)),
        };

        // Arrow up with pane 0 focused: the inner horizontal divider moves up.
        assert!(PaneNode::resize_pane(&mut root, 0, false, false, 0.04));
        let PaneNode::Split { first, ratio, .. } = &root else {
            panic!("root split");
        };
        assert!((*ratio - 0.5).abs() < 1e-6, "outer divider must not move");
        let PaneNode::Split { ratio, .. } = first.as_ref() else {
            panic!("inner split");
        };
        assert!((*ratio - 0.46).abs() < 1e-6);

        // Arrow right with pane 0 focused: only the outer vertical divider matches.
        assert!(PaneNode::resize_pane(&mut root, 0, true, true, 0.04));
        let PaneNode::Split { ratio, .. } = &root else {
            panic!("root split");
        };
        assert!((*ratio - 0.54).abs() < 1e-6);

        // A pane that is not in a split of the requested orientation is a no-op.
        let mut lone = PaneNode::Split {
            vertical: false,
            ratio: 0.5,
            first: Box::new(PaneNode::Leaf(0)),
            second: Box::new(PaneNode::Leaf(1)),
        };
        assert!(!PaneNode::resize_pane(&mut lone, 0, true, true, 0.04));
        let PaneNode::Split { ratio, .. } = &lone else {
            panic!("split");
        };
        assert!((*ratio - 0.5).abs() < 1e-6, "horizontal resize is a no-op");
    }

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
    fn moved_active_index_tracks_the_active_tab() {
        // Moving the active tab itself.
        assert_eq!(moved_active_index(1, 1, 3), 3);
        assert_eq!(moved_active_index(3, 3, 0), 0);
        // Moving a tab from before the active one to after it shifts it left.
        assert_eq!(moved_active_index(2, 0, 3), 1);
        assert_eq!(moved_active_index(3, 0, 3), 2);
        // Moving a tab from after the active one to before it shifts right.
        assert_eq!(moved_active_index(1, 3, 0), 2);
        assert_eq!(moved_active_index(0, 3, 0), 1);
        // Unaffected ranges stay put.
        assert_eq!(moved_active_index(0, 1, 2), 0);
        assert_eq!(moved_active_index(4, 0, 1), 4);
        assert_eq!(moved_active_index(2, 2, 2), 2);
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
    fn short_cwd_name_uses_last_segment() {
        assert_eq!(short_cwd_name("/home/mario/Escritorio/Glyph"), "Glyph");
        assert_eq!(short_cwd_name("/"), "/");
    }

    #[test]
    fn short_cwd_name_windows_path() {
        assert_eq!(short_cwd_name(r"C:\Users\Mario\Desktop"), "Desktop");
    }

    #[test]
    fn new_tab_title_keeps_prefix_until_first_cd() {
        let mut pending = true;
        let mut initial = Some("/tmp/proyectos".to_string());
        let fallback = "Glyph Terminal".to_string();

        assert_eq!(
            resolve_tab_title(
                &mut pending,
                &mut initial,
                Some("/tmp/proyectos".to_string()),
                fallback.clone(),
            ),
            "Nueva Pestaña - proyectos"
        );
        assert!(pending);

        assert_eq!(
            resolve_tab_title(
                &mut pending,
                &mut initial,
                Some("/tmp/proyectos/src".to_string()),
                fallback,
            ),
            "src"
        );
        assert!(!pending);
    }

    #[test]
    fn new_tab_title_without_known_cwd_uses_home_placeholder() {
        let mut pending = true;
        let mut initial = None;
        assert_eq!(
            resolve_tab_title(
                &mut pending,
                &mut initial,
                None,
                "Glyph Terminal".to_string(),
            ),
            "Nueva Pestaña - ~"
        );
        assert!(pending);
        assert!(initial.is_none());
    }

    #[test]
    fn new_tab_title_learns_first_reported_cwd() {
        let mut pending = true;
        let mut initial = None;
        let fallback = "Glyph Terminal".to_string();

        assert_eq!(
            resolve_tab_title(
                &mut pending,
                &mut initial,
                Some("/tmp/glyph".to_string()),
                fallback.clone(),
            ),
            "Nueva Pestaña - glyph"
        );
        assert!(pending);
        assert_eq!(initial.as_deref(), Some("/tmp/glyph"));

        // Reporting the same startup directory is not a `cd`.
        assert_eq!(
            resolve_tab_title(
                &mut pending,
                &mut initial,
                Some("/tmp/glyph".to_string()),
                fallback.clone(),
            ),
            "Nueva Pestaña - glyph"
        );
        assert!(pending);

        assert_eq!(
            resolve_tab_title(
                &mut pending,
                &mut initial,
                Some("/tmp/otro".to_string()),
                fallback,
            ),
            "otro"
        );
        assert!(!pending);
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
    fn copy_event_maps_cmd_c_on_macos_and_ctrl_shift_c_elsewhere() {
        // macOS: Cmd+C is always a copy (plain Ctrl+C never becomes Event::Copy).
        assert!(copy_event_is_copy(true, false, false, false, false));
        assert!(copy_event_is_copy(true, false, false, false, true));
        // Linux/Windows Ctrl+Shift+C copies.
        assert!(copy_event_is_copy(false, false, true, true, false));
        assert!(copy_event_is_copy(false, true, true, true, false));
        // Dedicated Copy key (no Ctrl) copies.
        assert!(copy_event_is_copy(false, false, false, false, false));
        // Plain Ctrl+C sends SIGINT, except Windows with an active selection.
        assert!(!copy_event_is_copy(false, false, true, false, false));
        assert!(!copy_event_is_copy(false, false, true, false, true));
        assert!(!copy_event_is_copy(false, true, true, false, false));
        assert!(copy_event_is_copy(false, true, true, false, true));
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
    fn scroll_delta_accumulates_into_whole_lines() {
        let mut accum = 0.0;
        let px = 20.0;
        // Trackpad-sized deltas must not scroll a full line on every frame.
        for _ in 0..9 {
            assert_eq!(scroll_lines(&mut accum, 2.0, px), 0);
        }
        // 18 points accumulated; the next 2 reach the 20-point line.
        assert_eq!(scroll_lines(&mut accum, 2.0, px), 1);
        // The remainder is kept between calls.
        assert_eq!(scroll_lines(&mut accum, 19.0, px), 0);
        assert_eq!(scroll_lines(&mut accum, 1.0, px), 1);
        // Reversing direction discards the stale remainder.
        assert_eq!(scroll_lines(&mut accum, 10.0, px), 0);
        assert_eq!(scroll_lines(&mut accum, -20.0, px), 1);
    }

    #[test]
    fn option_composed_characters_are_not_meta_forwarded() {
        let alt = egui::Modifiers::ALT;
        let alt_ctrl = egui::Modifiers::ALT | egui::Modifiers::CTRL;
        let alt_cmd = egui::Modifiers::ALT | egui::Modifiers::COMMAND;

        // On macOS, Option+2 types "@" via Event::Text; the Meta sequence
        // must be suppressed or the shell redraws the line and shows "@@".
        assert_eq!(
            option_composes_text(Key::Num2, alt),
            cfg!(target_os = "macos")
        );
        // Ctrl/⌘ combos produce no Text event: keep their key sequences.
        assert!(!option_composes_text(Key::Num2, alt_ctrl));
        assert!(!option_composes_text(Key::Num2, alt_cmd));
        // Special keys keep their Option-modified escape sequences.
        assert!(!option_composes_text(Key::ArrowLeft, alt));
        assert!(!option_composes_text(Key::Enter, alt));
    }

    #[test]
    fn key_forwarding_control_bytes() {
        let none = egui::Modifiers::NONE;
        let ctrl = egui::Modifiers::CTRL;
        let ctrl_shift = egui::Modifiers::CTRL | egui::Modifiers::SHIFT;

        // SIGINT, nano exit (^X), nano page down (^V)
        assert_eq!(key_to_bytes(Key::C, ctrl, false), Some(vec![0x03]));
        assert_eq!(key_to_bytes(Key::X, ctrl, false), Some(vec![0x18]));
        assert_eq!(key_to_bytes(Key::V, ctrl, false), Some(vec![0x16]));
        // Ctrl+Shift+C/V are handled by the app (copy/paste), never forwarded
        assert_eq!(key_to_bytes(Key::C, ctrl_shift, false), None);
        assert_eq!(key_to_bytes(Key::V, ctrl_shift, false), None);
        // enter / backspace
        assert_eq!(key_to_bytes(Key::Enter, none, false), Some(b"\r".to_vec()));
        assert_eq!(key_to_bytes(Key::Backspace, none, false), Some(vec![0x7f]));
    }

    #[test]
    fn key_forwarding_sequences() {
        let none = egui::Modifiers::NONE;
        let ctrl = egui::Modifiers::CTRL;
        let shift = egui::Modifiers::SHIFT;
        let alt = egui::Modifiers::ALT;

        // arrows: plain + application cursor mode
        assert_eq!(
            key_to_bytes(Key::ArrowUp, none, false),
            Some(b"\x1b[A".to_vec())
        );
        assert_eq!(
            key_to_bytes(Key::ArrowUp, none, true),
            Some(b"\x1bOA".to_vec())
        );
        // modifier-parameter sequences (bash word jump, etc.)
        assert_eq!(
            key_to_bytes(Key::ArrowRight, ctrl, false),
            Some(b"\x1b[1;5C".to_vec())
        );
        assert_eq!(
            key_to_bytes(Key::ArrowUp, shift, false),
            Some(b"\x1b[1;2A".to_vec())
        );
        // meta / alt combos (nano M- shortcuts)
        assert_eq!(key_to_bytes(Key::B, alt, false), Some(b"\x1bb".to_vec()));
        assert_eq!(
            key_to_bytes(Key::ArrowLeft, alt, false),
            Some(b"\x1b[1;3D".to_vec())
        );
        // F-keys reach full-screen apps (nano save, mc menus)
        assert_eq!(key_to_bytes(Key::F2, none, false), Some(b"\x1bOQ".to_vec()));
        assert_eq!(
            key_to_bytes(Key::F10, none, false),
            Some(b"\x1b[21~".to_vec())
        );
    }

    #[test]
    fn parse_hex_color_valid_and_invalid() {
        assert_eq!(parse_hex_color("#ff00aa"), Some(Color32::from_rgb(255, 0, 170)));
        assert_eq!(parse_hex_color("00ff00"), Some(Color32::from_rgb(0, 255, 0)));
        assert_eq!(parse_hex_color("#gg0000"), None);
        assert_eq!(parse_hex_color("#123"), None);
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
    fn pending_resources_never_block_or_revive_disabled_history() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut pending = Some(rx);
        assert!(ready(&mut pending).is_none());
        let saved = CommandHistory::load(true, || VecDeque::from(["old".into(), "new".into()]));
        assert!(tx.send(saved).is_ok());
        let saved = ready(&mut pending).unwrap();
        assert!(pending.is_none());
        let mut pane = CommandHistory::load(true, VecDeque::new);
        pane.record("new");
        pane.append_older(&saved);
        assert_eq!(pane.0.unwrap(), VecDeque::from(["new".to_owned(), "old".to_owned()]));
        let mut disabled = CommandHistory::load(false, VecDeque::new);
        disabled.append_older(&saved);
        assert!(disabled.0.is_none());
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
    fn disabled_history_skips_files_and_session_commands() {
        let mut history = CommandHistory::load(false, || panic!("unexpected history read"));
        history.record("echo private");
        assert!(history.0.is_none());
        assert_eq!(history.clone().suggest("echo"), None);
    }

    #[test]
    fn config_roundtrip() {
        let dir = std::env::temp_dir().join(format!("glyph-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("config.conf");
        let cfg = AppConfig {
            font_size: 18.0,
            theme_name: "Nord".to_string(),
            max_scrollback: 9000,
            startup_dir: "/tmp/proyectos".to_string(),
            shell_command: "/usr/bin/fish".to_string(),
            copy_on_select: true,
            rendering: crate::rendering::Mode::Auto,
            command_history: true,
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
            "font_size={}\ntheme_name={}\nmax_scrollback={}\nstartup_dir={}\nshell_command={}\ncopy_on_select={}\ncursor_style={}\nwindow_width={}\nwindow_height={}\nwindow_maximized={}\nwindow_fullscreen={}\nglyph_prompt={}\nprompt_style={}\n",
            cfg.font_size, cfg.theme_name, cfg.max_scrollback, cfg.startup_dir, cfg.shell_command, cfg.copy_on_select, cfg.cursor_style,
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

    #[test]
    fn active_tab_visuals_meet_contrast_and_separation_across_themes() {
        for theme in crate::terminal::Theme::presets() {
            let panel = to_color32(theme.panel);
            let term_bg = to_color32(theme.bg);
            let fg = to_color32(theme.fg);
            let accent = to_color32(theme.accent);

            let active = compute_tab_visuals(true, false, None, panel, term_bg, fg, accent);
            let inactive = compute_tab_visuals(false, false, None, panel, term_bg, fg, accent);

            assert!(
                active.top_accent.is_some(),
                "{}: active uncolored tab should display top accent bar",
                theme.name
            );
            assert!(
                active.side_border.is_some(),
                "{}: active uncolored tab should display side borders",
                theme.name
            );
            assert!(inactive.top_accent.is_none());
            assert!(inactive.side_border.is_none());

            let active_cr = contrast_ratio(active.text, active.effective_bg);
            let inactive_cr = contrast_ratio(inactive.text, inactive.effective_bg);
            assert!(
                active_cr >= 4.5,
                "{}: active tab text contrast too low ({active_cr:.2})",
                theme.name
            );
            assert!(
                inactive_cr >= 3.0,
                "{}: inactive tab text contrast too low ({inactive_cr:.2})",
                theme.name
            );
            assert!(
                active_cr > inactive_cr,
                "{}: active tab text ({active_cr:.2}) should contrast more than inactive ({inactive_cr:.2})",
                theme.name
            );
            assert_ne!(
                active.effective_bg, inactive.effective_bg,
                "{}: active and inactive backgrounds must differ",
                theme.name
            );

            for color in TAB_COLORS {
                let colored_active =
                    compute_tab_visuals(true, false, Some(color), panel, term_bg, fg, accent);
                let colored_inactive =
                    compute_tab_visuals(false, false, Some(color), panel, term_bg, fg, accent);
                let colored_active_cr =
                    contrast_ratio(colored_active.text, colored_active.effective_bg);
                let colored_inactive_cr =
                    contrast_ratio(colored_inactive.text, colored_inactive.effective_bg);
                assert!(
                    colored_active_cr >= 4.5,
                    "{} ({color:?}): active colored tab contrast too low ({colored_active_cr:.2})",
                    theme.name
                );
                assert!(
                    colored_inactive_cr >= 3.0,
                    "{} ({color:?}): inactive colored tab contrast too low ({colored_inactive_cr:.2})",
                    theme.name
                );
                assert!(colored_active.top_accent.is_some());
            }
        }
    }

    #[test]
    fn tab_number_shortcut_respects_platform_and_modifiers() {
        let opt = egui::Modifiers {
            alt: true,
            ..egui::Modifiers::NONE
        };
        let cmd = egui::Modifiers {
            mac_cmd: true,
            command: true,
            ..egui::Modifiers::NONE
        };
        let altgr = egui::Modifiers {
            ctrl: true,
            alt: true,
            ..egui::Modifiers::NONE
        };
        // On macOS, Option+1/2/3 must pass through for |, @, # while Cmd+1/2/3 switches tabs.
        assert_eq!(tab_number_shortcut_index(Key::Num1, opt, true), None);
        assert_eq!(tab_number_shortcut_index(Key::Num2, opt, true), None);
        assert_eq!(tab_number_shortcut_index(Key::Num1, cmd, true), Some(0));
        assert_eq!(tab_number_shortcut_index(Key::Num3, cmd, true), Some(2));

        // On Linux/Windows, Alt+1..9 switches tabs, while AltGr (Ctrl+Alt) or Shift does not.
        assert_eq!(tab_number_shortcut_index(Key::Num2, opt, false), Some(1));
        assert_eq!(tab_number_shortcut_index(Key::Num2, altgr, false), None);
        assert_eq!(
            tab_number_shortcut_index(
                Key::Num2,
                egui::Modifiers {
                    alt: true,
                    shift: true,
                    ..egui::Modifiers::NONE
                },
                false
            ),
            None
        );
    }

    #[test]
    fn path_for_shell_leaves_safe_paths_unquoted() {
        assert_eq!(
            path_for_shell(std::path::Path::new("/home/mario/file.txt")),
            "/home/mario/file.txt"
        );
        assert_eq!(
            path_for_shell(std::path::Path::new("/etc/config.d/app.conf")),
            "/etc/config.d/app.conf"
        );
        assert_eq!(
            path_for_shell(std::path::Path::new("/opt/mi-app/bin/glyph")),
            "/opt/mi-app/bin/glyph"
        );
    }

    #[cfg(not(windows))]
    #[test]
    fn path_for_shell_quotes_paths_the_shell_would_misparse() {
        // Spaces need quoting.
        assert_eq!(
            path_for_shell(std::path::Path::new("/home/mario/mis archivos")),
            "'/home/mario/mis archivos'"
        );
        // Embedded single quotes are escaped the POSIX way ('it'\''s').
        assert_eq!(
            path_for_shell(std::path::Path::new("/home/user's/dir")),
            "'/home/user'\\''s/dir'"
        );
        // Shell metacharacters force quoting too.
        assert_eq!(path_for_shell(std::path::Path::new("/tmp/$HOME")), "'/tmp/$HOME'");
        assert_eq!(path_for_shell(std::path::Path::new("/tmp/a*b")), "'/tmp/a*b'");
    }

    #[cfg(windows)]
    #[test]
    fn path_for_shell_quotes_windows_paths_with_double_quotes() {
        assert_eq!(
            path_for_shell(std::path::Path::new(r"C:\Users\mario\file.txt")),
            r"C:\Users\mario\file.txt"
        );
        assert_eq!(
            path_for_shell(std::path::Path::new(r"C:\Users\mario\mis archivos")),
            "\"C:\\Users\\mario\\mis archivos\""
        );
    }

    #[test]
    fn path_for_shell_rejects_control_characters() {
        assert_eq!(path_for_shell(std::path::Path::new("/tmp/a\nb")), "");
        assert_eq!(path_for_shell(std::path::Path::new("")), "");
    }

    #[test]
    fn format_dropped_paths_joins_multiple_files_with_space() {
        let files = vec![
            egui::DroppedFile {
                path: Some(std::path::PathBuf::from("/tmp/a.txt")),
                ..Default::default()
            },
            egui::DroppedFile {
                path: Some(std::path::PathBuf::from("/tmp/b c.txt")),
                ..Default::default()
            },
            egui::DroppedFile {
                path: None,
                ..Default::default()
            },
        ];
        let joined = if cfg!(windows) {
            "/tmp/a.txt \"/tmp/b c.txt\""
        } else {
            "/tmp/a.txt '/tmp/b c.txt'"
        };
        assert_eq!(format_dropped_paths(&files).as_deref(), Some(joined));
    }

    #[test]
    fn format_dropped_paths_ignores_drops_without_file_path() {
        // In-memory drops (e.g. images dragged from a browser) carry no path.
        let files = vec![egui::DroppedFile::default()];
        assert_eq!(format_dropped_paths(&files), None);
    }

    #[test]
    fn bash_integration_profile_replay_follows_platform_convention() {
        // Linux terminals spawn non-login shells: replaying /etc/profile
        // re-runs distro hooks like Kali's developer MOTD on every terminal.
        // macOS keeps the login replay (Terminal.app convention, path_helper).
        let theme = Theme::dracula();
        let bash = bash_integration(&prompt_colors(&theme), "glyph");
        let user_profiles_chained = bash.contains(".bash_profile") && bash.contains(".bashrc");
        assert!(user_profiles_chained, "user profiles must chain on every OS");
        let replays_etc_profile = bash.contains("source /etc/profile");
        assert_eq!(
            replays_etc_profile,
            !cfg!(target_os = "linux"),
            "/etc/profile replay only on non-Linux"
        );
        assert!(!bash.contains("@LOGIN_PROFILE@"), "token must be expanded");
    }

    #[test]
    fn shell_integrations_mark_prompt_with_osc133() {
        // Triple-click line selection excludes the prompt exactly only
        // if every generated prompt is wrapped in OSC 133 A/B marks.
        let colors = prompt_colors(&Theme::dracula());
        for style in PROMPT_STYLES {
            let zsh = zsh_integration(&colors, style);
            assert!(
                zsh.contains(r"\e]133;A") && zsh.contains(r"\e]133;B"),
                "zsh style {style} missing OSC 133 marks"
            );
            let bash = bash_integration(&colors, style);
            assert!(
                bash.contains(r"\e]133;A") && bash.contains(r"\e]133;B"),
                "bash style {style} missing OSC 133 marks"
            );
        }
    }

    #[test]
    fn find_symbol_fonts_walks_nested_font_dirs() {
        // Regression test: the walk used to stop after a few visited
        // directories, so fonts nested under e.g. `truetype/noto/` were
        // never found and missing glyphs rendered as tofu boxes.
        let root = std::env::temp_dir()
            .join(format!("glyph-font-search-test-{}", std::process::id()));
        let nested = root.join("truetype").join("noto");
        let deep = root.join("a").join("b").join("c");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(nested.join("NotoSansSymbols2-Regular.ttf"), b"").unwrap();
        std::fs::write(deep.join("SymbolsNerdFontMono-Regular.ttf"), b"").unwrap();
        // Nerd Font files whose names carry no "nerd" substring.
        std::fs::write(root.join("MesloLGSNF-Regular.ttf"), b"").unwrap();
        std::fs::write(root.join("PowerlineSymbols.otf"), b"").unwrap();
        std::fs::write(root.join("DroidSansFallbackFull.ttf"), b"").unwrap();
        // The primary monospace font is not a fallback, and colour emoji
        // fonts cannot be rasterised by egui: both must be excluded.
        std::fs::write(root.join("DejaVuSansMono.ttf"), b"").unwrap();
        std::fs::write(root.join("NotoColorEmoji.ttf"), b"").unwrap();

        let found = find_symbol_fonts_in(&[root.clone()]);
        let _ = std::fs::remove_dir_all(&root);

        assert!(
            found.iter().any(|p| p.contains("NotoSansSymbols2")),
            "{found:?}"
        );
        assert!(
            found.iter().any(|p| p.contains("SymbolsNerdFontMono")),
            "{found:?}"
        );
        assert!(
            found.iter().any(|p| p.contains("MesloLGSNF")),
            "{found:?}"
        );
        assert!(
            found.iter().any(|p| p.contains("PowerlineSymbols")),
            "{found:?}"
        );
        assert!(
            found.iter().any(|p| p.contains("DroidSansFallback")),
            "{found:?}"
        );
        assert!(
            !found.iter().any(|p| p.contains("DejaVuSansMono")),
            "{found:?}"
        );
        assert!(
            !found.iter().any(|p| p.contains("Emoji")),
            "{found:?}"
        );
    }

    #[test]
    fn monospace_fallback_covers_tui_spinner_glyphs() {
        // Glyphs TUIs such as OpenCode emit for loading/status states: the
        // "dots" spinner is Braille, alternatives are arcs/quadrants, and
        // newer effects use octants. Plain monospace fonts (DejaVu Sans
        // Mono, Liberation Mono, Noto Sans Mono) have none of the Braille
        // block, so the fallback chain must supply them.
        let definitions = build_font_definitions();
        let mut fonts = eframe::epaint::text::FontsImpl::new(1.0, 1024, definitions);
        let font_id = FontId::monospace(14.0);
        // Braille dots spinner, arcs, quadrants, one U+1FB00 octant.
        let spinners = "⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏◜◝◞◟◴◵◶◷🬀";
        for c in spinners.chars() {
            assert!(
                fonts.font(&font_id).has_glyph(c),
                "missing glyph {c:?} U+{:04X}",
                c as u32
            );
        }
        // Status markers OpenCode uses for pending/running/completed tools.
        for c in ['●', '▪', '■', '•', '✓', '✗'] {
            assert!(
                fonts.font(&font_id).has_glyph(c),
                "missing glyph {c:?} U+{:04X}",
                c as u32
            );
        }
        // Private Use Area icons from Nerd Font-aware TUIs (powerline
        // separators, home/folder/spinner icons): covered by the bundled
        // Symbols Nerd Font Mono even with no system Nerd Font installed.
        for c in ['\u{E0B0}', '\u{E0B2}', '\u{F015}', '\u{F07B}', '\u{F110}'] {
            assert!(
                fonts.font(&font_id).has_glyph(c),
                "missing PUA glyph U+{:04X}",
                c as u32
            );
        }
        // Common emoji (monochrome presentation via the bundled symbol
        // font and egui's default emoji font).
        for c in ['\u{1F600}', '\u{1F389}', '\u{1F525}', '\u{2764}', '\u{2B50}'] {
            assert!(
                fonts.font(&font_id).has_glyph(c),
                "missing emoji glyph {c:?} U+{:04X}",
                c as u32
            );
        }
    }
}
