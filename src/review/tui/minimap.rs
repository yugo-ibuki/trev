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

/// 変更区間とその間の空白に最低 1 行ずつ確保し、残りを区間の長さに応じて配る。
fn map_ranges(lines: &[DiffLine], height: usize) -> Vec<std::ops::Range<usize>> {
    let total = lines.len();
    let rows = height.min(total);
    let uniform = || (0..rows).map(|row| row_lines(row, rows, total)).collect();
    if rows == total || rows == 0 {
        return uniform();
    }

    let changed = |line: &DiffLine| matches!(line.kind, LineKind::Added | LineKind::Removed);
    let runs = lines.chunk_by(|a, b| changed(a) == changed(b));
    let mut lengths = Vec::new();
    for run in runs {
        if lengths.len() == rows {
            return uniform();
        }
        lengths.push(run.len());
    }

    let extra_rows = rows - lengths.len();
    let extra_lines = total - lengths.len();
    let mut ranges = Vec::with_capacity(rows);
    let mut start = 0;
    let mut cumulative = 0;
    let mut allocated = 0;
    for length in lengths {
        cumulative += length - 1;
        let next = cumulative * extra_rows / extra_lines;
        let count = 1 + next - allocated;
        for row in 0..count {
            let range = row_lines(row, count, length);
            ranges.push(start + range.start..start + range.end);
        }
        allocated = next;
        start += length;
    }
    ranges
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
        for (row, range) in map_ranges(lines, height).into_iter().enumerate() {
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
            let symbol = if in_view { "┃" } else { "│" };
            let thumb_color = self.diff_theme.minimap_thumb(in_view);
            let thumb = Span::styled(symbol, Style::default().fg(thumb_color));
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
    fn separates_nearby_changes_when_they_fit() {
        let mut lines = vec![
            DiffLine {
                kind: LineKind::Context,
                text: String::new(),
                old_line: None,
                new_line: None,
            };
            1000
        ];
        for row in [797, 801, 817] {
            lines[row].kind = LineKind::Added;
        }
        let ranges = map_ranges(&lines, 30);
        assert_eq!(ranges.len(), 30);
        let mut marks = Vec::new();
        for (row, range) in ranges.iter().enumerate() {
            if lines[range.clone()]
                .iter()
                .any(|line| line.kind == LineKind::Added)
            {
                assert_eq!(range.len(), 1);
                marks.push(row);
            }
        }
        assert_eq!(marks.len(), 3);
        assert!(marks.windows(2).all(|pair| pair[1] > pair[0] + 1));
        assert!(ranges.into_iter().flatten().eq(0..1000));
        assert_eq!(map_ranges(&lines, 2), vec![0..500, 500..1000]);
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
    fn light_theme_draws_the_visible_range_darker_than_the_rest() {
        use ratatui::{backend::TestBackend, Terminal};
        let (_fixture, mut app) = super::super::tests::app();
        app.diff_theme = intraline::DiffTheme::Light;
        let mut lines = Vec::new();
        for number in 1..=200 {
            lines.push(DiffLine {
                kind: LineKind::Context,
                text: format!("line{number}"),
                old_line: Some(number),
                new_line: Some(number),
            });
        }
        app.comparison.files[0].lines = lines;
        let mut terminal = Terminal::new(TestBackend::new(120, 24)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let mut visible = None;
        let mut rest = None;
        let buffer = terminal.backend().buffer();
        for (area, action) in app.mouse_targets.borrow().iter() {
            if let MouseAction::Minimap(_) = action {
                let cell = &buffer[(area.x + 1, area.y)];
                match cell.symbol() {
                    "┃" => visible = Some(cell.fg),
                    "│" => rest = Some(cell.fg),
                    _ => {}
                }
            }
        }
        assert_eq!(visible, Some(intraline::DiffTheme::Light.minimap_thumb(true)));
        assert_eq!(rest, Some(intraline::DiffTheme::Light.minimap_thumb(false)));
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
