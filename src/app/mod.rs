//! GlyphApp: application state, frame orchestration and persistence.
//!
//! The old monolithic module was split for readability: `panes` holds the
//! pane/tab model, `tabs` the lifecycle actions, `input` the keyboard, mouse,
//! clipboard and shortcut handling, `ui` the frame rendering and
//! `modals`/`settings_ui` the dialogs. Support modules: `config`
//! (persistence), `fonts`, `history`, `keys`, `selection`, `settings`
//! (dialog widgets), `style`, `tabbar` and `titles`.

mod config;
mod fonts;
mod history;
mod input;
mod keys;
mod modals;
mod mouse;
mod panes;
mod selection;
mod settings;
mod shell_integration;
mod settings_ui;
mod style;
mod tabbar;
mod tabs;
mod titles;
mod ui;
mod urls;


pub(crate) use shell_integration::shell_integration;
#[cfg(windows)]
pub(crate) use shell_integration::ensure_powershell_cwd_integration;
#[cfg(windows)]
pub(crate) use shell_integration::powershell_cwd_command;

use crate::i18n::{language, set_language, tr, tr_with, Language, Msg};
use crate::pty::PtyHandle;
use crate::shortcuts::{Action, Shortcuts};
use crate::terminal::Theme;
use config::{load_config, save_config, AppConfig};
use settings::SettingsTab;
use eframe::egui::{self, Color32, RichText};
use fonts::{setup_fonts, build_font_definitions};
use eframe::egui::FontDefinitions;
use std::collections::VecDeque;
use history::{looks_like_password_prompt, CommandHistory};
use panes::{Pane, Tab};
use std::collections::HashMap;
use style::{setup_style, TEXT};
use titles::resolve_tab_title;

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
    language: Language,
    startup_dir: String,
    inherit_tab_directory: bool,
    startup_dir_edit: String,
    shell_command: String,
    shell_command_edit: String,
    pending_history: Option<std::sync::mpsc::Receiver<VecDeque<String>>>,
    pending_fonts: Option<std::sync::mpsc::Receiver<FontDefinitions>>,
    first_frame: bool,
    copy_on_select: bool,
    shell_history: CommandHistory,
    rendering: crate::rendering::Mode,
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
    history: Option<std::sync::mpsc::Receiver<VecDeque<String>>>,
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
        set_language(Language::from_id(&config.language));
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

fn history_worker() -> std::sync::mpsc::Receiver<VecDeque<String>> {
    background("glyph-history", || {
        let history = history::load_shell_history();
        crate::timing("history ready");
        history
    })
}

fn append_older(entries: &mut VecDeque<String>, saved: &VecDeque<String>) {
    let recent: std::collections::HashSet<_> = entries.iter().cloned().collect();
    let remaining = 2000usize.saturating_sub(entries.len());
    entries.extend(saved.iter().filter(|cmd| !recent.contains(*cmd)).take(remaining).cloned());
}

impl GlyphApp {
    fn poll_startup(&mut self, ctx: &egui::Context) {
        if let Some(history) = ready(&mut self.pending_history) {
            for tab in &mut self.tabs {
                for pane in &mut tab.panes {
                    if let Some(entries) = &mut pane.history.0 {
                        append_older(entries, &history);
                    }
                    pane.update_suggestion();
                }
            }
            self.shell_history = CommandHistory(Some(history));
        }
        if let Some(fonts) = ready(&mut self.pending_fonts) {
            ctx.set_fonts(fonts);
            // Only fallback fonts change. The primary monospace metrics stay the same.
            ctx.request_repaint();
        }
        if self.pending_fonts.is_some() || self.pending_history.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(32));
        }
    }

    pub(crate) fn new(cc: &eframe::CreationContext<'_>, mut startup: Startup, pty: PtyHandle, cols: usize, rows: usize) -> Self {
        let cfg = startup.config;
        let fonts = ready(&mut startup.fonts);
        let shell_history = CommandHistory::load(cfg.command_history, || ready(&mut startup.history).unwrap_or_default());
        let themes = Theme::presets();
        let theme = themes.iter().find(|t| t.name == cfg.theme_name).cloned().unwrap_or_else(Theme::dracula);
        if let Some(fonts) = fonts {
            cc.egui_ctx.set_fonts(fonts);
        } else {
            setup_fonts(&cc.egui_ctx);
        }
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
            language: Language::from_id(&cfg.language),
            startup_dir: cfg.startup_dir.clone(),
            inherit_tab_directory: cfg.inherit_tab_directory,
            startup_dir_edit: cfg.startup_dir.clone(),
            shell_command: cfg.shell_command.clone(),
            shell_command_edit: cfg.shell_command.clone(),
            pending_history: startup.history,
            pending_fonts: startup.fonts,
            first_frame: true,
            copy_on_select: cfg.copy_on_select,
            shell_history,
            rendering: cfg.rendering,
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

    /// Switch the UI language: update the global table, persist the choice
    /// and rebuild the native macOS menu (it is built once from snapshots).
    fn apply_language(&mut self, lang: Language, ctx: &egui::Context) {
        if language() == lang {
            return;
        }
        set_language(lang);
        self.language = lang;
        // Cached tab titles ("Nueva Pestaña - …") must re-translate now,
        // not on the next shell output burst.
        self.refresh_tab_titles();
        self.save_settings();
        #[cfg(target_os = "macos")]
        crate::macos_window::install_menu(ctx);
        self.set_status(tr_with(Msg::LanguageChangedTo, &[lang.label()]));
        ctx.request_repaint();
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
            language: self.language.id().to_string(),
            font_size: self.font_size,
            theme_name: self.theme.name.clone(),
            max_scrollback: self.active_pane().term.max_scrollback,
            startup_dir: self.startup_dir.clone(),
            inherit_tab_directory: self.inherit_tab_directory,
            shell_command: self.shell_command.clone(),
            copy_on_select: self.copy_on_select,
            command_history: self.shell_history.0.is_some(),
            rendering: self.rendering,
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

    fn save_settings(&self) {
        save_config(&AppConfig {
            language: self.language.id().to_string(),
            font_size: self.font_size,
            theme_name: self.theme.name.clone(),
            max_scrollback: self.active_pane().term.max_scrollback,
            startup_dir: self.startup_dir.clone(),
            inherit_tab_directory: self.inherit_tab_directory,
            shell_command: self.shell_command.clone(),
            copy_on_select: self.copy_on_select,
            command_history: self.shell_history.0.is_some(),
            rendering: self.rendering,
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
            self.set_status(tr(Msg::PaneProcessExited).to_string());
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
            if self.dock_icon_frames.is_multiple_of(60) {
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


#[test]
fn pending_history_preserves_recent_commands() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut pending = Some(rx);
    assert!(ready(&mut pending).is_none());
    tx.send(VecDeque::from(["old".to_owned(), "new".to_owned()])).unwrap();
    let saved = ready(&mut pending).unwrap();
    assert!(pending.is_none());
    let mut recent = VecDeque::from(["new".to_owned()]);
    append_older(&mut recent, &saved);
    assert_eq!(recent, VecDeque::from(["new".to_owned(), "old".to_owned()]));
}
