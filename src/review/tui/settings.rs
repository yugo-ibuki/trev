//! 設定画面（`S`）。選んだ値は保存し、次に起動したときも使う。
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::*;

/// 配色の選び方。自動なら起動時に端末へ背景色を問い合わせる。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum ThemeChoice {
    #[default]
    Auto,
    Dark,
    Light,
}

const THEME_CHOICES: [(ThemeChoice, &str); 3] = [
    (ThemeChoice::Auto, "自動（端末の背景色に合わせる）"),
    (ThemeChoice::Dark, "ダーク（黒背景用）"),
    (ThemeChoice::Light, "ライト（白背景用）"),
];

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Settings {
    #[serde(default)]
    pub(super) theme: ThemeChoice,
}

impl Settings {
    /// 読めないときは既定値で始める（設定が壊れていてもレビューは開けるようにする）
    pub(super) fn load(path: &Path) -> Self {
        crate::paths::load_json(path).unwrap_or_default()
    }
}

impl App {
    pub(super) fn open_settings(&mut self) {
        let mut selected = 0;
        for (index, (choice, _)) in THEME_CHOICES.iter().enumerate() {
            if *choice == self.settings.theme {
                selected = index;
            }
        }
        self.overlay = Overlay::Settings(selected);
    }

    pub(super) fn settings_key(&mut self, key: KeyEvent, mut selected: usize) {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q' | 'S') => return,
            KeyCode::Up | KeyCode::Char('k') => selected = selected.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => {
                selected = shifted(selected, 1, THEME_CHOICES.len())
            }
            KeyCode::Enter | KeyCode::Char(' ') => {
                if let Some((choice, _)) = THEME_CHOICES.get(selected) {
                    self.choose_theme(*choice);
                }
            }
            _ => {}
        }
        self.overlay = Overlay::Settings(selected);
    }

    /// 画面で選んだ配色はすぐに使い、保存する。環境変数 TREV_THEME より優先する。
    fn choose_theme(&mut self, choice: ThemeChoice) {
        self.settings.theme = choice;
        self.diff_theme = match choice {
            ThemeChoice::Dark => intraline::DiffTheme::Dark,
            ThemeChoice::Light => intraline::DiffTheme::Light,
            ThemeChoice::Auto => match intraline::DiffTheme::from_terminal() {
                Some(theme) => theme,
                None => {
                    self.error = Some("端末の背景色を取得できなかったため、ダークで表示します".into());
                    intraline::DiffTheme::Dark
                }
            },
        };
        if let Err(error) = crate::paths::save_json(&self.settings_path, &self.settings) {
            self.error = Some(format!("設定を保存できません: {error:#}"));
        }
    }

    pub(super) fn draw_settings(&self, frame: &mut Frame, selected: usize) {
        let area = popup(frame.area(), 70, 50);
        frame.render_widget(Clear, area);
        let block = panel("設定", true);
        let inner = block.inner(area).inner(Margin::new(1, 0));
        frame.render_widget(block, area);
        let [heading, list, _, footer] = Layout::vertical([
            Constraint::Length(2),
            Constraint::Length(THEME_CHOICES.len() as u16),
            Constraint::Min(0),
            Constraint::Length(1),
        ])
        .areas(inner);
        let title = Style::default().fg(Color::LightYellow).add_modifier(Modifier::BOLD);
        frame.render_widget(
            Paragraph::new(vec![
                Line::styled("配色（差分の背景とシンタックスハイライト）", title),
                Line::default(),
            ]),
            heading,
        );
        let mut items = Vec::new();
        for (choice, label) in THEME_CHOICES {
            let mark = if choice == self.settings.theme { "(•)" } else { "( )" };
            items.push(ListItem::new(format!("{mark} {label}")));
        }
        let mut state = ListState::default().with_selected(Some(selected));
        frame.render_stateful_widget(
            List::new(items).highlight_style(selected_style()),
            list,
            &mut state,
        );
        self.register_list_rows(list, 0, THEME_CHOICES.len());
        self.draw_click_buttons(frame, footer, &[("閉じる", MouseAction::Key(KeyCode::Esc))]);
        if footer.width >= 40 {
            let controls = Rect::new(footer.x + 10, footer.y, footer.width - 10, footer.height);
            frame.render_widget(
                Paragraph::new("j/k・↑↓:選ぶ  Enter:決定  Esc:閉じる")
                    .style(Style::default().fg(Color::Gray)),
                controls,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choosing_a_theme_applies_it_and_saves_it_for_the_next_launch() {
        let (_fixture, mut app) = super::super::tests::app();
        app.focus = Focus::Files;
        super::super::tests::press(&mut app, KeyCode::Char('S'));
        assert!(matches!(app.overlay, Overlay::Settings(0)));
        super::super::tests::press(&mut app, KeyCode::Down);
        super::super::tests::press(&mut app, KeyCode::Down);
        super::super::tests::press(&mut app, KeyCode::Enter);
        assert!(app.diff_theme == intraline::DiffTheme::Light);
        assert!(matches!(app.overlay, Overlay::Settings(2)));
        assert_eq!(Settings::load(&app.settings_path).theme, ThemeChoice::Light);

        super::super::tests::press(&mut app, KeyCode::Up);
        super::super::tests::press(&mut app, KeyCode::Enter);
        assert!(app.diff_theme == intraline::DiffTheme::Dark);
        assert_eq!(Settings::load(&app.settings_path).theme, ThemeChoice::Dark);

        super::super::tests::press(&mut app, KeyCode::Esc);
        assert!(matches!(app.overlay, Overlay::None));
        // 右ペインを操作中でも開ける
        app.focus = Focus::Diff;
        super::super::tests::press(&mut app, KeyCode::Char('S'));
        assert!(matches!(app.overlay, Overlay::Settings(1)));
    }

    #[test]
    fn broken_or_missing_settings_fall_back_to_auto() {
        let (_fixture, app) = super::super::tests::app();
        let path = app.settings_path.clone();
        assert_eq!(Settings::load(&path).theme, ThemeChoice::Auto);
        std::fs::write(&path, "{not json").unwrap();
        assert_eq!(Settings::load(&path).theme, ThemeChoice::Auto);
    }
}
