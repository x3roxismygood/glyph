//! Input handling: keyboard/mouse routing to the PTY, clipboard actions,
//! global shortcuts and desktop file drops.

use super::GlyphApp;
use super::keys::{
    copy_event_is_copy, is_special_key, key_to_bytes, option_composes_text,
    tab_number_shortcut_index,
};
use super::selection::{
    normalize_selection, read_clipboard_text, selected_text, selection_deletion_payload,
};
use crate::i18n::{tr, tr_with, Msg};
use crate::shortcuts::{Action, Binding};
use crate::terminal::MouseMode;
use eframe::egui::{self, Key};

impl GlyphApp {
    /// Record the next key combination pressed while the settings UI is
    /// waiting for one. Escape cancels recording.
    pub(super) fn capture_shortcut(&mut self, ctx: &egui::Context) {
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
                self.shortcut_error = Some(tr(Msg::ShortcutNeedsModifier).to_string());
                continue;
            }
            match self.shortcuts.try_set(action, binding) {
                Ok(()) => {
                    self.rebinding_shortcut = None;
                    self.shortcut_error = None;
                    self.save_settings();
                    self.set_status(tr_with(Msg::ShortcutUpdated, &[action.label()]));
                }
                Err(other) => {
                    self.shortcut_error =
                        Some(tr_with(Msg::ShortcutInUse, &[other.label()]));
                }
            }
        }
    }
    pub(super) fn handle_escapes(&mut self, ctx: &egui::Context) {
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
    pub(super) fn handle_global_shortcuts(&mut self, ctx: &egui::Context) {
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
    pub(super) fn handle_macos_menu(&mut self, ctx: &egui::Context) {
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
    pub(super) fn is_app_shortcut(&self, key: Key, m: egui::Modifiers) -> bool {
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
    pub(super) fn pane_has_selection(&self) -> bool {
        let pane = self.active_pane();
        matches!((pane.sel_start, pane.sel_end), (Some(s), Some(e)) if s != e)
    }

    /// Copy the active pane's selection to the system clipboard. With no
    /// selection the clipboard is left untouched (and the status bar says so)
    /// instead of dumping the whole scrollback, so a later paste can never
    /// surface unrelated text.
    pub(super) fn copy_selection_to_clipboard(&mut self, ctx: &egui::Context) -> bool {
        let text = {
            let pane = self.active_pane();
            match (pane.sel_start, pane.sel_end) {
                (Some(s), Some(e)) if s != e => selected_text(&pane.term, s, e),
                _ => String::new(),
            }
        };
        if text.trim().is_empty() {
            self.set_status(tr(Msg::NothingToCopy).to_string());
            return false;
        }
        crate::app::selection::copy_text(ctx, text);
        self.set_status(tr(Msg::Copied).to_string());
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
    pub(super) fn delete_active_selection(&mut self) -> bool {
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

    pub(super) fn send_text(&mut self, text: &str) {
        let pane_id = self.tabs[self.active].active_pane_id;
        self.send_text_to_pane(pane_id, text);
    }

    /// Write text into a specific pane's PTY (same semantics as `send_text`).
    pub(super) fn send_text_to_pane(&mut self, pane_id: usize, text: &str) {
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        if let Some(pane) = tab.pane_mut(pane_id) {
            let _ = pane.write_input(text);
        }
    }

    /// Drag & drop of files from the desktop/file manager: type the dropped
    /// paths into the pane under the cursor (or the focused pane), quoted so
    /// the shell parses them as single arguments (like iTerm2/Windows
    /// Terminal). Dropping is owned by the app, never forwarded as keystrokes.
    pub(super) fn handle_file_drop(&mut self, ctx: &egui::Context) {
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
            self.set_status(tr(Msg::DropNotAFile));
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
            tr(Msg::PathInserted).to_string()
        } else {
            tr_with(Msg::PathsInserted, &[&count.to_string()])
        });
    }

    pub(super) fn handle_input(&mut self, ctx: &egui::Context) {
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
                        let full_accept =
                            !modifiers.ctrl && (key == Key::Tab || key == Key::ArrowRight);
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
                self.set_status(tr(Msg::ClipboardReadFailed).to_string());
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
}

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

#[cfg(test)]
mod tests {
    use super::*;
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
}
