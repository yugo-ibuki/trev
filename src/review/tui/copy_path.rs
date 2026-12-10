//! ファイルやフォルダのパスをクリップボードにコピーする（左ペインの `y`、右ペインの `yp`）。
use super::*;

impl App {
    /// 左ペインでは選んでいるファイルかフォルダ、右ペインでは表示中のファイルのパス。
    fn copy_target_path(&self) -> Option<String> {
        if self.focus == Focus::Files {
            if self.file_browser.active {
                return self.browser_selected_path();
            }
            if let Some(folder) = &self.folder {
                return Some(folder.clone());
            }
        }
        if let Overlay::Source(source) = &self.overlay {
            return Some(source.path.clone());
        }
        let index = self.current()?;
        Some(self.comparison.files[index].path().to_owned())
    }

    pub(super) fn copy_path(&mut self) {
        let Some(path) = self.copy_target_path() else {
            self.error = Some("コピーするファイルがありません".into());
            return;
        };
        match self.set_clipboard(path.clone()) {
            Ok(()) => self.notice = Some(format!("パスをコピーしました: {}", clean(&path))),
            Err(error) => self.error = Some(format!("クリップボードにコピーできません: {error}")),
        }
    }

    fn set_clipboard(&mut self, text: String) -> anyhow::Result<()> {
        if self.clipboard.is_none() {
            self.clipboard = Some(arboard::Clipboard::new()?);
        }
        if let Some(clipboard) = self.clipboard.as_mut() {
            clipboard.set_text(text)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_targets_follow_the_focused_pane() {
        let (_fixture, mut app) = super::super::tests::app();
        app.focus = Focus::Files;
        app.selected = 1;
        assert_eq!(app.copy_target_path().as_deref(), Some("b.rs"));
        app.folder = Some("src".into());
        assert_eq!(app.copy_target_path().as_deref(), Some("src"));
        app.focus = Focus::Diff;
        assert_eq!(app.copy_target_path().as_deref(), Some("b.rs"));
        let source = Source::new("headcommit".into(), "docs/guide.md".into(), 1, String::new());
        app.overlay = Overlay::Source(source);
        assert_eq!(app.copy_target_path().as_deref(), Some("docs/guide.md"));
    }
}
