//! Explicitly opened files, kept for the current comparison and session.
use super::*;

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Target {
    Diff(usize),
    Source(String),
}

#[derive(Clone, Copy, Default)]
pub(super) struct TabPosition {
    offset: usize,
    horizontal: u16,
    cursor: Option<cursor::Position>,
}

impl TabPosition {
    pub(super) fn restore_source(self, source: &mut Source) {
        source.offset = self.offset;
        source.horizontal = self.horizontal;
        source.cursor.position = self.cursor;
    }
}

struct FileTab {
    target: Target,
    position: TabPosition,
}

#[derive(Default)]
pub(super) struct FileTabs {
    tabs: Vec<FileTab>,
    active: Option<usize>,
    picker: Option<usize>,
}

impl App {
    fn displayed_tab_target(&self) -> Option<Target> {
        match &self.overlay {
            Overlay::None => self.current().map(Target::Diff),
            Overlay::Source(source) if source.from_browser => {
                Some(Target::Source(source.path.clone()))
            }
            _ => None,
        }
    }

    fn tab_position(&self) -> TabPosition {
        match &self.overlay {
            Overlay::Source(source) => TabPosition {
                offset: source.offset,
                horizontal: source.horizontal,
                cursor: source.cursor.position,
            },
            _ => TabPosition {
                offset: self.diff_offset,
                horizontal: self.horizontal,
                cursor: self.cursor.position,
            },
        }
    }

    pub(super) fn remember_file_tab(&mut self) {
        let Some(index) = self.file_tabs.active else {
            return;
        };
        if self.browser_loading_source() {
            return;
        }
        if let Some(target) = self.displayed_tab_target() {
            if self.file_tabs.tabs[index].target == target {
                self.file_tabs.tabs[index].position = self.tab_position();
            } else {
                // A file preview is not an opened tab.
                self.file_tabs.active = None;
            }
        }
    }

    pub(super) fn pin_file_tab(&mut self, target: Target) {
        let position = if self.browser_loading_source() {
            TabPosition::default()
        } else {
            self.tab_position()
        };
        if let Some(index) = self
            .file_tabs
            .tabs
            .iter()
            .position(|tab| tab.target == target)
        {
            self.file_tabs.active = Some(index);
        } else {
            self.file_tabs.active = Some(self.file_tabs.tabs.len());
            self.file_tabs.tabs.push(FileTab { target, position });
        }
    }

    pub(super) fn open_file_tab(&mut self, index: usize) {
        self.remember_file_tab();
        let Some(tab) = self.file_tabs.tabs.get(index) else {
            return;
        };
        let target = tab.target.clone();
        let position = tab.position;
        self.file_tabs.picker = None;
        self.error = None;
        match target {
            Target::Diff(file) => {
                self.reveal_diff_tab(file);
                self.overlay = Overlay::None;
                self.focus = Focus::Diff;
                self.diff_offset = position.offset.min(self.diff_length().saturating_sub(1));
                self.horizontal = position.horizontal;
                self.cursor = Default::default();
                self.cursor.position = position.cursor;
            }
            Target::Source(path) => {
                if !self.open_browser_source_tab(&path, position) {
                    return;
                }
            }
        }
        self.esc_armed = false;
        self.file_tabs.active = Some(index);
    }

    pub(super) fn close_current_file_tab(&mut self) {
        self.remember_file_tab();
        if let Some(index) = self.file_tabs.active {
            self.close_file_tab(index);
        } else {
            self.error = Some("表示中のファイルはタブで開いていません".into());
        }
    }

    pub(super) fn close_other_file_tabs(&mut self) {
        self.remember_file_tab();
        let Some(index) = self.file_tabs.active else {
            self.error = Some("表示中のファイルはタブで開いていません".into());
            return;
        };
        let current = self.file_tabs.tabs.swap_remove(index);
        self.file_tabs.tabs.clear();
        self.file_tabs.tabs.push(current);
        self.file_tabs.active = Some(0);
        self.file_tabs.picker = None;
    }

    fn close_file_tab(&mut self, index: usize) {
        self.file_tabs.tabs.remove(index);
        if self.file_tabs.tabs.is_empty() {
            self.file_tabs.active = None;
            self.file_tabs.picker = None;
            self.focus = Focus::Files;
            return;
        }
        let next = index.min(self.file_tabs.tabs.len() - 1);
        if let Some(active) = self.file_tabs.active {
            self.file_tabs.active = if active == index {
                None
            } else {
                Some(active - usize::from(active > index))
            };
            if active == index {
                self.open_file_tab(next);
                return;
            }
        }
        if self.file_tabs.picker.is_some() {
            self.file_tabs.picker = Some(next);
        }
    }

    pub(super) fn file_tab_key(&mut self, key: KeyEvent) -> bool {
        let toggle = key.code == KeyCode::Char('t') && key.modifiers == KeyModifiers::CONTROL;
        if let Some(index) = self.file_tabs.picker {
            match (key.code, key.modifiers) {
                _ if toggle => self.file_tabs.picker = None,
                (KeyCode::Esc, _) => self.file_tabs.picker = None,
                (KeyCode::Left, _) | (KeyCode::Char('h'), KeyModifiers::NONE) => {
                    self.file_tabs.picker = Some(index.saturating_sub(1))
                }
                (KeyCode::Right, _) | (KeyCode::Char('l'), KeyModifiers::NONE) => {
                    self.file_tabs.picker = Some(shifted(index, 1, self.file_tabs.tabs.len()))
                }
                (KeyCode::Enter, _) => self.open_file_tab(index),
                (KeyCode::Char('x'), KeyModifiers::NONE) => self.close_file_tab(index),
                (KeyCode::Char('o'), KeyModifiers::NONE) => self.close_other_file_tabs(),
                _ => {}
            }
            return true;
        }
        if toggle && matches!(self.overlay, Overlay::None | Overlay::Source(_)) {
            if self.file_tabs.tabs.is_empty() {
                self.error = Some("ファイル一覧で Enter を押すとタブに追加できます".into());
            } else {
                self.file_tabs.picker = Some(self.file_tabs.active.unwrap_or(0));
            }
            return true;
        }
        false
    }

    pub(super) fn has_file_tabs(&self) -> bool {
        !self.file_tabs.tabs.is_empty()
    }

    pub(super) fn draw_file_tabs(&self, frame: &mut Frame, area: Rect) {
        let tabs = &self.file_tabs;
        let focus = tabs.picker.or(tabs.active).unwrap_or(0);
        let selecting = tabs.picker.is_some();
        let heading = if selecting {
            "タブ選択"
        } else {
            "ファイルタブ"
        };
        let keys = if selecting {
            "h/l ←/→ Enter x/o"
        } else {
            "Ctrl+T:選択"
        };
        let mut x = area.x;
        let prefix_width = (Span::raw(heading).width().max(Span::raw(keys).width()) + 2) as u16;
        if prefix_width.saturating_add(6) < area.width {
            frame.render_widget(
                Paragraph::new(vec![
                    Line::styled(heading, Style::default().add_modifier(Modifier::BOLD)),
                    Line::styled(keys, Style::default().fg(Color::Cyan)),
                ]),
                Rect::new(x, area.y, prefix_width, 2),
            );
            x += prefix_width;
        }
        let clickable = matches!(self.overlay, Overlay::None | Overlay::Source(_));
        let mut right = area.right();
        if area.width >= 72 && tabs.tabs.len() > 1 && tabs.active.is_some() {
            let label = if selecting {
                "他を閉じる (o)"
            } else {
                "他を閉じる"
            };
            let button_width = Span::raw(label).width() as u16 + 3;
            right -= button_width;
            if clickable {
                self.draw_click_buttons(
                    frame,
                    Rect::new(right + 1, area.y + 1, button_width - 1, 1),
                    &[(label, MouseAction::CloseOtherFileTabs)],
                );
            }
        }
        let width = usize::from(right.saturating_sub(x));
        if width < 5 {
            return;
        }
        let paths: Vec<_> = tabs
            .tabs
            .iter()
            .map(|tab| match &tab.target {
                Target::Diff(file) => self.comparison.files[*file].path(),
                Target::Source(path) => path.as_str(),
            })
            .collect();
        let mut counts = HashMap::new();
        for path in &paths {
            *counts.entry(filename(path)).or_insert(0) += 1;
        }
        let labels: Vec<_> = paths
            .iter()
            .map(|path| {
                let name = filename(path);
                let label = if counts[name] > 1 { path } else { name };
                format!(" {} ", path_tail(&clean(label), (width - 4).min(24)))
            })
            .collect();
        let mut start = focus;
        let mut used = Span::raw(&labels[focus]).width() + 2;
        while start > 0 {
            let previous = Span::raw(&labels[start - 1]).width() + 3;
            if previous + used > width {
                break;
            }
            used += previous;
            start -= 1;
        }
        for (index, label) in labels.iter().enumerate().skip(start) {
            let label_width = Span::raw(label).width();
            let w = (label_width + 2) as u16;
            if w > right.saturating_sub(x) {
                break;
            }
            let (outline, body) = if tabs.picker == Some(index) {
                let style = selected_style().bg(Color::Yellow);
                (style, style)
            } else if tabs.active == Some(index) {
                let style = selected_style();
                (style, style)
            } else {
                (Style::default().fg(Color::DarkGray), Style::default())
            };
            let rect = Rect::new(x, area.y, w, 2);
            let cap = Line::styled(format!("╭{}╮", "─".repeat(label_width)), outline);
            let name = Line::from(vec![
                Span::styled("│", outline),
                Span::styled(label, body),
                Span::styled("│", outline),
            ]);
            frame.render_widget(Paragraph::new(vec![cap, name]), rect);
            if clickable {
                self.register_click(rect, MouseAction::FileTab(index));
            }
            x = x.saturating_add(w + 1);
        }
    }
}

fn filename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::super::tests::{app, press};
    use super::*;
    use ratatui::backend::TestBackend;

    fn pick(app: &mut App) {
        assert!(!app.key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::CONTROL)));
    }

    #[test]
    fn enter_pins_files_and_tabs_restore_position_and_close_without_quitting() {
        let (_fixture, mut app) = app();
        app.focus = Focus::Files;
        press(&mut app, KeyCode::Enter);
        app.diff_offset = 1;
        app.horizontal = 4;
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Char('j'));
        assert_eq!(app.file_tabs.tabs.len(), 1); // Merely previewing b.rs does not open a tab.
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.file_tabs.tabs.len(), 2);
        assert_eq!(app.current(), Some(1));

        pick(&mut app);
        press(&mut app, KeyCode::Left);
        assert_eq!(app.current(), Some(1));
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.current(), Some(0));
        assert_eq!((app.diff_offset, app.horizontal), (1, 4));
        assert!(app.focus == Focus::Diff);

        press(&mut app, KeyCode::Char(':'));
        for c in "tabclose".chars() {
            press(&mut app, KeyCode::Char(c));
        }
        assert!(!press(&mut app, KeyCode::Enter));
        assert_eq!(app.file_tabs.tabs.len(), 1);
        assert_eq!(app.current(), Some(1));
        pick(&mut app);
        press(&mut app, KeyCode::Char('x'));
        assert!(!app.has_file_tabs());
        assert!(app.focus == Focus::Files);
    }

    #[test]
    fn h_and_l_select_the_previous_and_next_tabs() {
        let (_fixture, mut app) = app();
        app.pin_file_tab(Target::Diff(0));
        app.select_page_file(1);
        app.pin_file_tab(Target::Diff(1));

        pick(&mut app);
        press(&mut app, KeyCode::Char('j')); // File-list bindings do not move between tabs.
        press(&mut app, KeyCode::Char('k'));
        assert_eq!(app.file_tabs.picker, Some(1));
        press(&mut app, KeyCode::Char('h'));
        assert_eq!(app.file_tabs.picker, Some(0));
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.current(), Some(0));

        pick(&mut app);
        press(&mut app, KeyCode::Char('h'));
        assert_eq!(app.file_tabs.picker, Some(0));
        press(&mut app, KeyCode::Char('l'));
        assert_eq!(app.file_tabs.picker, Some(1));
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.current(), Some(1));
    }

    #[test]
    fn tab_strip_distinguishes_the_open_file_from_the_picker_and_can_close_others() {
        let (_fixture, mut app) = app();
        app.pin_file_tab(Target::Diff(0));
        app.select_page_file(1);
        app.pin_file_tab(Target::Diff(1));
        let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let tab_rect = |app: &App, index| {
            app.mouse_targets
                .borrow()
                .iter()
                .find_map(|(rect, action)| {
                    (*action == MouseAction::FileTab(index)).then_some(*rect)
                })
                .unwrap()
        };
        let a = tab_rect(&app, 0);
        let b = tab_rect(&app, 1);
        let buffer = terminal.backend().buffer();
        assert_eq!(a.height, 2);
        assert_eq!(buffer[(a.x, a.y)].symbol(), "╭");
        assert_eq!(buffer[(a.x, a.y + 1)].symbol(), "│");
        assert_eq!(buffer[(a.x + 2, a.y + 1)].bg, Color::Reset);
        assert_eq!(buffer[(b.x + 2, b.y + 1)].bg, Color::Cyan);
        assert!(app
            .mouse_targets
            .borrow()
            .iter()
            .any(|(_, action)| *action == MouseAction::CloseOtherFileTabs));

        pick(&mut app);
        press(&mut app, KeyCode::Left);
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let a = tab_rect(&app, 0);
        let b = tab_rect(&app, 1);
        let buffer = terminal.backend().buffer();
        assert_eq!(buffer[(a.x + 2, a.y + 1)].bg, Color::Yellow);
        assert_eq!(buffer[(b.x + 2, b.y + 1)].bg, Color::Cyan);
        press(&mut app, KeyCode::Char('o'));
        assert_eq!(app.current(), Some(1)); // Keep open b.rs, not highlighted a.rs.
        assert_eq!(app.file_tabs.tabs.len(), 1);
    }

    #[test]
    fn tabonly_keeps_current_file_and_its_position() {
        let (_fixture, mut app) = app();
        app.pin_file_tab(Target::Diff(0));
        app.select_page_file(1);
        app.pin_file_tab(Target::Diff(1));
        app.diff_offset = 2;
        press(&mut app, KeyCode::Char(':'));
        for ch in "tabonly".chars() {
            press(&mut app, KeyCode::Char(ch));
        }
        assert!(!press(&mut app, KeyCode::Enter));
        assert_eq!(app.file_tabs.tabs.len(), 1);
        assert_eq!(app.current(), Some(1));
        assert_eq!(app.diff_offset, 2);
    }

    #[test]
    fn tabs_are_clickable_and_can_reveal_files_hidden_by_a_path_filter() {
        let (_fixture, mut app) = app();
        app.focus = Focus::Files;
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Char('j'));
        press(&mut app, KeyCode::Enter);
        app.file_browser.query = "b.rs".into();
        let mut terminal = Terminal::new(TestBackend::new(70, 20)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let rect = app
            .mouse_targets
            .borrow()
            .iter()
            .find_map(|(rect, action)| (*action == MouseAction::FileTab(0)).then_some(*rect))
            .unwrap();
        let event = |kind| MouseEvent {
            kind,
            column: rect.x,
            row: rect.y,
            modifiers: KeyModifiers::NONE,
        };
        app.mouse(event(MouseEventKind::Down(MouseButton::Left)));
        assert!(app.mouse(event(MouseEventKind::Up(MouseButton::Left))));
        assert!(app.file_browser.query.is_empty());
        assert_eq!(app.current(), Some(0));
    }
}
