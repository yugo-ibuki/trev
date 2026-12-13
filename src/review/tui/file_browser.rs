//! Non-modal tree of the files in the comparison's head commit.
use super::{
    file_tree::{horizontal_action, FileTree, HorizontalAction},
    *,
};
use crate::review::all_files;

#[derive(Default)]
pub(super) struct FileBrowser {
    pub(super) active: bool,
    pub(super) query: String,
    caret: SearchCaret,
    pub(super) editing: bool,
    diff_collapsed: HashSet<String>,
    head: Option<String>,
    paths: Vec<String>,
    tree: FileTree,
    rows: Vec<TreeRow>,
    collapsed: HashSet<String>,
    selected: usize,
    paths_job: Option<Job<Vec<String>>>,
    ignored_job: Option<Job<Vec<String>>>,
    ignored: HashSet<String>,
    ignored_dirs: HashSet<String>,
    source_job: Option<(String, bool, Job<String>)>,
    requested_source: Option<(String, u32)>,
    tab_position: Option<file_tabs::TabPosition>,
    pending_reveal: Option<(String, Option<u32>)>,
    error: Option<String>,
}

impl FileBrowser {
    fn select_path(&mut self, index: usize) {
        if self.query.is_empty() {
            let path = &self.paths[index];
            for (separator, _) in path.match_indices('/') {
                self.collapsed.remove(&path[..separator]);
            }
            self.rebuild_rows();
        }
        if let Some(row) = self
            .rows
            .iter()
            .position(|row| matches!(row, TreeRow::File { index: i, .. } if *i == index))
        {
            self.selected = row;
        }
    }

    fn install_ignored(&mut self, paths: Vec<String>) {
        let selected = self.rows.get(self.selected).map(|row| match row {
            TreeRow::Dir { key, .. } => (true, key.clone()),
            TreeRow::File { index, .. } => (false, self.paths[*index].clone()),
        });
        let previous_folders = self.tree.folders();
        self.paths.retain(|path| !self.ignored.contains(path));
        let tracked: HashSet<&str> = self.paths.iter().map(String::as_str).collect();
        let parents = |path: &str| {
            path.match_indices('/')
                .map(|(end, _)| path[..end].to_owned())
                .collect::<Vec<_>>()
        };
        let tracked_dirs: HashSet<_> = tracked.iter().flat_map(|path| parents(path)).collect();
        self.ignored = paths
            .into_iter()
            .filter(|path| !tracked.contains(path.as_str()))
            .collect();
        self.ignored_dirs = self
            .ignored
            .iter()
            .flat_map(|path| parents(path))
            .filter(|dir| !tracked_dirs.contains(dir))
            .collect();
        self.paths.extend(self.ignored.iter().cloned());
        self.paths.sort_unstable();
        self.tree = FileTree::new(self.paths.iter().map(String::as_str).enumerate());
        self.collapsed
            .extend(self.tree.folders().difference(&previous_folders).cloned());
        self.rebuild_rows();
        let restored = selected.and_then(|(is_dir, path)| {
            self.rows.iter().position(|row| match row {
                TreeRow::Dir { key, .. } => is_dir && *key == path,
                TreeRow::File { index, .. } => !is_dir && self.paths[*index] == path,
            })
        });
        self.selected =
            restored.unwrap_or_else(|| self.selected.min(self.rows.len().saturating_sub(1)));
    }

    fn is_ignored_row(&self, row: &TreeRow) -> bool {
        match row {
            TreeRow::Dir { key, .. } => self.ignored_dirs.contains(key),
            TreeRow::File { index, .. } => self.ignored.contains(&self.paths[*index]),
        }
    }

    fn rebuild_rows(&mut self) {
        if self.query.is_empty() {
            self.rows = self.tree.rows(&self.collapsed);
        } else {
            let query = self.query.to_lowercase();
            self.rows = self
                .paths
                .iter()
                .enumerate()
                .filter_map(|(index, path)| {
                    clean(path)
                        .to_lowercase()
                        .contains(&query)
                        .then_some(TreeRow::File { depth: 0, index })
                })
                .collect();
        }
    }
}

impl App {
    pub(super) fn start_path_filter(&mut self) {
        self.focus = Focus::Files;
        self.file_browser.editing = true;
    }

    pub(super) fn path_filter_key(&mut self, key: KeyEvent) {
        let current = self.current();
        let browser = &mut self.file_browser;
        let was_empty = browser.query.is_empty();
        match key.code {
            KeyCode::Enter | KeyCode::Esc => {
                browser.editing = false;
                return;
            }
            _ => {
                if !browser.caret.edit(&mut browser.query, key, 4096) {
                    return;
                }
            }
        }
        if was_empty != browser.query.is_empty() {
            std::mem::swap(&mut self.collapsed, &mut browser.diff_collapsed);
        }
        browser.selected = 0;
        browser.rebuild_rows();
        if browser.active {
            self.preview_browser_selection();
        } else {
            self.selected = current
                .and_then(|index| self.visible().iter().position(|&i| i == index))
                .unwrap_or(0);
            self.folder = None;
            if self.current() != current {
                self.reset_position();
            }
            self.reconcile_tree();
        }
    }

    pub(super) fn draw_path_filter(&self, frame: &mut Frame, area: Rect) -> Rect {
        let browser = &self.file_browser;
        if !browser.editing && browser.query.is_empty() {
            return area;
        }
        let [filter, tree] =
            Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(area);
        let hint = if browser.editing {
            "  Enter:確定"
        } else {
            "  p:編集"
        };
        draw_search_input(
            frame,
            filter,
            "パス: ",
            &browser.query,
            browser.editing.then_some(browser.caret),
            hint,
            Style::default().fg(Color::Cyan),
        );
        if matches!(self.overlay, Overlay::None) || self.browser_source() {
            self.register_click(filter, MouseAction::PathFilter);
        }
        tree
    }

    pub(super) fn browser_source(&self) -> bool {
        matches!(&self.overlay, Overlay::Source(source) if source.from_browser)
    }

    pub(super) fn toggle_file_browser(&mut self) {
        let current = self.current();
        let browser = &mut self.file_browser;
        browser.active = !browser.active;
        browser.requested_source = None;
        browser.editing = false;
        if browser.active {
            self.ensure_browser_paths();
            self.start_ignored_paths();
        }
        if self.browser_source() {
            self.overlay = Overlay::None;
        }
        let visible = self.visible();
        self.selected = current
            .and_then(|current| visible.iter().position(|&i| i == current))
            .unwrap_or(0);
        if self.current() != current {
            self.reset_position();
        }
        self.reconcile_tree();
        self.focus = Focus::Files;
        if self.file_browser.active {
            self.preview_browser_selection();
        }
    }

    fn ensure_browser_paths(&mut self) {
        let browser = &self.file_browser;
        if browser.head.as_ref() != Some(&self.comparison.head_commit) || browser.error.is_some() {
            let repository = self.repository_copy();
            let head = self.comparison.head_commit.clone();
            let revision = head.clone();
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(
                    all_files::list_paths(&repository, &revision).map_err(|e| format!("{e:#}")),
                );
            });
            self.file_browser = FileBrowser {
                active: self.file_browser.active,
                head: Some(head),
                paths_job: Some(rx),
                query: std::mem::take(&mut self.file_browser.query),
                caret: self.file_browser.caret,
                diff_collapsed: std::mem::take(&mut self.file_browser.diff_collapsed),
                ..Default::default()
            };
        }
    }

    fn start_ignored_paths(&mut self) {
        if self.file_browser.ignored_job.is_some() {
            return;
        }
        let repository = self.repository_copy();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(
                repository
                    .ignored_paths()
                    .map_err(|error| format!("{error:#}")),
            );
        });
        self.file_browser.ignored_job = Some(rx);
    }

    pub(super) fn request_browser_reveal(&mut self, commit: &str, path: &str, line: u32) -> bool {
        self.ensure_browser_paths();
        let line =
            (commit == self.comparison.head_commit && !self.comparison.worktree).then_some(line);
        if self.file_browser.paths_job.is_some() {
            self.file_browser.pending_reveal = Some((path.to_owned(), line));
            false
        } else if self.reveal_in_browser(path, line, false) {
            self.pin_browser_file();
            true
        } else {
            false
        }
    }

    pub(super) fn browser_reveal_pending(&self) -> bool {
        self.file_browser.pending_reveal.is_some()
    }

    pub(super) fn cancel_browser_reveal(&mut self) {
        self.file_browser.pending_reveal = None;
    }

    fn reveal_in_browser(&mut self, path: &str, line: Option<u32>, allow_ignored: bool) -> bool {
        let browser = &self.file_browser;
        let ignored = browser.ignored.contains(path);
        let index = browser.paths.iter().position(|candidate| candidate == path);
        let Some(index) = index.filter(|_| allow_ignored || !ignored) else {
            self.error = Some(format!("比較先の全ファイルにありません: {}", clean(path)));
            return false;
        };
        if !browser.active {
            self.start_ignored_paths();
        }
        self.clear_browser_filter_if_hidden(path);
        let browser = &mut self.file_browser;
        browser.active = true;
        browser.editing = false;
        browser.select_path(index);
        self.overlay = Overlay::None;
        self.focus = Focus::Diff;
        self.file_browser.requested_source = None;
        self.file_browser.tab_position = None;
        if ignored {
            self.file_browser.requested_source = Some((path.to_owned(), 1));
            self.start_browser_source();
        } else if line.is_some() && self.open_all_files_diff(path, line) {
            self.cursor = cursor::CodeCursor::at_row(self.diff_offset);
        } else if !self.open_all_files_diff(path, None) {
            self.file_browser.requested_source = Some((path.to_owned(), line.unwrap_or(1)));
            self.start_browser_source();
        }
        true
    }

    fn clear_browser_filter_if_hidden(&mut self, path: &str) {
        let browser = &mut self.file_browser;
        if !browser.query.is_empty()
            && !clean(path)
                .to_lowercase()
                .contains(&browser.query.to_lowercase())
        {
            browser.query.clear();
            browser.caret = SearchCaret::default();
            std::mem::swap(&mut self.collapsed, &mut browser.diff_collapsed);
            browser.rebuild_rows();
        }
    }

    pub(super) fn target_diff_in_filer(&mut self) {
        let Some(index) = self.current() else { return };
        let file = &self.comparison.files[index];
        let path = file.path().to_owned();
        let deleted = file.status == 'D';
        if self.file_browser.active && !deleted {
            self.ensure_browser_paths();
            if self.file_browser.paths_job.is_some() {
                self.focus = Focus::Files;
                return;
            }
            if self.file_browser.paths.iter().any(|p| p == &path) {
                self.clear_browser_filter_if_hidden(&path);
                if let Some(pos) = self.file_browser.paths.iter().position(|p| p == &path) {
                    self.file_browser.select_path(pos);
                }
                self.focus = Focus::Files;
                return;
            }
        }
        self.file_browser.active = false;
        self.clear_browser_filter_if_hidden(&path);
        if self.only_unviewed
            && self
                .viewed
                .is_viewed(&self.comparison, &self.comparison.files[index])
        {
            self.only_unviewed = false;
        }
        if let Some(selected) = self.visible().iter().position(|&i| i == index) {
            self.selected = selected;
        }
        self.reveal_file(index);
        self.focus = Focus::Files;
    }

    pub(super) fn target_browser_source_in_filer(&mut self, path: &str) {
        self.ensure_browser_paths();
        self.file_browser.active = true;
        self.clear_browser_filter_if_hidden(path);
        if let Some(pos) = self.file_browser.paths.iter().position(|p| p == path) {
            self.file_browser.select_path(pos);
        }
        self.focus = Focus::Files;
    }

    pub(super) fn draw_filer_target_button(&self, frame: &mut Frame, area: Rect) {
        let active_pane = matches!(self.overlay, Overlay::None) || self.inline_code();
        let has_open_file = matches!(self.overlay, Overlay::Source(_)) || self.current().is_some();
        if !active_pane || !has_open_file || area.height == 0 {
            return;
        }
        let label = Span::styled("[位置]", Style::default().fg(Color::Cyan));
        let width = label.width() as u16;
        if area.width < width + 4 {
            return;
        }
        let button = Rect::new(area.right().saturating_sub(width + 1), area.y, width, 1);
        self.register_click(button, MouseAction::RevealInBrowser);
        frame.render_widget(Paragraph::new(label), button);
    }

    pub(super) fn reveal_diff_tab(&mut self, index: usize) {
        self.file_browser.requested_source = None;
        self.file_browser.tab_position = None;
        let file = &self.comparison.files[index];
        if file.status == 'D' {
            self.file_browser.active = false;
        }
        // A tab stays reachable even when a filter in the file list would hide it.
        let path = file.path().to_owned();
        self.clear_browser_filter_if_hidden(&path);
        if !self.file_browser.active
            && self
                .viewed
                .is_viewed(&self.comparison, &self.comparison.files[index])
        {
            self.only_unviewed = false;
        }
        if let Some(selected) = self.visible().iter().position(|&file| file == index) {
            self.selected = selected;
            self.reveal_file(index);
            if self.file_browser.active {
                self.reveal_current_in_browser();
            }
        }
    }

    pub(super) fn open_browser_source_tab(
        &mut self,
        path: &str,
        position: file_tabs::TabPosition,
    ) -> bool {
        if self.reveal_in_browser(path, None, true) {
            self.file_browser.tab_position = Some(position);
            true
        } else {
            false
        }
    }

    fn pin_browser_file(&mut self) {
        let target = if let Some((path, _)) = &self.file_browser.requested_source {
            Some(file_tabs::Target::Source(path.clone()))
        } else if let Overlay::Source(source) = &self.overlay {
            Some(file_tabs::Target::Source(source.path.clone()))
        } else {
            self.current().map(file_tabs::Target::Diff)
        };
        if let Some(target) = target {
            self.pin_file_tab(target);
        }
    }

    pub(super) fn refresh_file_browser(&mut self) {
        if self.file_browser.active
            && self.file_browser.head.as_ref() != Some(&self.comparison.head_commit)
        {
            self.file_browser.active = false;
            self.toggle_file_browser();
        }
    }

    pub(super) fn poll_file_browser(&mut self) -> bool {
        let browser = &mut self.file_browser;
        let mut changed = false;
        if let Some(result) = browser.paths_job.as_ref().and_then(job_result) {
            browser.paths_job = None;
            match result {
                Ok(paths) => {
                    browser.tree = FileTree::new(paths.iter().map(String::as_str).enumerate());
                    browser.paths = paths;
                    browser.collapsed = browser.tree.folders();
                    browser.rebuild_rows();
                }
                Err(error) => {
                    browser.error = Some(format!("ファイル一覧を読み込めません: {error}"))
                }
            }
            changed = true;
            if let Some((path, line)) = browser.pending_reveal.take() {
                if let Some(error) = &browser.error {
                    self.error = Some(error.clone());
                } else if self.reveal_in_browser(&path, line, false) {
                    self.pin_browser_file();
                }
            } else if browser.active {
                self.reveal_current_in_browser();
                self.preview_browser_selection();
            }
        }
        if self.file_browser.paths_job.is_none() {
            let browser = &mut self.file_browser;
            if let Some(result) = browser.ignored_job.as_ref().and_then(job_result) {
                browser.ignored_job = None;
                match result {
                    Ok(paths) => {
                        browser.install_ignored(paths);
                        changed = true;
                    }
                    Err(error) if browser.active => {
                        self.error =
                            Some(format!("Git の無視ファイル一覧を表示できません: {error}"));
                        changed = true;
                    }
                    Err(_) => {}
                }
            }
        }
        if self.file_browser.active
            && (matches!(self.overlay, Overlay::None) || self.browser_source())
        {
            let browser = &mut self.file_browser;
            if let Some(result) = browser
                .source_job
                .as_ref()
                .and_then(|(_, _, job)| job_result(job))
            {
                let (path, ignored, _) = browser.source_job.take().unwrap();
                if browser
                    .requested_source
                    .as_ref()
                    .is_some_and(|(requested, _)| *requested == path)
                {
                    let (_, line) = browser.requested_source.take().unwrap();
                    match result {
                        Ok(text) => {
                            let commit = if ignored {
                                String::new()
                            } else {
                                self.comparison.head_commit.clone()
                            };
                            let mut source = Source::new(commit, path, line, text);
                            source.from_browser = true;
                            if let Some(position) = browser.tab_position.take() {
                                position.restore_source(&mut source);
                            }
                            self.overlay = Overlay::Source(source);
                        }
                        Err(error) => self.error = Some(format!("ソースを開けません: {error}")),
                    }
                    changed = true;
                }
            }
            self.start_browser_source();
        }
        changed
    }

    pub(super) fn file_browser_key(&mut self, key: KeyCode) -> bool {
        let browser = &mut self.file_browser;
        let count = browser.rows.len();
        let previous = browser.selected;
        match key {
            KeyCode::Enter => {
                self.open_browser_row(previous, Focus::Diff);
                if self.focus == Focus::Diff {
                    self.pin_browser_file();
                }
            }
            KeyCode::Left | KeyCode::Right | KeyCode::Char('h' | 'l') => {
                let right = matches!(key, KeyCode::Right | KeyCode::Char('l'));
                match horizontal_action(&browser.rows, previous, &browser.collapsed, right) {
                    Some(HorizontalAction::Select(row)) => browser.selected = row,
                    Some(HorizontalAction::SetCollapsed(collapsed)) => {
                        if let Some(TreeRow::Dir { key, .. }) = browser.rows.get(previous) {
                            if collapsed {
                                browser.collapsed.insert(key.clone());
                            } else {
                                browser.collapsed.remove(key);
                            }
                            browser.rebuild_rows();
                        }
                    }
                    None => {}
                }
            }
            KeyCode::Down | KeyCode::Char('j') => browser.selected = shifted(previous, 1, count),
            KeyCode::Up | KeyCode::Char('k') => browser.selected = shifted(previous, -1, count),
            KeyCode::Home => browser.selected = 0,
            KeyCode::End => browser.selected = count.saturating_sub(1),
            KeyCode::PageUp => {
                browser.selected = shifted(
                    previous,
                    -(self.mouse_panes[0].height.saturating_sub(2).max(1) as isize),
                    count,
                )
            }
            KeyCode::PageDown => {
                browser.selected = shifted(
                    previous,
                    self.mouse_panes[0].height.saturating_sub(2).max(1) as isize,
                    count,
                )
            }
            // Review markers and the unreviewed filter are for the diff list.
            KeyCode::Char(' ' | 'u') => {}
            _ => return false,
        }
        if self.file_browser.selected != previous {
            self.preview_browser_selection();
        }
        true
    }

    pub(super) fn open_browser_row(&mut self, row: usize, focus: Focus) {
        self.error = None;
        let browser = &mut self.file_browser;
        let Some(entry) = browser.rows.get(row) else {
            return;
        };
        browser.selected = row;
        self.focus = Focus::Files;
        match entry {
            TreeRow::Dir { key, .. } => {
                if !browser.collapsed.remove(key) {
                    browser.collapsed.insert(key.clone());
                }
                browser.rebuild_rows();
            }
            TreeRow::File { .. } => self.focus = focus,
        }
        self.show_browser_selection(focus == Focus::Diff);
    }

    fn reveal_current_in_browser(&mut self) {
        let Some(file) = self.current().map(|i| &self.comparison.files[i]) else {
            return;
        };
        if file.status == 'D' {
            return;
        }
        let path = &file.new_path;
        let browser = &mut self.file_browser;
        let Some(index) = browser.paths.iter().position(|p| p == path) else {
            return;
        };
        browser.select_path(index);
    }

    fn preview_browser_selection(&mut self) {
        self.show_browser_selection(false);
    }

    fn show_browser_selection(&mut self, open_ignored: bool) {
        let browser = &mut self.file_browser;
        browser.requested_source = None;
        browser.tab_position = None;
        let Some(TreeRow::File { index, .. }) = browser.rows.get(browser.selected) else {
            return;
        };
        let path = browser.paths[*index].clone();
        if matches!(&self.overlay, Overlay::Source(source) if source.from_browser && source.path == path)
        {
            return;
        }
        if !matches!(self.overlay, Overlay::None) && !self.browser_source() {
            return;
        }
        if self.file_browser.ignored.contains(&path) {
            if open_ignored {
                self.file_browser.requested_source = Some((path, 1));
                self.start_browser_source();
            } else if matches!(&self.overlay, Overlay::Source(source) if source.is_ignored_local())
            {
                self.overlay = Overlay::None;
            }
            return;
        }
        if matches!(self.overlay, Overlay::None)
            && self.current().is_some_and(|i| {
                let file = &self.comparison.files[i];
                file.status != 'D' && file.new_path == path
            })
        {
            return;
        }
        if self.open_all_files_diff(&path, None) {
            self.overlay = Overlay::None;
        } else {
            self.file_browser.requested_source = Some((path, 1));
            self.start_browser_source();
        }
    }

    fn start_browser_source(&mut self) {
        if self.file_browser.source_job.is_some() {
            return;
        }
        let Some((path, _)) = self.file_browser.requested_source.clone() else {
            return;
        };
        let repository = self.repository_copy();
        let head = self.comparison.head_commit.clone();
        let worker_path = path.clone();
        let ignored = self.file_browser.ignored.contains(&path);
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let result = if ignored {
                repository.local_file_text(&worker_path)
            } else {
                repository.file_text(&head, &worker_path)
            };
            let _ = tx.send(result.map_err(|e| format!("{e:#}")));
        });
        self.file_browser.source_job = Some((path, ignored, rx));
    }

    pub(super) fn draw_file_browser(&self, frame: &mut Frame, area: Rect) {
        let browser = &self.file_browser;
        let focused = self.focus == Focus::Files;
        let block = panel(
            if focused {
                "全ファイル [操作中]"
            } else {
                "全ファイル"
            },
            focused,
        );
        let inner = block.inner(area);
        frame.render_widget(block, area);
        self.draw_filer_target_button(frame, area);
        let message = if browser.paths_job.is_some() {
            Some("読み込み中…")
        } else if let Some(error) = &browser.error {
            Some(error.as_str())
        } else if browser.rows.is_empty() {
            Some(if browser.query.is_empty() {
                "ファイルはありません"
            } else {
                "一致するパスはありません"
            })
        } else {
            None
        };
        if let Some(message) = message {
            frame.render_widget(
                Paragraph::new(clean(message)).wrap(Wrap { trim: false }),
                inner,
            );
            return;
        }
        let height = usize::from(inner.height);
        let start = browser
            .selected
            .saturating_sub(height / 2)
            .min(browser.rows.len().saturating_sub(height));
        let items: Vec<_> = browser
            .rows
            .iter()
            .skip(start)
            .take(height)
            .map(|row| {
                let (depth, label) = match row {
                    TreeRow::Dir { depth, key, label } => (
                        *depth,
                        Span::raw(format!(
                            "{} {}/",
                            if browser.collapsed.contains(key) {
                                "▸"
                            } else {
                                "▾"
                            },
                            clean(label)
                        )),
                    ),
                    TreeRow::File { depth, index } => {
                        let path = &browser.paths[*index];
                        let text = if browser.query.is_empty() {
                            clean(path.rsplit('/').next().unwrap_or_default())
                        } else {
                            clean(path)
                        };
                        // ファイル名は種類（コード・テスト・ドキュメント）で色を分ける
                        let style = super::file_kind::file_name_style(path);
                        (*depth, Span::styled(text, style))
                    }
                };
                let label = if browser.is_ignored_row(row) {
                    label.style(Style::default().fg(Color::Red))
                } else {
                    label
                };
                let indent = depth
                    .saturating_mul(2)
                    .min(usize::from(inner.width.saturating_sub(10)));
                ListItem::new(Line::from(vec![Span::raw(" ".repeat(indent)), label]))
            })
            .collect();
        if matches!(self.overlay, Overlay::None) || self.inline_code() {
            for (row, _) in items.iter().enumerate() {
                self.register_click(
                    Rect::new(inner.x, inner.y + row as u16, inner.width, 1),
                    MouseAction::BrowserRow(start + row),
                );
            }
        }
        let mut state = ListState::default().with_selected(Some(browser.selected - start));
        let selection = if browser
            .rows
            .get(browser.selected)
            .is_some_and(|row| browser.is_ignored_row(row))
        {
            Style::default()
                .fg(Color::Rgb(255, 132, 140))
                .bg(Color::Rgb(69, 30, 37))
                .add_modifier(Modifier::BOLD)
        } else {
            selected_style()
        };
        frame.render_stateful_widget(
            List::new(items).highlight_style(selection),
            inner,
            &mut state,
        );
    }

    pub(super) fn browser_selected_ignored_file(&self) -> bool {
        let browser = &self.file_browser;
        matches!(browser.rows.get(browser.selected), Some(TreeRow::File { index, .. })
            if browser.active && browser.ignored.contains(&browser.paths[*index]))
    }

    /// 全ファイルの一覧で選んでいるファイルかフォルダのパス
    pub(super) fn browser_selected_path(&self) -> Option<String> {
        let browser = &self.file_browser;
        match browser.rows.get(browser.selected)? {
            TreeRow::File { index, .. } => browser.paths.get(*index).cloned(),
            TreeRow::Dir { key, .. } => Some(key.clone()),
        }
    }

    pub(super) fn browser_loading_source(&self) -> bool {
        self.file_browser.requested_source.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{app, press};
    use super::*;
    use ratatui::backend::TestBackend;

    #[test]
    fn toggling_keeps_the_tree_in_the_left_pane_and_jk_navigates_it() {
        let (_fixture, mut app) = app();
        app.focus = Focus::Files;
        app.selected = 1; // Start on a diff not present in the test's head listing.
        press(&mut app, KeyCode::Char('f'));
        assert!(app.file_browser.active);
        assert!(matches!(app.overlay, Overlay::None));

        let (tx, rx) = mpsc::channel();
        app.file_browser.paths_job = Some(rx);
        tx.send(Ok(vec!["a.rs".into(), "src/plain.txt".into()]))
            .unwrap();
        assert!(app.poll_file_browser());
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.file_browser.rows.len(), 3);
        press(&mut app, KeyCode::Char('j'));
        assert_eq!(app.file_browser.selected, 1);
        press(&mut app, KeyCode::Char('k'));
        assert_eq!(app.file_browser.selected, 0);

        let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
        let buffer = terminal.draw(|frame| app.draw(frame)).unwrap().buffer;
        let pane = app.mouse_panes[0];
        assert!(matches!(
            app.mouse_control_at(pane.x + 1, pane.y + 2),
            Some(MouseAction::BrowserRow(1))
        ));
        let text: String = buffer
            .content
            .iter()
            .flat_map(|cell| cell.symbol().chars())
            .filter(|c| !c.is_whitespace())
            .collect();
        assert!(text.contains("[差分]"));
        press(&mut app, KeyCode::Char('f'));
        assert!(!app.file_browser.active);
        assert!(matches!(app.overlay, Overlay::None));
        press(&mut app, KeyCode::Char('f'));
        assert_eq!(app.file_browser.rows.len(), 3);
    }

    #[test]
    fn path_filter_stays_inline_and_is_shared_between_file_list_modes() {
        let (_fixture, mut app) = app();
        app.focus = Focus::Files;
        press(&mut app, KeyCode::Char('p'));
        for c in "B.RS".chars() {
            press(&mut app, KeyCode::Char(c));
        }
        let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
        let buffer = terminal.draw(|frame| app.draw(frame)).unwrap().buffer;
        let text: String = buffer
            .content
            .iter()
            .flat_map(|cell| cell.symbol().chars())
            .filter(|c| !c.is_whitespace())
            .collect();
        assert!(text.contains("パス:B.RS"));
        assert!(text.contains("[差分]b.rs"));
        assert!(app.file_browser.editing);
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.visible(), vec![1]);

        press(&mut app, KeyCode::Char('f'));
        let (tx, rx) = mpsc::channel();
        app.file_browser.paths_job = Some(rx);
        tx.send(Ok(vec!["a.rs".into(), "b.rs".into(), "src/b.rs".into()]))
            .unwrap();
        assert!(app.poll_file_browser());
        assert_eq!(app.file_browser.rows.len(), 2);
        assert!(matches!(app.overlay, Overlay::None));
        press(&mut app, KeyCode::Char('f'));
        assert_eq!(app.visible(), vec![1]);
        assert_eq!(app.file_browser.query, "B.RS");

        press(&mut app, KeyCode::Char('p'));
        assert!(!app.key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL)));
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.visible(), vec![0, 1, 2]);
    }

    #[test]
    fn revealing_a_result_waits_for_the_tree_and_opens_its_diff() {
        let (_fixture, mut app) = app();
        app.comparison.files[1].new_path = "src/nested/target.rs".into();
        app.file_browser.query = "a.rs".into();
        assert!(!app.request_browser_reveal("headcommit", "src/nested/target.rs", 13));
        assert!(!app.file_browser.active);
        let (tx, rx) = mpsc::channel();
        app.file_browser.paths_job = Some(rx);
        tx.send(Ok(vec!["a.rs".into(), "src/nested/target.rs".into()]))
            .unwrap();

        assert!(app.poll_file_browser());
        let browser = &app.file_browser;
        assert!(browser.active && browser.query.is_empty());
        assert!(!browser.collapsed.contains("src"));
        assert!(!browser.collapsed.contains("src/nested"));
        assert!(matches!(
            browser.rows[browser.selected],
            TreeRow::File { index: 1, .. }
        ));
        assert_eq!(app.current(), Some(1));
        assert_eq!(app.diff_offset, 2);
        assert!(matches!(app.overlay, Overlay::None));
        assert!(app.focus == Focus::Diff);
        press(&mut app, KeyCode::Tab);
        assert!(app.focus == Focus::Files);
    }

    #[test]
    fn revealing_an_unchanged_result_opens_normal_browser_source_at_the_hit() {
        let (_fixture, mut app) = app();
        let (tx, rx) = mpsc::channel();
        app.file_browser.head = Some("headcommit".into());
        app.file_browser.paths_job = Some(rx);
        tx.send(Ok(vec!["src/plain.txt".into()])).unwrap();
        assert!(app.poll_file_browser());
        assert!(app.request_browser_reveal("headcommit", "src/plain.txt", 2));
        let (tx, rx) = mpsc::channel();
        app.file_browser.source_job = Some(("src/plain.txt".into(), false, rx));
        tx.send(Ok("first\nsecond\nthird".into())).unwrap();
        assert!(app.poll_file_browser());
        assert!(matches!(&app.overlay, Overlay::Source(s) if s.from_browser
            && s.symbols.is_none() && s.path == "src/plain.txt" && s.matched == 1));
        assert!(app.focus == Focus::Diff);
    }

    #[test]
    fn an_unchanged_source_tab_reopens_and_restores_its_scroll() {
        let (_fixture, mut app) = app();
        app.focus = Focus::Files;
        press(&mut app, KeyCode::Enter); // a.rs, tab 0
        let (tx, rx) = mpsc::channel();
        app.file_browser.head = Some("headcommit".into());
        app.file_browser.paths_job = Some(rx);
        tx.send(Ok(vec!["a.rs".into(), "plain.txt".into()]))
            .unwrap();
        assert!(app.poll_file_browser());
        assert!(app.request_browser_reveal("headcommit", "plain.txt", 1)); // tab 1
        let finish_source = |app: &mut App| {
            let (tx, rx) = mpsc::channel();
            app.file_browser.source_job = Some(("plain.txt".into(), false, rx));
            tx.send(Ok("first\nsecond\nthird".into())).unwrap();
            assert!(app.poll_file_browser());
        };
        finish_source(&mut app);
        let Overlay::Source(source) = &mut app.overlay else {
            panic!("source tab should be open")
        };
        source.offset = 1;
        source.cursor.position = Some(cursor::Position { row: 1, byte: 0 });
        app.open_file_tab(0);
        assert!(matches!(app.overlay, Overlay::None));
        app.open_file_tab(1);
        finish_source(&mut app);
        assert!(
            matches!(&app.overlay, Overlay::Source(s) if s.from_browser && s.offset == 1 && s.path == "plain.txt")
        );
        press(&mut app, KeyCode::Char(':'));
        for c in "tabc".chars() {
            press(&mut app, KeyCode::Char(c));
        }
        press(&mut app, KeyCode::Enter);
        assert!(matches!(app.overlay, Overlay::None));
        assert_eq!(app.current(), Some(0));
    }

    #[test]
    fn a_missing_result_path_does_not_leave_the_current_screen() {
        let (_fixture, mut app) = app();
        app.file_browser.head = Some("headcommit".into());
        app.overlay = Overlay::Help(0);
        assert!(!app.request_browser_reveal("basecommit", "removed.rs", 2));
        assert!(matches!(app.overlay, Overlay::Help(0)));
        assert!(!app.file_browser.active);
        assert!(app
            .error
            .as_ref()
            .is_some_and(|message| message.contains("removed.rs")));
    }

    #[test]
    fn ignored_paths_use_red_and_open_local_text_only_on_enter() {
        let (_fixture, mut app) = app();
        app.repository.root = app.repository.root.canonicalize().unwrap();
        std::fs::write(app.repository.root.join(".env"), "LOCAL_ONLY=sample\n").unwrap();
        app.file_browser.active = true;
        app.file_browser.paths = vec!["a.rs".into()];
        app.file_browser
            .install_ignored(vec![".env".into(), "cache/entry".into(), "a.rs".into()]);
        assert!(!app.file_browser.ignored.contains("a.rs"));
        assert!(app.file_browser.ignored_dirs.contains("cache"));
        assert!(app.file_browser.collapsed.contains("cache"));
        app.focus = Focus::Files;
        press(&mut app, KeyCode::End);
        let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let buffer = terminal.backend().buffer();
        assert!(buffer
            .content
            .iter()
            .any(|cell| cell.symbol() == "." && cell.fg == Color::Red));

        press(&mut app, KeyCode::Up);
        assert!(app.browser_selected_ignored_file());
        assert!(!app.browser_loading_source());
        assert!(matches!(app.overlay, Overlay::None));
        press(&mut app, KeyCode::Enter);
        let (path, ignored, job) = app.file_browser.source_job.take().unwrap();
        assert!(ignored);
        let loaded = job.recv_timeout(Duration::from_secs(2)).unwrap().unwrap();
        let (tx, rx) = mpsc::channel();
        tx.send(Ok(loaded)).unwrap();
        app.file_browser.source_job = Some((path, ignored, rx));
        assert!(app.poll_file_browser());
        assert!(
            matches!(&app.overlay, Overlay::Source(source) if source.is_ignored_local()
            && source.lines == ["LOCAL_ONLY=sample"])
        );
    }

    #[test]
    fn hl_navigates_the_full_file_tree_and_previews_without_opening_a_tab() {
        let (_fixture, mut app) = app();
        app.focus = Focus::Files;
        app.comparison.files[1].new_path = "src/b.rs".into();
        let browser = &mut app.file_browser;
        browser.active = true;
        browser.paths = vec!["a.rs".into(), "src/b.rs".into()];
        browser.tree = FileTree::new(browser.paths.iter().map(String::as_str).enumerate());
        browser.collapsed = browser.tree.folders();
        browser.rebuild_rows();
        press(&mut app, KeyCode::Char('l'));
        assert!(!app.file_browser.collapsed.contains("src"));
        assert_eq!(app.current(), Some(0));
        press(&mut app, KeyCode::Char('l'));
        assert_eq!(app.current(), Some(1));
        assert_eq!(app.file_browser.selected, 1);
        assert!(app.focus == Focus::Files);
        assert!(!app.has_file_tabs());
        press(&mut app, KeyCode::Char('h'));
        assert_eq!(app.file_browser.selected, 0);
        press(&mut app, KeyCode::Char('h'));
        assert!(app.file_browser.collapsed.contains("src"));
    }

    #[test]
    fn opening_files_keeps_the_tree_available_alongside_diff_or_source() {
        let (_fixture, mut app) = app();
        app.toggle_file_browser();
        let (tx, rx) = mpsc::channel();
        app.file_browser.paths_job = Some(rx);
        tx.send(Ok(vec!["a.rs".into(), "plain.txt".into()]))
            .unwrap();
        assert!(app.poll_file_browser());
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.current(), Some(0));
        assert!(app.focus == Focus::Diff);
        assert!(matches!(app.overlay, Overlay::None));

        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Char('j'));
        assert!(app.browser_loading_source());
        assert!(app.focus == Focus::Files);
        press(&mut app, KeyCode::Enter);
        assert!(app.focus == Focus::Diff);
        let (tx, rx) = mpsc::channel();
        app.file_browser.source_job = Some(("plain.txt".into(), false, rx));
        tx.send(Ok("unchanged file".into())).unwrap();
        assert!(app.poll_file_browser());
        assert!(
            matches!(&app.overlay, Overlay::Source(source) if source.from_browser && source.path == "plain.txt")
        );
        press(&mut app, KeyCode::Tab);
        assert!(app.focus == Focus::Files);
        assert!(app.browser_source());
        press(&mut app, KeyCode::Char('k'));
        assert_eq!(app.file_browser.selected, 0);
        press(&mut app, KeyCode::Enter);
        assert!(matches!(app.overlay, Overlay::None));
        assert!(app.file_browser.active);
    }

    #[test]
    fn ctrl_g_and_target_button_focus_the_open_file_in_the_active_filer() {
        let (_fixture, mut app) = app();
        app.comparison.files[1].old_path = "src/nested/target.rs".into();
        app.comparison.files[1].new_path = "src/nested/target.rs".into();
        app.selected = 1;
        app.focus = Focus::Diff;
        app.collapsed.extend(["src".into(), "src/nested".into()]);
        app.folder = Some("src".into());

        // 差分ツリー表示中: E で開いているファイルのフォルダを展開して左ペインにフォーカスする
        let reveal_key = KeyEvent::new(KeyCode::Char('E'), KeyModifiers::SHIFT);
        assert!(!app.key(reveal_key));
        assert!(app.focus == Focus::Files);
        assert!(app.folder.is_none());
        assert!(!app.collapsed.contains("src"));
        assert!(!app.collapsed.contains("src/nested"));
        assert_eq!(app.current(), Some(1));

        // 左ペインの [位置] ボタンが描画され、クリックで同じターゲット操作が走る
        let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
        app.focus = Focus::Diff;
        app.collapsed.insert("src/nested".into());
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let button = app
            .mouse_targets
            .borrow()
            .iter()
            .find(|(_, action)| *action == MouseAction::RevealInBrowser)
            .map(|(area, _)| *area)
            .expect("target button should be registered on the left pane");
        app.activate_mouse_control(MouseAction::RevealInBrowser);
        assert!(button.width >= 6);
        assert!(app.focus == Focus::Files);
        assert!(!app.collapsed.contains("src/nested"));

        // 全ファイルツリー表示中: 別フォルダに移動・折りたたんだ状態から開いているソースにフォーカスを戻す
        app.file_browser.active = true;
        app.file_browser.head = Some("headcommit".into());
        let (tx, rx) = mpsc::channel();
        app.file_browser.paths_job = Some(rx);
        tx.send(Ok(vec![
            "a.rs".into(),
            "docs/readme.md".into(),
            "src/nested/target.rs".into(),
        ]))
        .unwrap();
        assert!(app.poll_file_browser());
        let mut source = Source::new("headcommit".into(), "docs/readme.md".into(), 1, "hi".into());
        source.from_browser = true;
        app.overlay = Overlay::Source(source);
        app.focus = Focus::Diff;
        app.file_browser.collapsed.insert("docs".into());
        app.file_browser.selected = 0;
        app.file_browser.rebuild_rows();
        assert!(!app.key(reveal_key));
        assert!(app.focus == Focus::Files);
        assert!(!app.file_browser.collapsed.contains("docs"));
        assert_eq!(
            app.browser_selected_path().as_deref(),
            Some("docs/readme.md")
        );
        assert!(matches!(&app.overlay, Overlay::Source(s) if s.from_browser && s.path == "docs/readme.md"));

        // 検索・参照から開いたソースでも E で全ファイルツリーにターゲットできる
        let mut from_search =
            Source::new("headcommit".into(), "docs/readme.md".into(), 1, "hi".into());
        from_search.return_focus = Some(Focus::Diff);
        app.overlay = Overlay::Source(from_search);
        app.file_browser.active = false;
        assert!(!app.key(reveal_key));
        assert!(app.file_browser.active);
        assert_eq!(
            app.browser_selected_path().as_deref(),
            Some("docs/readme.md")
        );
    }
}
