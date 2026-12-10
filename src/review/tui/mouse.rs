//! Keep hit testing on the exact Paragraph lines and viewport used for drawing.
use super::*;
use ratatui::buffer::CellWidth;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum MouseHit {
    Divider(u16),
    Control(MouseAction),
    Pane(Focus),
    Code(usize, usize),
}

pub(super) struct CodeViewport {
    area: Rect,
    offset: usize,
    horizontal: u16,
    lines: Vec<Line<'static>>,
    prefixes: Vec<usize>,
}

impl CodeViewport {
    pub(super) fn height(&self) -> u16 {
        self.area.height
    }
    pub(super) fn width(&self) -> u16 {
        self.area.width
    }

    // Match Paragraph's LineTruncator, including clipping inside wide glyphs.
    // Both mouse hit testing and cursor painting use this exact visible-cell walk.
    fn cells(&self, index: usize) -> Vec<(u16, u16, usize)> {
        let Some(line) = self.lines.get(index) else {
            return Vec::new();
        };
        let mut skip = self.horizontal;
        let mut x = 0;
        let mut byte = 0;
        let mut result = Vec::new();
        for grapheme in line.styled_graphemes(Style::default()) {
            let width = grapheme.symbol.cell_width();
            let start = byte;
            byte += grapheme.symbol.len();
            if width > self.area.width {
                continue;
            }
            if x + width > self.area.width {
                break;
            }
            if skip >= width {
                skip -= width;
                continue;
            }
            skip = 0;
            if let Some(byte) = start.checked_sub(self.prefixes[index]) {
                result.push((x, width, byte));
            }
            x += width;
        }
        if byte == self.prefixes[index] && x < self.area.width {
            result.push((x, 1, 0));
        }
        result
    }

    pub(super) fn visible_byte(&self, row: usize, byte: usize) -> Option<usize> {
        let index = row.checked_sub(self.offset)?;
        let cells = self.cells(index);
        if cells.iter().any(|(_, _, b)| *b == byte) {
            Some(byte)
        } else {
            cells.first().map(|(_, _, b)| *b)
        }
    }

    pub(super) fn draw_line_note(&self, frame: &mut Frame, row: usize, text: &str) {
        let Some(index) = row
            .checked_sub(self.offset)
            .filter(|&i| i < usize::from(self.area.height))
        else {
            return;
        };
        let Some(line) = self.lines.get(index) else {
            return;
        };
        // Measure the untruncated line first so the note never covers clipped code.
        // The gap also leaves room for a wide glyph at the horizontal scroll boundary.
        let start = line
            .width()
            .saturating_sub(usize::from(self.horizontal))
            .saturating_add(4);
        let available = usize::from(self.area.width).saturating_sub(start);
        if available < 8 {
            return;
        }
        let area = Rect::new(
            self.area.x + start as u16,
            self.area.y + index as u16,
            available as u16,
            1,
        );
        let style = Style::default().fg(Color::Gray).add_modifier(Modifier::DIM);
        frame.render_widget(Paragraph::new(text).style(style), area);
    }

    pub(super) fn draw_cursor(
        &self,
        frame: &mut Frame,
        cursor: &cursor::CodeCursor,
        show_selection: bool,
        valid: impl Fn(usize) -> bool,
    ) {
        let mut position = None;
        for index in 0..self.lines.len().min(self.area.height as usize) {
            let row = self.offset + index;
            if !valid(row)
                || (cursor.anchor.is_none() && cursor.position.is_none_or(|p| p.row != row))
            {
                continue;
            }
            for (x, width, byte) in self.cells(index) {
                if show_selection && cursor.selected(row, byte) {
                    for dx in 0..width {
                        let cell = &mut frame.buffer_mut()
                            [(self.area.x + x + dx, self.area.y + index as u16)];
                        cell.set_style(Style::default().add_modifier(Modifier::REVERSED));
                    }
                }
                if cursor.position == Some(cursor::Position { row, byte }) {
                    position = Some((self.area.x + x, self.area.y + index as u16));
                }
            }
        }
        if let Some(position) = position {
            frame.set_cursor_position(position);
        }
    }

    fn hit(&self, column: u16, row: u16) -> Option<(usize, usize)> {
        if !self.area.contains((column, row).into()) {
            return None;
        }
        let index = usize::from(row - self.area.y);
        self.cells(index)
            .into_iter()
            .find(|(x, width, _)| (*x..x + width).contains(&(column - self.area.x)))
            .map(|(_, _, byte)| (self.offset + index, byte))
    }
}

impl App {
    pub(super) fn record_code_viewport(
        &self,
        area: Rect,
        offset: usize,
        horizontal: u16,
        lines: &[Line<'static>],
        prefixes: Vec<usize>,
    ) {
        *self.code_viewport.borrow_mut() = Some(CodeViewport {
            area,
            offset,
            horizontal,
            lines: lines.to_vec(),
            prefixes,
        });
    }

    fn mouse_hit(&self, column: u16, row: u16) -> Option<MouseHit> {
        if let Some(action) = self.mouse_control_at(column, row) {
            return Some(MouseHit::Control(action));
        }
        if self.can_resize_panes() {
            let [left, right] = self.mouse_panes;
            if row > left.y
                && row < left.bottom().saturating_sub(1)
                && (right.x - 1..=right.x).contains(&column)
            {
                return Some(MouseHit::Divider(right.x - column));
            }
        }
        if let Some((row, byte)) = self
            .code_viewport
            .borrow()
            .as_ref()
            .and_then(|view| view.hit(column, row))
        {
            return Some(MouseHit::Code(row, byte));
        }
        if matches!(self.overlay, Overlay::None) || self.inline_code() {
            for (index, area) in self.mouse_panes.iter().enumerate() {
                if area.contains((column, row).into()) {
                    return Some(MouseHit::Pane(if index == 0 {
                        Focus::Files
                    } else {
                        Focus::Diff
                    }));
                }
            }
        }
        None
    }

    fn resize_from_mouse(&mut self, column: u16, grab_offset: u16) -> bool {
        if !self.can_resize_panes() {
            return false;
        }
        let [left, right] = self.mouse_panes;
        let total = u32::from(right.right() - left.x);
        let target = u32::from(column.saturating_add(grab_offset).saturating_sub(left.x));
        let percent = (target * 100 + total / 2) / total;
        self.set_file_pane_percent(percent.min(100) as u16)
    }

    pub(super) fn mouse(&mut self, mouse: MouseEvent) -> bool {
        if matches!(
            mouse.kind,
            MouseEventKind::Down(_) | MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
        ) {
            self.remember_file_tab();
            self.cancel_browser_reveal();
        }
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.mouse_dragged = false;
                self.mouse_down = self
                    .mouse_hit(mouse.column, mouse.row)
                    .map(|hit| (mouse.column, mouse.row, hit));
                false
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                if let Some((_, _, MouseHit::Divider(offset))) = self.mouse_down {
                    return self.resize_from_mouse(mouse.column, offset);
                }
                // コードの上でのドラッグは文字の選択にする。コードの外に出たら選択を変えない
                if let Some((_, _, MouseHit::Code(row, byte))) = self.mouse_down {
                    let hit = self
                        .code_viewport
                        .borrow()
                        .as_ref()
                        .and_then(|view| view.hit(mouse.column, mouse.row));
                    let Some((end_row, end_byte)) = hit else {
                        return false;
                    };
                    let start = cursor::Position { row, byte };
                    let end = cursor::Position { row: end_row, byte: end_byte };
                    self.mouse_dragged = true;
                    return self.drag_code_selection(start, end);
                }
                self.mouse_down = None;
                false
            }
            MouseEventKind::Drag(_) => {
                self.mouse_down = None;
                false
            }
            MouseEventKind::Up(MouseButton::Left) => {
                let Some((column, row, hit)) = self.mouse_down.take() else {
                    return false;
                };
                if std::mem::take(&mut self.mouse_dragged) {
                    return false;
                }
                if let MouseHit::Divider(offset) = hit {
                    let moved = column != mouse.column
                        || self.mouse_panes[1].x != column.saturating_add(offset);
                    return moved && self.resize_from_mouse(mouse.column, offset);
                }
                if (column, row) != (mouse.column, mouse.row)
                    || self.mouse_hit(column, row) != Some(hit)
                {
                    return false;
                }
                match hit {
                    MouseHit::Divider(_) => false,
                    MouseHit::Pane(focus) => {
                        self.file_browser.editing = false;
                        if focus == Focus::Files && self.inline_code() && !self.browser_source() {
                            self.overlay = Overlay::None;
                        }
                        self.focus = focus;
                        true
                    }
                    MouseHit::Control(action) => {
                        self.activate_mouse_control(action);
                        true
                    }
                    MouseHit::Code(row, byte) => {
                        if mouse.modifiers.contains(KeyModifiers::SHIFT) {
                            self.search_symbol_at(row, byte, SymbolMode::Usages, false)
                        } else if let Overlay::SymbolPicker(picker) = &mut self.overlay {
                            picker.select_name_at(row, byte)
                        } else {
                            self.place_code_cursor(row, byte)
                        }
                    }
                }
            }
            _ => self.scroll_by_mouse(mouse),
        }
    }

    /// row 行目の byte の位置にある名前を探す。jump が true なら Cmd+B と同じく、
    /// 定義の上では使用箇所に切り替え、結果が 1 件ならそのまま開く。
    pub(super) fn search_symbol_at(
        &mut self,
        row: usize,
        byte: usize,
        mode: SymbolMode,
        jump: bool,
    ) -> bool {
        let target = match &self.overlay {
            Overlay::None => {
                let Some(index) = self.current() else {
                    return false;
                };
                let file = self.display_file(index);
                let Some(line) = file.lines.get(row) else {
                    return false;
                };
                if line.kind == LineKind::Header {
                    return false;
                }
                let (commit, path, number) = if line.kind == LineKind::Removed {
                    let path = file.old_path.as_str();
                    (self.comparison.merge_base.as_str(), path, line.old_line)
                } else {
                    let path = file.new_path.as_str();
                    (self.comparison.head_commit.as_str(), path, line.new_line)
                };
                let text = clean(&line.text);
                (commit.to_owned(), path.to_owned(), text, number)
            }
            Overlay::Source(source) if !source.is_ignored_local() => {
                let Some(text) = source.lines.get(row) else {
                    return false;
                };
                let number = Some(row as u32 + 1);
                (source.commit.clone(), source.path.clone(), text.clone(), number)
            }
            Overlay::SymbolPicker(picker) => {
                let Some(line) = picker.lines.get(row) else {
                    return false;
                };
                let (commit, path) = picker.snapshot_for_row(row);
                (commit.to_owned(), path.to_owned(), line.text.clone(), None)
            }
            _ => return false,
        };
        let (commit, path, text, number) = target;
        let Some(range) = crate::review::symbols::pickable_identifiers(&text, &path)
            .into_iter()
            .find(|range| range.contains(&byte))
        else {
            return false;
        };
        let name = text[range].to_owned();
        let origin = match std::mem::replace(&mut self.overlay, Overlay::None) {
            Overlay::Source(source) => Some(Box::new(source)),
            Overlay::SymbolPicker(mut picker) => picker.origin.take(),
            _ => None,
        };
        let jump_path = path.clone();
        self.search_symbol(commit, path, name, mode, origin);
        if let (true, Some(number), Overlay::Symbols(search)) = (jump, number, &mut self.overlay) {
            search.set_jump_from(jump_path, number);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{buffer::Buffer, widgets::Widget};

    #[test]
    fn dragging_over_code_selects_text_like_visual_mode() {
        let (_fixture, mut app) = super::super::tests::app();
        app.focus = Focus::Files;
        app.record_code_viewport(
            Rect::new(10, 10, 30, 2),
            0,
            0,
            &[Line::from("old needle"), Line::from("new value")],
            vec![0, 0],
        );
        let event = |kind, column, row| MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        };
        app.mouse(event(MouseEventKind::Down(MouseButton::Left), 14, 10));
        assert!(app.mouse(event(MouseEventKind::Drag(MouseButton::Left), 16, 11)));
        // コードの外へ出ても、選んだ範囲はそのまま
        assert!(!app.mouse(event(MouseEventKind::Drag(MouseButton::Left), 60, 11)));
        assert!(!app.mouse(event(MouseEventKind::Up(MouseButton::Left), 60, 11)));
        assert!(app.focus == Focus::Diff);
        assert!(matches!(app.overlay, Overlay::None));
        assert_eq!(app.cursor.anchor, Some(cursor::Position { row: 0, byte: 4 }));
        assert_eq!(app.cursor.position, Some(cursor::Position { row: 1, byte: 6 }));
        assert!(app.cursor.selected(0, 8));
        assert!(app.cursor.selected(1, 0));
        assert!(!app.cursor.selected(1, 7));

        // 動かさずに離したときは、これまでどおりカーソルを置くだけ
        app.mouse(event(MouseEventKind::Down(MouseButton::Left), 12, 11));
        assert!(app.mouse(event(MouseEventKind::Up(MouseButton::Left), 12, 11)));
        assert_eq!(app.cursor.anchor, None);
        assert_eq!(app.cursor.position, Some(cursor::Position { row: 1, byte: 2 }));
    }

    #[test]
    fn code_clicks_place_the_cursor_and_wheel_preserves_keyboard_focus() {
        use ratatui::{backend::TestBackend, Terminal};
        let (_fixture, mut app) = super::super::tests::app();
        app.focus = Focus::Files;
        let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let right = app.mouse_panes[1];
        let click = |app: &mut App, x, y| {
            let event = |kind| MouseEvent {
                kind,
                column: x,
                row: y,
                modifiers: KeyModifiers::NONE,
            };
            app.mouse(event(MouseEventKind::Down(MouseButton::Left)));
            app.mouse(event(MouseEventKind::Up(MouseButton::Left)))
        };
        // Plain clicks never start a name search, even with the right pane already active.
        let (x, y) = {
            let viewport = app.code_viewport.borrow();
            let view = viewport.as_ref().unwrap();
            (view.area.x + view.prefixes[0] as u16 + 4, view.area.y)
        };
        assert!(click(&mut app, x, y));
        assert!(app.focus == Focus::Diff);
        assert!(matches!(app.overlay, Overlay::None));
        assert_eq!(app.cursor.position, Some(cursor::Position { row: 0, byte: 4 }));
        assert!(click(&mut app, x, y));
        assert!(matches!(app.overlay, Overlay::None));
        terminal.draw(|frame| app.draw(frame)).unwrap();
        app.focus = Focus::Files;
        assert!(click(&mut app, right.x, right.y));
        assert!(app.focus == Focus::Diff);
        assert!(matches!(app.overlay, Overlay::None));
        let left = app.mouse_panes[0];
        app.mouse(MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: left.x + 1,
            row: left.y + 1,
            modifiers: KeyModifiers::NONE,
        });
        assert!(app.focus == Focus::Diff);
        app.focus = Focus::Files;
        let file = app.current();
        app.diff_offset = 0;
        app.mouse(MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: right.x + 1,
            row: right.y + 1,
            modifiers: KeyModifiers::NONE,
        });
        assert!(app.focus == Focus::Files);
        assert_eq!(app.current(), file);
        assert!(app.diff_offset > 0);
        super::super::tests::press(&mut app, KeyCode::Down);
        assert!(app.focus == Focus::Files);
        // A modal absorbs clicks, including clicks on the pane's title behind it.
        app.overlay = Overlay::Help(0);
        terminal.draw(|frame| app.draw(frame)).unwrap();
        assert!(!click(&mut app, right.x, right.y));
        assert!(matches!(app.overlay, Overlay::Help(_)));
    }

    #[test]
    fn source_and_name_selection_render_inside_right_pane() {
        use ratatui::{backend::TestBackend, Terminal};
        let (_fixture, mut app) = super::super::tests::app();
        let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
        app.overlay = Overlay::Source(Source::new(
            "head".into(),
            "a.rs".into(),
            1,
            "fn value() {}".into(),
        ));
        terminal.draw(|frame| app.draw(frame)).unwrap();
        assert!(app.code_viewport.borrow().as_ref().unwrap().area.x >= app.mouse_panes[1].x);
        super::super::tests::press(&mut app, KeyCode::Enter);
        assert!(matches!(app.overlay, Overlay::Source(_)));
        super::super::tests::press(&mut app, KeyCode::Char('s'));
        assert!(matches!(app.overlay, Overlay::SymbolPicker(_)));
        terminal.draw(|frame| app.draw(frame)).unwrap();
        assert!(app.code_viewport.borrow().as_ref().unwrap().area.x >= app.mouse_panes[1].x);
        super::super::tests::press(&mut app, KeyCode::Char('q'));
        assert!(matches!(app.overlay, Overlay::Source(_)));
        super::super::tests::press(&mut app, KeyCode::Esc);
        assert!(matches!(app.overlay, Overlay::None));
        assert!(app.focus == Focus::Files);
    }

    #[test]
    fn inline_views_keep_left_file_clicks_and_tab_accessible() {
        use ratatui::{backend::TestBackend, Terminal};
        let (_fixture, mut app) = super::super::tests::app();
        let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
        for picker in [false, true] {
            app.focus = Focus::Diff;
            let source = Source::new("head".into(), "a.rs".into(), 1, "fn value() {}".into());
            if picker {
                app.open_source_symbol_picker(source);
            } else {
                app.overlay = Overlay::Source(source);
            }
            terminal.draw(|frame| app.draw(frame)).unwrap();
            let action = app
                .mouse_targets
                .borrow()
                .iter()
                .find(|(_, action)| *action == MouseAction::SelectRow(1))
                .unwrap()
                .1;
            app.activate_mouse_control(action);
            assert!(matches!(app.overlay, Overlay::None));
            assert_eq!(app.current(), Some(1));
            assert!(app.focus == Focus::Files);
        }
        app.focus = Focus::Diff;
        app.open_diff_symbol_picker();
        super::super::tests::press(&mut app, KeyCode::Tab);
        assert!(matches!(app.overlay, Overlay::None));
        assert!(app.focus == Focus::Files);
    }

    #[test]
    fn a_button_remains_clickable_during_an_unrelated_redraw() {
        use ratatui::{backend::TestBackend, Terminal};
        let (_fixture, mut app) = super::super::tests::app();
        app.overlay = Overlay::Help(0);
        let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let area = app
            .mouse_targets
            .borrow()
            .iter()
            .find(|(_, action)| *action == MouseAction::CloseHelp)
            .unwrap()
            .0;
        let click = |kind| MouseEvent {
            kind,
            column: area.x,
            row: area.y,
            modifiers: KeyModifiers::NONE,
        };
        app.mouse(click(MouseEventKind::Down(MouseButton::Left)));
        terminal.draw(|frame| app.draw(frame)).unwrap();
        assert!(app.mouse(click(MouseEventKind::Up(MouseButton::Left))));
        assert!(matches!(app.overlay, Overlay::None));
    }

    #[test]
    fn hit_positions_match_paragraph_with_wide_glyphs_and_horizontal_scroll() {
        let line = Line::from(vec![
            Span::raw("  名"),
            Span::styled("前", selected_style()),
            Span::raw("x yz"),
        ]);
        for width in 1..12 {
            for horizontal in 0..12 {
                let area = Rect::new(3, 4, width, 1);
                let mut buffer = Buffer::empty(area);
                Paragraph::new(vec![line.clone()])
                    .scroll((0, horizontal))
                    .render(area, &mut buffer);
                let viewport = CodeViewport {
                    area,
                    offset: 17,
                    horizontal,
                    lines: vec![line.clone()],
                    prefixes: vec![0],
                };
                let text = line.to_string();
                for x in area.x..area.right() {
                    if let Some((row, byte)) = viewport.hit(x, area.y) {
                        assert_eq!(row, 17);
                        let glyph = text[byte..].chars().next().unwrap().to_string();
                        let rendered = buffer[(x, area.y)].symbol();
                        // A wide glyph's second cell belongs to that same glyph.
                        assert!(rendered == glyph || (x > area.x && buffer[(x - 1, area.y)].symbol() == glyph), "width={width} offset={horizontal} x={x} expected={glyph} rendered={rendered}");
                    }
                }
                assert_eq!(viewport.hit(area.right(), area.y), None);
            }
        }
    }
}
