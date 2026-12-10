//! Shared search-field editing, with byte positions kept on UTF-8 boundaries.
use super::*;

#[derive(Clone, Copy, Default)]
pub(super) struct SearchCaret(Option<usize>);

impl SearchCaret {
    fn at(self, text: &str) -> usize {
        self.0
            .filter(|&at| text.is_char_boundary(at))
            .unwrap_or(text.len())
    }

    // Returns whether the query changed, so moving the caret doesn't discard results.
    pub(super) fn edit(&mut self, text: &mut String, key: KeyEvent, limit: usize) -> bool {
        let at = self.at(text);
        let previous = || text[..at].char_indices().next_back().map_or(0, |(i, _)| i);
        let next = || at + text[at..].chars().next().map_or(0, char::len_utf8);
        // macOS の多くの端末は ⌘ + Delete を Ctrl+U（0x15）として送るため、両方をカーソルより左の全消去として扱う。
        let clear_left = (key.modifiers.contains(KeyModifiers::SUPER)
            && matches!(key.code, KeyCode::Backspace | KeyCode::Delete))
            || (key.modifiers == KeyModifiers::CONTROL && key.code == KeyCode::Char('u'));
        let (new_at, changed) = if clear_left {
            text.drain(..at);
            (0, at != 0)
        } else {
            match key.code {
                KeyCode::Left => (previous(), false),
                KeyCode::Right => (next(), false),
                KeyCode::Home => (0, false),
                KeyCode::End => (text.len(), false),
                KeyCode::Backspace if at > 0 => {
                    let start = previous();
                    text.drain(start..at);
                    (start, true)
                }
                KeyCode::Delete if at < text.len() => {
                    let end = next();
                    text.drain(at..end);
                    (at, true)
                }
                KeyCode::Char(c)
                    if !key.modifiers.intersects(
                        KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER,
                    ) && !c.is_control()
                        && text.len() + c.len_utf8() <= limit =>
                {
                    text.insert(at, c);
                    (at + c.len_utf8(), true)
                }
                _ => return false,
            }
        };
        self.0 = (new_at < text.len()).then_some(new_at);
        changed
    }
}

pub(super) fn draw_search_input(
    frame: &mut Frame,
    area: Rect,
    label: &str,
    text: &str,
    caret: Option<SearchCaret>,
    hint: &str,
    style: Style,
) {
    let mut horizontal = 0;
    if let Some(caret) = caret.filter(|_| !area.is_empty()) {
        let cursor_cell =
            Span::raw(label).width() + Span::raw(clean(&text[..caret.at(text)])).width();
        let cursor_cell = cursor_cell.min(u16::MAX as usize) as u16;
        horizontal = cursor_cell.saturating_sub(area.width - 1);
        frame.set_cursor_position((area.x + cursor_cell - horizontal, area.y));
    }
    frame.render_widget(
        Paragraph::new(format!("{label}{}{hint}", clean(text)))
            .style(style)
            .scroll((0, horizontal)),
        area,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_places_the_terminal_cursor_at_the_japanese_text_caret() {
        use ratatui::backend::TestBackend;

        let mut terminal = Terminal::new(TestBackend::new(40, 6)).unwrap();
        let mut text = "日本語abc".to_owned();
        let mut caret = SearchCaret::default();
        let field = Rect::new(4, 2, 30, 1);
        for _ in 0..3 {
            caret.edit(
                &mut text,
                KeyEvent::new(KeyCode::Left, KeyModifiers::NONE),
                4096,
            );
        }
        terminal
            .draw(|frame| {
                draw_search_input(
                    frame,
                    field,
                    "検索: ",
                    &text,
                    Some(caret),
                    "",
                    Style::default(),
                )
            })
            .unwrap();
        let position = terminal.get_cursor_position().unwrap();
        assert_eq!((position.x, position.y), (4 + 6 + 6, 2));
    }

    #[test]
    fn command_delete_preserves_unicode_text_to_the_right_of_the_caret() {
        for event in [
            KeyEvent::new(KeyCode::Backspace, KeyModifiers::SUPER),
            KeyEvent::new(KeyCode::Delete, KeyModifiers::SUPER),
            KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL),
        ] {
            let mut caret = SearchCaret::default();
            let mut text = "先頭残す".to_owned();
            for _ in 0..2 {
                assert!(!caret.edit(
                    &mut text,
                    KeyEvent::new(KeyCode::Left, KeyModifiers::NONE),
                    4096
                ));
            }
            assert!(caret.edit(&mut text, event, 4096));
            assert_eq!(text, "残す");
            assert!(!caret.edit(&mut text, event, 4096));
            assert!(caret.edit(
                &mut text,
                KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE),
                4096
            ));
            assert_eq!(text, "a残す");
        }
    }
}
