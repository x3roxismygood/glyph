//! Pane rendering: the terminal grid (cells, selection, cursor, ghost
//! suggestion), app mouse reporting and the context menu.

use crate::app::keys::scroll_lines;
use crate::app::panes::{CellPos, Pane, PaneOut};
use crate::app::mouse::encode_mouse_event;
use crate::app::selection::{
    ghost_overlaps_text, input_line_text, line_content_range, normalize_selection, pos_to_cell,
    prompt_content_start, read_clipboard_text, selected_text, word_range_at,
};
use crate::i18n::{tr, tr_with, Msg};
use crate::app::style::{to_color32, SUGGESTION};
use crate::app::urls::{open_external_url, url_at_cell};
use crate::app::GlyphApp;
use crate::terminal::{Cell, MouseMode};
use eframe::egui::{self, Color32, FontId, Stroke};

impl GlyphApp {
    // One parameter per pane render input; grouping them would shift the
    // verbosity to every call site.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::app) fn render_pane(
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
                    if let Some(url) = url_at_cell(&pane.term, cell.row, cell.col)
                    {
                        open_external_url(&url);
                        out.status = Some(tr_with(Msg::OpeningUrl, &[&url]));
                    }
                }
            }
            out.focus = true;
        }

        let bg = to_color32(theme.bg);

        handle_pane_wheel(
            ui,
            pane,
            &pane_resp,
            ctrl,
            scroll_delta,
            origin,
            cell_w,
            cell_h,
            cols,
            rows,
        );

        handle_pane_mouse(
            ui,
            pane,
            &pane_resp,
            rect,
            origin,
            cell_w,
            cell_h,
            cols,
            rows,
            copy_on_select,
            &mut out,
        );

        resync_line_mirror(pane);

        // Selection highlight range: the exact selection, normalized so the
        // highlight always matches the copied text cell-for-cell (no easing
        // — an animated highlight floated mid-word after double-click and
        // never looked delimited).
        let sel_display: Option<((f32, f32), (f32, f32))> =
            match (pane.sel_start, pane.sel_end) {
                (Some(ss), Some(se)) => {
                    let (s, e) = normalize_selection(ss, se);
                    Some((
                        (s.row as f32, s.col as f32),
                        (e.row as f32, e.col as f32),
                    ))
                }
                _ => None,
            };

        // Paint rows
        let lines = pane.term.visible_lines_ref();
        for (row_idx, (line_opt, is_cursor_line)) in lines.iter().enumerate() {
            let empty_row: Vec<Cell> = Vec::new();
            let line: &[Cell] = line_opt.map(|l| l).unwrap_or(&empty_row);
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
            if let Some(((ds_row, ds_col), (de_row, de_col))) = sel_display {
                let r0 = ds_row.floor();
                let r1 = de_row.floor();
                let row_f = row_idx as f32;
                if row_f >= r0 && row_f <= r1 {
                    let start_col = if row_f == r0 { ds_col.max(0.0) } else { 0.0 };
                    let end_col = if row_f == r1 {
                        de_col.min(cols.saturating_sub(1) as f32)
                    } else {
                        cols.saturating_sub(1) as f32
                    };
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
                let fmt = egui::TextFormat {
                    font_id: font_id.clone(),
                    color,
                    italics: cell.italic,
                    underline: if cell.underline {
                        Stroke::new(1.0_f32, color)
                    } else {
                        Stroke::NONE
                    },
                    ..Default::default()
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
            let display = pane.term.display_cursor();
            if *is_cursor_line
                && is_active
                && display.visible
                && pane.term.scroll_offset == 0
                && !overlays_open
            {
                // Paint the cursor that matches the displayed cells (the
                // snapshot cursor while a ?2026 snapshot is on screen).
                // Using the live parser cursor here put the bar mid-text
                // while TUIs over SSH redrew their screen.
                let cursor_col =
                    display.col.min(cols.saturating_sub(1));
                let target_col = cursor_col as f32;
                let target_row = display.row as f32;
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
                    // Long jumps (SSH echo bursts, TUI redraws that
                    // reposition the cursor across the screen) must not
                    // sweep the bar across the text: large moves snap, only
                    // the short single-cell steps of normal typing glide.
                    let jump_cells = (target_col - pane.cursor_anim_col).abs()
                        + (target_row - pane.cursor_anim_row).abs() * 2.0;
                    if jump_cells > 4.0 {
                        pane.cursor_anim_col = target_col;
                        pane.cursor_anim_row = target_row;
                        pane.cursor_smooth_next = false;
                    } else {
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

        let mouse_reporting = pane.term.mouse_mode != MouseMode::None;
        pane_context_menu(&pane_resp, pane, multiple_panes, mouse_reporting, &mut out);

        out
    }
}

/// Rueda del ratón sobre un panel: informes de ratón de la app >
/// alternate scroll > scrollback local.
#[allow(clippy::too_many_arguments)]
fn handle_pane_wheel(
    ui: &egui::Ui,
    pane: &mut Pane,
    pane_resp: &egui::Response,
    ctrl: bool,
    scroll_delta: f32,
    origin: egui::Pos2,
    cell_w: f32,
    cell_h: f32,
    cols: usize,
    rows: usize,
) {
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
                    encode_mouse_event(mode, enc, button, col, row, true, false, mods)
                {
                    let _ = pane.pty.write(&b);
                }
                if let Some(b) =
                    encode_mouse_event(mode, enc, button, col, row, false, false, mods)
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
            pane.sel_start = None;
            pane.sel_end = None;
        } else {
            pane.term.scroll_view_down(lines);
            pane.sel_start = None;
            pane.sel_end = None;
        }
    }
}

/// Ratón sobre un panel: si la app consume el ratón (TUI) reenvía
/// pulsaciones y movimiento al PTY; si no, gestiona la selección local
/// (doble clic palabra, triple clic línea sin prompt, arrastre con
/// autoscroll) y la copia al seleccionar.
#[allow(clippy::too_many_arguments)]
fn handle_pane_mouse(
    ui: &egui::Ui,
    pane: &mut Pane,
    pane_resp: &egui::Response,
    rect: egui::Rect,
    origin: egui::Pos2,
    cell_w: f32,
    cell_h: f32,
    cols: usize,
    rows: usize,
    copy_on_select: bool,
    out: &mut PaneOut,
) {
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
                        if let Some(b) = encode_mouse_event(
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
                        if let Some(b) = encode_mouse_event(
                            mode, enc, button, cell.col, cell.row, true, false, mods,
                        ) {
                            let _ = pane.pty.write(&b);
                        }
                    }
                    if released {
                        if let Some(b) = encode_mouse_event(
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
                        line_content_range(line)
                    } else {
                        word_range_at(line, cell.col)
                    };
                    if start != end || (start < line.len() && line[start].c != ' ') {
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
            if let Some(pos) = pane_resp.interact_pointer_pos() {
                let cell = pos_to_cell(pos, origin, cell_w, cell_h, cols, rows);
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
                    let mut scroll_delta_rows: isize = 0;
                    let can_scroll = pane.term.alt_screen.is_none();
                    if can_scroll && pos.y < top_edge && pane.term.scroll_offset < pane.term.scrollback.len() {
                        let dist = (top_edge - pos.y).max(0.0);
                        let lines = ((dist / cell_h).ceil() as usize).clamp(1, 5);
                        let before = pane.term.scroll_offset;
                        pane.term.scroll_view_up(lines);
                        scroll_delta_rows = (pane.term.scroll_offset - before) as isize;
                    } else if can_scroll && pos.y > bottom_edge && pane.term.scroll_offset > 0 {
                        let dist = (pos.y - bottom_edge).max(0.0);
                        let lines = ((dist / cell_h).ceil() as usize).clamp(1, 5);
                        let before = pane.term.scroll_offset;
                        pane.term.scroll_view_down(lines);
                        scroll_delta_rows = pane.term.scroll_offset as isize - before as isize;
                    }

                    // Selection coordinates are in visible-grid rows. When the view
                    // scrolls, anchor the start to the same content by shifting it too.
                    if scroll_delta_rows != 0 {
                        if let Some(start) = pane.sel_start {
                            let r = start.row as isize + scroll_delta_rows;
                            let r = r.clamp(0, rows.saturating_sub(1) as isize) as usize;
                            pane.sel_start = Some(CellPos { row: r, col: start.col });
                        }
                    }

                    let clamped_y = pos.y.clamp(origin.y, bottom_edge - 0.001);
                    let clamped_pos = egui::pos2(pos.x, clamped_y);
                    let cell = pos_to_cell(clamped_pos, origin, cell_w, cell_h, cols, rows);
                    pane.sel_end = Some(cell);

                    if outside_vertically {
                        // Keep repainting while the pointer is held outside the grid
                        // so scrolling continues even without pointer movement.
                        ui.ctx().request_repaint();
                    }
                }
            }
        }
        if pane_resp.drag_stopped() {
            let has_sel = match (pane.sel_start, pane.sel_end) {
                (Some(s), Some(e)) if s != e => {
                    !selected_text(&pane.term, s, e).trim().is_empty()
                }
                _ => false,
            };
            if !has_sel {
                pane.sel_start = None;
                pane.sel_end = None;
            } else if copy_on_select {
                let text = match (pane.sel_start, pane.sel_end) {
                    (Some(s), Some(e)) if s != e => selected_text(&pane.term, s, e),
                    _ => String::new(),
                };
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
}

/// Resincroniza el espejo local de la línea de entrada desde la pantalla:
/// tras ↑/↓ el shell redibujó la línea recordada, y las ediciones que el
/// espejo no ve (Ctrl-W/U/K, Tab del shell, ediciones a mitad de línea) lo
/// desalineaban. Solo con prompt detectado (o línea en blanco) para no
/// confundir salida de programas con entrada.
fn resync_line_mirror(pane: &mut Pane) {
    // After ↑/↓ history navigation, the shell has redrawn the
    // recalled line: resync the local mirror from the screen (and
    // refresh the ghost suggestion from the synced text).
    if pane.sync_line_from_screen && pane.term.alt_screen.is_none() {
        pane.sync_line_from_screen = false;
        let cursor_row = pane.term.cursor.row;
        pane.line = input_line_text(&pane.term, cursor_row);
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
                    prompt_content_start(row_line, end).is_some()
                }
                None => true,
            }
        };
        if prompt_detected {
            pane.line = input_line_text(&pane.term, term_row);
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
}

/// Menú contextual del panel (solo cuando la app no consume el ratón).
fn pane_context_menu(
    pane_resp: &egui::Response,
    pane: &mut Pane,
    multiple_panes: bool,
    mouse_reporting: bool,
    out: &mut PaneOut,
) {
    // Context menu (only when the app isn't consuming the mouse)
    if !mouse_reporting {
        let mut ctx_copy = false;
        let mut ctx_paste = false;
        let mut ctx_select_all = false;
        let mut ctx_clear_selection = false;
        let mut ctx_clear_terminal = false;
        pane_resp.context_menu(|ui| {
            ui.set_min_width(180.0);
            if multiple_panes && ui.button(tr(Msg::MenuClosePane)).clicked() {
                out.close = true;
                ui.close_menu();
            }
            if multiple_panes {
                ui.separator();
            }
            if ui.button(tr(Msg::MenuCopy)).clicked() {
                ctx_copy = true;
                ui.close_menu();
            }
            if ui.button(tr(Msg::MenuPaste)).clicked() {
                ctx_paste = true;
                ui.close_menu();
            }
            ui.separator();
            if ui.button(tr(Msg::MenuSelectAll)).clicked() {
                ctx_select_all = true;
                ui.close_menu();
            }
            if ui.button(tr(Msg::MenuClearSelection)).clicked() {
                ctx_clear_selection = true;
                ui.close_menu();
            }
            if ui.button(tr(Msg::MenuClear)).clicked() {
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
                out.status = Some(tr(Msg::NothingToCopy).to_string());
            } else {
                out.copy_text = Some(text);
            }
        }
        if ctx_paste {
            if let Some(text) = read_clipboard_text() {
                pane.sel_start = None;
                pane.sel_end = None;
                let ok = pane.write_input(&text).is_ok();
                out.status = Some(if ok {
                    tr(Msg::Pasted).to_string()
                } else {
                    tr(Msg::PasteFailed).to_string()
                });
            } else {
                out.status =
                    Some(tr(Msg::ClipboardReadFailedHint).to_string());
            }
        }
        if ctx_select_all {
            let last_row = pane.term.rows.saturating_sub(1);
            let last_col = pane.term.cols.saturating_sub(1);
            pane.sel_start = Some(CellPos { row: 0, col: 0 });
            pane.sel_end = Some(CellPos {
                row: last_row,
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
}
