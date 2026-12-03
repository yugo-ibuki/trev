//! 差分ペインの右端に、ファイル全体のどこに追加・削除があるかと、いま見ている範囲を縦に縮めて表示する。
use super::*;
use crate::review::git::DiffLine;

/// ミニマップの幅（変更の印 1 列と、表示範囲の帯 1 列）
const WIDTH: u16 = 2;
/// コード表示がこれより狭くなるときはミニマップを出さない
const MIN_CODE_WIDTH: u16 = 20;

/// ミニマップの 1 行が表す差分の行の範囲。
fn row_lines(row: usize, height: usize, total: usize) -> std::ops::Range<usize> {
    let start = row * total / height;
    let end = ((row + 1) * total / height).max(start + 1).min(total);
    start..end
}

/// コード表示とミニマップに分ける。狭いときは幅 0 のミニマップを返す。
pub(super) fn split(area: Rect) -> (Rect, Rect) {
    if area.width < MIN_CODE_WIDTH + WIDTH {
        let empty = Rect::new(area.right(), area.y, 0, area.height);
        return (area, empty);
    }
    let code = Rect::new(area.x, area.y, area.width - WIDTH, area.height);
    let minimap = Rect::new(code.right(), area.y, WIDTH, area.height);
    (code, minimap)
}

impl App {
    pub(super) fn draw_minimap(&self, frame: &mut Frame, area: Rect, lines: &[DiffLine]) {
        let total = lines.len();
        let height = usize::from(area.height);
        if area.width == 0 || total == 0 || height == 0 {
            return;
        }
        let visible_end = self.diff_offset.saturating_add(self.page_height);
        let clickable = matches!(self.overlay, Overlay::None);
        // 画面より短いファイルは引き伸ばさず、1 行を 1 行として並べる
        let rows = height.min(total);
        for row in 0..rows {
            let range = row_lines(row, rows, total);
            let mut added = false;
            let mut removed = false;
            for line in &lines[range.clone()] {
                match line.kind {
                    LineKind::Added => added = true,
                    LineKind::Removed => removed = true,
                    LineKind::Header | LineKind::Context => {}
                }
            }
            let marker = match (removed, added) {
                // 左半分を赤、右半分を緑にして、両方あることを示す
                (true, true) => Span::styled("▌", Style::default().fg(Color::Red).bg(Color::Green)),
                (true, false) => Span::styled("█", Style::default().fg(Color::Red)),
                (false, true) => Span::styled("█", Style::default().fg(Color::Green)),
                (false, false) => Span::raw(" "),
            };
            let in_view = range.start < visible_end && self.diff_offset < range.end;
            let thumb = if in_view {
                Span::styled("┃", Style::default().fg(Color::Gray))
            } else {
                Span::styled("│", Style::default().fg(Color::DarkGray))
            };
            let row_area = Rect::new(area.x, area.y + row as u16, area.width, 1);
            frame.render_widget(Paragraph::new(Line::from(vec![marker, thumb])), row_area);
            if clickable {
                self.register_click(row_area, MouseAction::Minimap(range.start));
            }
        }
    }

    /// ミニマップで選んだ行が画面の中央に来るように移動する。
    pub(super) fn jump_from_minimap(&mut self, line: usize) {
        let max_offset = self.diff_length().saturating_sub(self.page_height);
        let offset = line.saturating_sub(self.page_height / 2);
        self.diff_offset = offset.min(max_offset);
        self.focus = Focus::Diff;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_cover_every_line_once_when_the_file_is_taller_than_the_map() {
        let mut covered = Vec::new();
        for row in 0..4 {
            covered.extend(row_lines(row, 4, 10));
        }
        let expected: Vec<usize> = (0..10).collect();
        assert_eq!(covered, expected);
    }

    #[test]
    fn shows_change_markers_and_jumps_to_the_clicked_line() {
        use ratatui::backend::TestBackend;

        let (_fixture, mut app) = super::super::tests::app();
        let mut lines = Vec::new();
        for number in 1..=200 {
            let kind = if number == 150 {
                LineKind::Added
            } else {
                LineKind::Context
            };
            lines.push(DiffLine {
                kind,
                text: format!("line {number}"),
                old_line: Some(number),
                new_line: Some(number),
            });
        }
        app.comparison.files[0].lines = lines;
        let mut terminal = Terminal::new(TestBackend::new(120, 24)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();

        let mut marker = None;
        for (area, action) in app.mouse_targets.borrow().iter() {
            if let MouseAction::Minimap(line) = action {
                if (*line..*line + 20).contains(&149) && marker.is_none() {
                    marker = Some((*area, *line));
                }
            }
        }
        let (area, line) = marker.expect("ミニマップの行がある");
        let buffer = terminal.backend().buffer();
        let mut row_has_marker = false;
        for row in area.y..area.y + 8 {
            let cell = &buffer[(area.x, row)];
            if cell.symbol() == "█" && cell.fg == Color::Green {
                row_has_marker = true;
            }
        }
        assert!(row_has_marker);

        app.activate_mouse_control(MouseAction::Minimap(line));
        assert!(app.diff_offset > 0);
        assert!(app.diff_offset <= line);
        assert!(line < app.diff_offset + app.page_height);
    }

    #[test]
    fn narrow_areas_hide_the_map() {
        let (code, minimap) = split(Rect::new(0, 0, 15, 5));
        assert_eq!(code.width, 15);
        assert_eq!(minimap.width, 0);
        let (code, minimap) = split(Rect::new(0, 0, 40, 5));
        assert_eq!(code.width, 38);
        assert_eq!(minimap, Rect::new(38, 0, 2, 5));
    }
}
