//! Pane and tab model: PTY-backed panes, the split-tree layout and tab state.
//!
//! Split out of the old monolithic `app` module; `GlyphApp` (see `super`)
//! owns the tabs and drives this model from its frame handlers.

use super::history::{is_sensitive_command, load_shell_history};
use super::selection::accept_word_prefix;
use crate::pty::PtyHandle;
use crate::terminal::{Terminal, Theme};
use eframe::egui::{self, Color32};
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CellPos {
    pub(super) row: usize,
    pub(super) col: usize,
}

impl CellPos {
    // Mouse events are viewport-relative. Store both endpoints in buffer space.
    pub(super) fn in_buffer(self, term: &Terminal) -> Self {
        Self { row: term.viewport_top() + self.row, ..self }
    }
}

#[derive(Default)]
pub(super) struct PaneOut {
    pub(super) focus: bool,
    pub(super) copy_text: Option<String>,
    pub(super) status: Option<String>,
    pub(super) close: bool,
}

/// A single terminal pane (its own PTY + state) inside a tab.
pub(super) struct Pane {
    pub(super) id: usize,
    pub(super) term: Terminal,
    pub(super) pty: PtyHandle,
    pub(super) line: String,
    pub(super) history: VecDeque<String>,
    pub(super) suggestion: Option<String>,
    pub(super) sel_start: Option<CellPos>,
    pub(super) sel_end: Option<CellPos>,
    pub(super) sensitive_input: bool,
    pub(super) last_mouse_cell: Option<(usize, usize)>,
    pub(super) last_cols: usize,
    pub(super) last_rows: usize,
    /// Fractional scroll distance (in points) not yet turned into lines.
    pub(super) scroll_accum: f32,
    /// Animated cursor position (in cell coordinates) for smooth movement.
    pub(super) cursor_anim_col: f32,
    pub(super) cursor_anim_row: f32,
    pub(super) cursor_anim_initialized: bool,
    /// Next cursor move should glide even if it is a single step. Set
    /// when the user types/pastes (text echo advancing the cursor feels
    /// best animated), and kept set if a navigation key arrives while a
    /// glide is already running so the movement isn't frozen mid-flight.
    /// Cleared once the animated cursor settles exactly on its target;
    /// plain navigation from a resting cursor snaps onto the character
    /// instead of trailing between letters.
    pub(super) cursor_smooth_next: bool,
    /// After ↑/↓ history navigation (forwarded to the shell), resync the
    /// local `line` mirror from the terminal screen on the next render,
    /// once the shell has redrawn the recalled command.
    pub(super) sync_line_from_screen: bool,
    /// Cached PTY-level working directory and when it was last resolved.
    /// Resolving spawns a subprocess (lsof on macOS), so refresh_tab_titles
    /// throttles it instead of calling it every frame.
    pub(super) cwd_cache: Option<String>,
    pub(super) cwd_checked_at: std::time::Instant,
}

/// Binary layout tree of panes inside a tab (split panes).
pub(super) enum PaneNode {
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
    pub(super) fn split_leaf(node: &mut PaneNode, id: usize, new_id: usize, vertical: bool) -> bool {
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

    pub(super) fn prune(node: PaneNode, id: usize) -> Option<PaneNode> {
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

    pub(super) fn contains(node: &PaneNode, id: usize) -> bool {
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
    pub(super) fn resize_pane(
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

pub(super) struct Tab {
    /// Stable identity across reorders (for per-tab animation state).
    pub(super) id: u64,
    pub(super) panes: Vec<Pane>,
    pub(super) root: PaneNode,
    pub(super) active_pane_id: usize,
    pub(super) next_pane_id: usize,
    pub(super) title: String,
    pub(super) custom_title: Option<String>,
    pub(super) color: Option<Color32>,
    /// A freshly opened tab keeps the "Nueva Pestaña - <cwd>" title until
    /// its shell changes directory for the first time.
    pub(super) new_tab_title_pending: bool,
    /// Directory the tab started in, used to detect that first `cd`.
    pub(super) initial_cwd: Option<String>,
}

impl Pane {
    /// Whether the drawn cursor is still gliding toward the terminal's real
    /// cursor cell. Navigation keys use this to preserve an in-flight glide
    /// instead of cutting it short (and leaving the bar between letters).
    pub(super) fn cursor_glide_in_flight(&self) -> bool {
        self.cursor_anim_initialized
            && ((self.cursor_anim_col - self.term.cursor.col as f32).abs() > 0.02
                || (self.cursor_anim_row - self.term.cursor.row as f32).abs() > 0.02)
    }

    pub(super) fn new_with_history(
        id: usize,
        pty: PtyHandle,
        cols: usize,
        rows: usize,
        theme: &Theme,
        history: VecDeque<String>,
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
    pub(super) fn push_input(&mut self, text: &str) {
        if self.sensitive_input {
            // Never store passwords / sensitive input
            self.sensitive_input = false;
            return;
        }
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
        self.history.retain(|h| h != &trimmed);
        self.history.push_front(trimmed);
        while self.history.len() > 2000 {
            self.history.pop_back();
        }
    }

    /// Send text to this pane's shell: returns the view to the live prompt
    /// and wraps multi-line pastes in bracketed-paste markers when the
    /// application requested them (?2004). One implementation for every
    /// write path (keyboard, paste, file drops) so the semantics never
    /// drift apart.
    pub(super) fn write_input(&mut self, text: &str) -> anyhow::Result<()> {
        self.term.scroll_view_to_bottom();
        if self.term.bracketed_paste && text.contains('\n') {
            let mut buf = Vec::new();
            buf.extend_from_slice(b"\x1b[200~");
            buf.extend_from_slice(text.as_bytes());
            buf.extend_from_slice(b"\x1b[201~");
            self.pty.write(&buf)
        } else {
            self.pty.write(text.as_bytes())
        }
    }

    /// The text accepting the current ghost suggestion would insert:
    /// the whole suffix, or (with `word`) only its first word plus the
    /// following space — like fish's Ctrl+→. `None` when there is no
    /// suggestion, the input is sensitive, or the cursor is not at the
    /// end of the input line (accepting mid-line would insert at the
    /// wrong place; the arrow then just moves the cursor).
    pub(super) fn accepted_suggestion(&self, word: bool) -> Option<String> {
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

    pub(super) fn update_suggestion(&mut self) {
        if self.sensitive_input || self.term.alt_screen.is_some() {
            self.suggestion = None;
            return;
        }
        let prefix = self.line.trim_start();
        if prefix.is_empty() {
            self.suggestion = None;
            return;
        }
        // Suggest from shell history (preloaded from HISTFILE/shell history files)
        // plus commands executed in this pane. Matching is case-sensitive and
        // prefix-based over the full command line, so multi-word commands
        // (e.g. "ssh host -p 2222") can be suggested too.
        self.suggestion = self
            .history
            .iter()
            .find(|h| h.starts_with(prefix) && h.len() > prefix.len())
            .map(|h| h[prefix.len()..].to_string());
    }
}

impl Tab {
    pub(super) fn new(pty: PtyHandle, cols: usize, rows: usize, theme: &Theme, index: usize, id: u64) -> Self {
        Self::new_with_history(pty, cols, rows, theme, index, id, load_shell_history())
    }

    pub(super) fn new_with_history(
        pty: PtyHandle,
        cols: usize,
        rows: usize,
        theme: &Theme,
        index: usize,
        id: u64,
        history: VecDeque<String>,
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

    pub(super) fn active_pane(&self) -> &Pane {
        let id = self.active_pane_id;
        self.panes.iter().find(|p| p.id == id).unwrap_or(&self.panes[0])
    }

    pub(super) fn active_pane_mut(&mut self) -> &mut Pane {
        let id = self.active_pane_id;
        let idx = self.panes.iter().position(|p| p.id == id).unwrap_or(0);
        &mut self.panes[idx]
    }

    pub(super) fn pane_mut(&mut self, id: usize) -> Option<&mut Pane> {
        self.panes.iter_mut().find(|p| p.id == id)
    }

    pub(super) fn remove_pane(&mut self, id: usize) {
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

    pub(super) fn display_title(&self) -> String {
        self.custom_title
            .clone()
            .unwrap_or_else(|| self.title.clone())
    }
}
#[allow(clippy::too_many_arguments)]
pub(super) fn layout_interact(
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
/// Where the active-tab index lands after the tab at `from` is moved to
/// final index `to` (Vec remove+insert semantics).
pub(super) fn moved_active_index(active: usize, from: usize, to: usize) -> usize {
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

#[cfg(test)]
mod tests {
    use super::*;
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
}
