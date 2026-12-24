//! Tab and pane lifecycle on `GlyphApp`: create, close, split, focus,
//! resize, reorder and theme application.

use super::shell_integration::ensure_shell_integration;
use super::panes::{moved_active_index, Pane, PaneNode, Tab};
use super::style::setup_style;
use super::titles::resolve_tab_title;
use crate::i18n::{tr, tr_with, Msg};
use crate::pty::PtyHandle;
use crate::shortcuts::Action;
use crate::terminal::Theme;
use eframe::egui;

use super::GlyphApp;

impl GlyphApp {
    pub(super) fn split_active_pane(&mut self, vertical: bool) {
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
                self.set_status(tr(if vertical { Msg::PaneSplitCols } else { Msg::PaneSplitRows }).to_string());
            }
            Err(e) => self.set_status(tr_with(Msg::SplitFailed, &[&e.to_string()])),
        }
    }
    pub(super) fn close_active_pane(&mut self) {
        if self.tabs[self.active].panes.len() <= 1 {
            self.close_tab();
            return;
        }
        let id = self.tabs[self.active].active_pane_id;
        self.tabs[self.active].remove_pane(id);
        self.set_status(tr(Msg::PaneClosed).to_string());
    }
    /// Move keyboard focus to the nearest pane in the given direction
    /// (Shift+arrows by default). Uses the pane rectangles from the last
    /// rendered frame so nested split layouts behave spatially.
    pub(super) fn focus_pane(&mut self, action: Action, ctx: &egui::Context) {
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
    pub(super) fn resize_active_pane(&mut self, action: Action, ctx: &egui::Context) {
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
    pub(super) fn new_tab(&mut self) {
        let cols = self.active_pane().last_cols.max(20);
        let rows = self.active_pane().last_rows.max(8);
        let shell = if self.shell_command.trim().is_empty() {
            None
        } else {
            Some(self.shell_command.trim().to_string())
        };
        let cwd = tab_directory(&self.startup_dir, self.inherit_tab_directory, || {
            let pane = self.active_pane();
            // Resolve at the time of the shortcut, before the tab title cache refreshes.
            if cfg!(windows) { pane.term.cwd() } else { pane.pty.cwd() }
        });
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
                self.set_status(tr_with(Msg::NewTabCreated, &[&(index + 1).to_string()]));
            }
            Err(e) => self.set_status(tr_with(Msg::NewTabFailed, &[&e.to_string()])),
        }
    }
    pub(super) fn refresh_tab_titles(&mut self) {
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
    pub(super) fn move_tab(&mut self, from: usize, to: usize) {
        if from == to || from >= self.tabs.len() || to >= self.tabs.len() {
            return;
        }
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active = moved_active_index(self.active, from, to);
    }
    pub(super) fn close_tab(&mut self) {
        if self.tabs.len() == 1 {
            // Closing the last tab closes the window (handled in update).
            self.exit_requested = true;
            return;
        }
        self.tabs.remove(self.active);
        if self.active >= self.tabs.len() {
            self.active = self.tabs.len() - 1;
        }
        self.set_status(tr(Msg::TabClosed).to_string());
    }
    pub(super) fn apply_theme(&mut self, theme: Theme, ctx: &egui::Context) {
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
        self.set_status(tr_with(Msg::ThemeApplied, &[&theme.name]));
        self.save_settings();
    }
    /// Open the unified tab-edit modal (name + color) for `tab_index`.
    /// The modal operates on `self.active`, so activate the tab first;
    /// this also covers the context-menu/double-click case on an inactive
    /// tab. Seeds the name text (preselected on first frame via
    /// `rename_select_all`) and the pending color from the tab's current
    /// color so Cancel/backdrop/Escape can discard both edits.
    pub(super) fn open_tab_edit_modal(&mut self, tab_index: usize) {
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

}

fn tab_directory(startup: &str, inherit: bool, current: impl FnOnce() -> Option<String>) -> Option<String> {
    let startup = startup.trim();
    // Preserve the existing Windows fallback when no startup path is set.
    if inherit || (cfg!(windows) && startup.is_empty()) {
        if let Some(dir) = current().filter(|dir| {
            let path = std::path::Path::new(dir);
            path.is_absolute() && path.is_dir()
        }) {
            return Some(dir);
        }
    }
    (!startup.is_empty()).then(|| startup.to_owned())
}

#[test]
fn active_directory_takes_precedence_only_when_requested() {
    let dir = std::env::current_dir().unwrap().to_string_lossy().into_owned();
    assert_eq!(tab_directory("fallback", true, || Some(dir.clone())), Some(dir));
    assert_eq!(tab_directory("fallback", false, || panic!("unexpected lookup")), Some("fallback".into()));
    assert_eq!(tab_directory("fallback", true, || None), Some("fallback".into()));
    assert_eq!(tab_directory("", true, || Some("missing".into())), None);
}
