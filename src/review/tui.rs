//! my-job-tool のタブと選択状態の分離を端末向けに実装する。既存画面は egui 専用のため描画コードは共有しない。
use std::{
    collections::{HashMap, HashSet, VecDeque},
    io::{self, Stdout},
    sync::mpsc::{self, Receiver, TryRecvError},
    time::Duration,
};

use anyhow::{Context, Result};
#[cfg(target_os = "macos")]
use crossterm::event::{
    KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use crossterm::{
    cursor::Show,
    event::{
        self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind,
        KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    },
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{
    backend::CrosstermBackend,
    layout::{Constraint, Direction, Layout, Margin, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph, Tabs, Wrap},
    Frame, Terminal,
};

use super::{
    git::{Comparison, LineChanges, LineKind, RefChoice, Repository},
    highlight::{self, Spans},
    references::{FileReference, ReferenceIndex},
    viewed::ViewedStore,
};

struct Screen {
    terminal: Terminal<CrosstermBackend<Stdout>>,
}

impl Screen {
    fn enter() -> Result<Self> {
        enable_raw_mode().context("端末の入力モードを変更できません")?;
        let mut stdout = io::stdout();
        let enter = (|| -> io::Result<()> {
            execute!(stdout, EnterAlternateScreen)?;
            // Request macOS Command keys without waiting for a capability query.
            #[cfg(target_os = "macos")]
            execute!(
                stdout,
                PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
            )?;
            execute!(stdout, EnableMouseCapture)
        })();
        if let Err(error) = enter {
            Self::leave(&mut stdout);
            let _ = disable_raw_mode();
            return Err(error.into());
        }
        match Terminal::new(CrosstermBackend::new(stdout)) {
            Ok(terminal) => Ok(Self { terminal }),
            Err(error) => {
                Self::leave(&mut io::stdout());
                let _ = disable_raw_mode();
                Err(error.into())
            }
        }
    }

    fn leave(stdout: &mut impl io::Write) {
        // Restore keyboard mode before leaving its alternate-screen stack. Keep cleanup
        // attempts separate so an unsupported command cannot prevent terminal recovery.
        #[cfg(target_os = "macos")]
        let _ = execute!(stdout, PopKeyboardEnhancementFlags);
        let _ = execute!(stdout, DisableMouseCapture, LeaveAlternateScreen, Show);
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        Self::leave(self.terminal.backend_mut());
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Focus {
    Files,
    Diff,
}

enum CodeView {
    Diff,
    FullDiff,
    Source,
    HeadSource,
    LocalIgnored,
}

struct Picker {
    target: usize,
    /// true ならブランチではなく、比較先のブランチのコミットから選ぶ
    commits: bool,
    query: String,
    caret: SearchCaret,
    selected: usize,
    /// 一覧の先頭に出す、今の base / head のままにする項目
    current: [RefChoice; 2],
    /// 選んだ base / head。両方そろったら比較を変える
    picked: [Option<RefChoice>; 2],
}

/// 今の base / head のままにする項目の種類
const CURRENT_CHOICE: &str = "現在";

/// 比較先のブランチの新しい順のコミット。最初は COMMIT_PAGE 件で、
/// 一覧の末尾から ↓ を押すと COMMIT_PAGE 件ずつ COMMIT_LIMIT 件まで読み足す。
#[derive(Default)]
struct CommitList {
    head: String,
    limit: usize,
    choices: Vec<RefChoice>,
}

const COMMIT_PAGE: usize = 10;
const COMMIT_LIMIT: usize = 100;

impl CommitList {
    fn has_more(&self) -> bool {
        self.choices.len() == self.limit && self.limit < COMMIT_LIMIT
    }
}

mod all_files;
mod file_browser;
mod file_tabs;
mod file_tree;
use file_tree::Row as TreeRow;
mod blame;
mod context;
mod copy_path;
mod cursor;
mod file_kind;
mod fold;
mod help;
mod intraline;
mod markdown;
use markdown::MarkdownView;
mod minimap;
mod mouse;
mod mouse_ui;
use mouse_ui::MouseAction;
mod result_preview;
mod search_input;
mod settings;
use search_input::{draw_search_input, SearchCaret};
mod symbols;
use crate::review::symbols::SymbolMode;
use all_files::AllFiles;
use symbols::{SymbolPicker, Symbols};

#[derive(Default)]
struct SourceFind {
    query: String,
    hits: Vec<(usize, usize)>,
    ordinal: usize,
}

struct Source {
    find: Box<SourceFind>,
    commit: String,
    symbols: Option<Box<Symbols>>,
    all_files: Option<Box<AllFiles>>,
    return_focus: Option<Focus>,
    from_browser: bool,
    from_diff: bool,
    path: String,
    lines: Vec<String>,
    offset: usize,
    matched: usize,
    horizontal: u16,
    colors: Option<Vec<Spans>>,
    colors_job: Option<Job<Option<Vec<Spans>>>>,
    cursor: cursor::CodeCursor,
}

/// ソースを開いたとき、目的の行の上に残す行数（周りのコードも見えるようにする）
const SOURCE_CONTEXT_ABOVE: usize = 5;

impl Source {
    fn new(commit: String, path: String, line: u32, text: String) -> Self {
        let lines: Vec<String> = text.lines().map(clean).collect();
        let matched = (line.saturating_sub(1) as usize).min(lines.len().saturating_sub(1));
        let colors_job = if highlight::supports(&path) {
            let worker_path = path.clone();
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(Ok(highlight::source(&worker_path, &text)));
            });
            Some(rx)
        } else {
            None
        };
        Self {
            find: Box::default(),
            commit,
            symbols: None,
            all_files: None,
            return_focus: None,
            from_browser: false,
            from_diff: false,
            path,
            lines,
            offset: matched.saturating_sub(SOURCE_CONTEXT_ABOVE),
            matched,
            horizontal: 0,
            colors: None,
            colors_job,
            cursor: cursor::CodeCursor::at_row(matched),
        }
    }

    fn find_text(&mut self, query: String) {
        *self.find = SourceFind { query, ..Default::default() };
        if !self.find.query.is_empty() {
            for (row, line) in self.lines.iter().enumerate() {
                if let Some(byte) = line.find(&self.find.query) {
                    self.find.hits.push((row, byte));
                }
            }
        }
    }

    fn visit_match(&mut self, backwards: bool, inclusive: bool, height: usize, width: usize) {
        let hits = &self.find.hits;
        if hits.is_empty() { return; }
        let height = height.max(1);
        let visible = self.offset..self.offset.saturating_add(height);
        let start = self.cursor.position.map(|p| p.row)
            .filter(|row| visible.contains(row)).unwrap_or(self.offset);
        let index = if backwards {
            hits.partition_point(|&(r, _)| r < start).checked_sub(1).unwrap_or(hits.len() - 1)
        } else {
            hits.partition_point(|&(r, _)| r < start || (!inclusive && r == start)) % hits.len()
        };
        let (row, byte) = hits[index];
        self.find.ordinal = index + 1;
        if !visible.contains(&row) {
            self.offset = row.saturating_sub(height / 2).min(self.lines.len().saturating_sub(height));
        }
        let column = 8 + Span::raw(&self.lines[row][..byte]).width();
        use ratatui::buffer::CellWidth;
        let glyph_width = Span::raw(&self.lines[row][byte..]).styled_graphemes(Style::default())
            .next().map_or(1, |g| usize::from(g.symbol.cell_width().max(1)));
        let left = usize::from(self.horizontal);
        if column < left || column + glyph_width > left + width {
            self.horizontal = column.saturating_sub(width / 2).min(u16::MAX as usize) as u16;
        }
        self.cursor = cursor::CodeCursor::at_row(row);
        self.cursor.position = Some(cursor::Position { row, byte });
    }

    fn is_ignored_local(&self) -> bool {
        self.from_browser && self.commit.is_empty()
    }

    fn code_view(&self) -> CodeView {
        if self.is_ignored_local() {
            CodeView::LocalIgnored
        } else if self.from_diff {
            CodeView::HeadSource
        } else {
            CodeView::Source
        }
    }
}

enum Overlay {
    SymbolPicker(Box<SymbolPicker>),
    Symbols(Box<Symbols>),
    AllFiles(Box<AllFiles>),
    None,
    Help(u16),
    Search(String),
    SourceSearch(Box<Source>, String),
    /// Vim と同じ `:` のコマンド入力（`:q` で終了）
    Command(String, Option<Box<Source>>),
    Branches(Picker),
    References { tab: usize, selected: usize },
    Source(Source),
    Markdown(Box<MarkdownView>),
    /// 設定画面。値は選んでいる項目の位置
    Settings(usize),
}

type Job<T> = Receiver<std::result::Result<T, String>>;

// Commit identities prevent a completed job from coloring another comparison.
#[derive(Clone, PartialEq, Eq, Hash)]
struct ColorKey {
    base: String,
    head: String,
    path: String,
    digest: String,
}

type DiffColors = Vec<Option<Spans>>;

const DEFAULT_FILE_PANE_PERCENT: u16 = 15;
const MIN_FILE_PANE_WIDTH: u16 = 14;
const FILE_PANE_PERCENT_RANGE: std::ops::RangeInclusive<u16> = 10..=60;

struct App {
    repository: Repository,
    comparison: Comparison,
    viewed: ViewedStore,
    file_browser: file_browser::FileBrowser,
    file_tabs: file_tabs::FileTabs,
    all_files_memory: all_files::AllFilesMemory,
    diff_query_caret: SearchCaret,
    selected: usize,
    only_unviewed: bool,
    collapsed: HashSet<String>,
    folder: Option<String>,
    focus: Focus,
    diff_offset: usize,
    cursor: cursor::CodeCursor,
    horizontal: u16,
    query: String,
    search_position: Option<(usize, usize)>,
    overlay: Overlay,
    error: Option<String>,
    /// コピーしたときなど、うまくいったことを知らせる一言
    notice: Option<String>,
    // Retain the clipboard owner while the TUI runs, including on Linux.
    clipboard: Option<arboard::Clipboard>,
    refs: Vec<RefChoice>,
    refs_job: Option<Job<Vec<RefChoice>>>,
    commits: CommitList,
    indexes: HashMap<String, ReferenceIndex>,
    exclude_test_refs: bool,
    index_job: Option<(String, Job<ReferenceIndex>)>,
    index_error: Option<String>,
    page_height: usize,
    help_max: u16,
    help_page: u16,
    history: blame::History,
    diff_theme: intraline::DiffTheme,
    settings: settings::Settings,
    settings_path: std::path::PathBuf,
    colors: VecDeque<(ColorKey, DiffColors)>,
    result_preview: result_preview::Preview,
    colors_job: Option<(ColorKey, Job<DiffColors>)>,
    code_viewport: std::cell::RefCell<Option<mouse::CodeViewport>>,
    mouse_down: Option<(u16, u16, mouse::MouseHit)>,
    /// 押したあとにコードの上をドラッグして文字を選んだか（離してもクリックとして扱わない）
    mouse_dragged: bool,
    expanded: Option<context::Expanded>,
    context_job: Option<Job<context::Expanded>>,
    head_source_job: Option<(ColorKey, Job<String>)>,
    context_attempt: Option<ColorKey>,
    context_history: HashMap<ColorKey, context::OpenedContext>,
    mouse_targets: std::cell::RefCell<Vec<(Rect, MouseAction)>>,
    mouse_panes: [Rect; 2],
    file_pane_percent: u16,
    exit_requested: bool,
    // 未コミットのみを表示する前の base / head。戻るときに使う。
    worktree_return: Option<(String, String)>,
    // 右ペインで Esc を 1 回押した状態。もう一度 Esc を押すとファイル一覧へ戻る
    esc_armed: bool,
    // 操作ヘルプの検索語と、入力中かどうか
    help_query: String,
    help_caret: SearchCaret,
    help_editing: bool,
    // 変更ファイルをツリーではなく、フルパスの羅列で表示する
    flat_files: bool,
    combined_diff: bool,
}

pub(super) fn run(
    repository: Repository,
    comparison: Comparison,
    viewed: ViewedStore,
) -> Result<()> {
    let no_color = std::env::var("NO_COLOR").is_ok_and(|value| !value.is_empty());
    let settings_path = crate::paths::data_dir().join("review-settings.json");
    let settings = settings::Settings::load(&settings_path);
    let diff_theme = intraline::DiffTheme::detect(settings.theme, no_color);
    let mut app = App {
        repository,
        comparison,
        viewed,
        file_browser: Default::default(),
        file_tabs: Default::default(),
        all_files_memory: Default::default(),
        diff_query_caret: Default::default(),
        selected: 0,
        only_unviewed: false,
        collapsed: HashSet::new(),
        folder: None,
        focus: Focus::Files,
        diff_offset: 0,
        cursor: Default::default(),
        horizontal: 0,
        query: String::new(),
        search_position: None,
        overlay: Overlay::None,
        error: None,
        notice: None,
        clipboard: None,
        refs: Vec::new(),
        refs_job: None,
        commits: Default::default(),
        indexes: HashMap::new(),
        exclude_test_refs: false,
        index_job: None,
        index_error: None,
        page_height: 10,
        help_max: 0,
        help_page: 1,
        history: Default::default(),
        diff_theme,
        settings,
        settings_path,
        colors: VecDeque::new(),
        result_preview: Default::default(),
        colors_job: None,
        code_viewport: Default::default(),
        mouse_down: None,
        mouse_dragged: false,
        expanded: None,
        context_job: None,
        head_source_job: None,
        context_attempt: None,
        context_history: HashMap::new(),
        mouse_targets: Default::default(),
        mouse_panes: Default::default(),
        file_pane_percent: DEFAULT_FILE_PANE_PERCENT,
        exit_requested: false,
        worktree_return: None,
        esc_armed: false,
        help_query: String::new(),
        help_caret: SearchCaret::default(),
        help_editing: false,
        flat_files: false,
        combined_diff: false,
    };
    app.select_first_tree_file();
    let mut screen = Screen::enter()?;
    let mut dirty = true;
    loop {
        dirty |= app.poll_jobs();
        if dirty {
            screen.terminal.draw(|frame| {
                app.draw(frame);
                if no_color {
                    // Crossterm's empty color commands can reset reverse video.
                    for cell in &mut frame.buffer_mut().content {
                        cell.set_fg(Color::Reset).set_bg(Color::Reset);
                    }
                }
            })?;
            dirty = false;
        }
        if event::poll(Duration::from_millis(80))? {
            match event::read()? {
                Event::Key(key) if key.kind != KeyEventKind::Release => {
                    if app.key(key) {
                        break;
                    }
                    dirty = true;
                }
                Event::Mouse(mouse) => {
                    dirty |= app.mouse(mouse);
                    if app.exit_requested {
                        break;
                    }
                }
                Event::Resize(_, _) => {
                    app.mouse_down = None;
                    dirty = true;
                }
                _ => {}
            }
        }
    }
    Ok(())
}

impl App {
    fn visible(&self) -> Vec<usize> {
        let path_query = self.file_browser.query.to_lowercase();
        self.comparison
            .files
            .iter()
            .enumerate()
            .filter(|(_, file)| {
                self.file_browser.active
                    || ((!self.only_unviewed || !self.viewed.is_viewed(&self.comparison, file))
                        && (path_query.is_empty()
                            || clean(file.path()).to_lowercase().contains(&path_query)))
            })
            .map(|(index, _)| index)
            .collect()
    }

    fn current(&self) -> Option<usize> {
        self.visible().get(self.selected).copied()
    }

    fn repository_copy(&self) -> Repository {
        Repository {
            root: self.repository.root.clone(),
            identity: self.repository.identity.clone(),
        }
    }

    fn start_refs(&mut self) {
        if self.refs_job.is_some() || !self.refs.is_empty() {
            return;
        }
        let repository = self.repository_copy();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(repository.refs().map_err(|error| format!("{error:#}")));
        });
        self.refs_job = Some(rx);
    }

    fn start_index(&mut self) {
        let Some(file_index) = self.current() else {
            return;
        };
        let (commit, _) = self.comparison.files[file_index].source(&self.comparison);
        if self.indexes.contains_key(commit)
            || self
                .index_job
                .as_ref()
                .is_some_and(|(key, _)| key == commit)
        {
            return;
        }
        let commit = commit.to_owned();
        let worker_commit = commit.clone();
        let repository = self.repository_copy();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let result = ReferenceIndex::load(&repository, &worker_commit)
                .map_err(|error| format!("{error:#}"));
            let _ = tx.send(result);
        });
        self.index_error = None;
        self.index_job = Some((commit, rx));
    }

    fn color_key(&self, index: usize) -> ColorKey {
        let file = self.display_file(index);
        ColorKey {
            base: self.comparison.merge_base.clone(),
            head: self.comparison.head_commit.clone(),
            path: file.path().to_owned(),
            digest: file.digest.clone(),
        }
    }

    fn start_colors(&mut self) {
        if self.colors_job.is_some() {
            return;
        }
        let Some(index) = self.current() else { return };
        let file = self.display_file(index);
        if !highlight::supports(&file.old_path) && !highlight::supports(&file.new_path) {
            return;
        }
        let key = self.color_key(index);
        if let Some(position) = self.colors.iter().position(|(cached, _)| cached == &key) {
            // Refresh recency without reparsing when returning to a file.
            let cached = self.colors.remove(position).unwrap();
            self.colors.push_back(cached);
            return;
        }
        let file = file.clone();
        let repository = self.repository_copy();
        let worker_key = key.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let colors = highlight::diff(&repository, &worker_key.base, &worker_key.head, &file);
            let _ = tx.send(Ok(colors));
        });
        self.colors_job = Some((key, rx));
    }

    fn poll_jobs(&mut self) -> bool {
        let mut changed = self.poll_context();
        changed |= self.poll_head_source();
        changed |= self.poll_blame();
        if let Some(result) = self.refs_job.as_ref().and_then(job_result) {
            changed = true;
            self.refs_job = None;
            match result {
                Ok(refs) => self.refs = refs,
                Err(error) => self.error = Some(format!("参照一覧を読み込めません: {error}")),
            }
        }
        if let Some(result) = self.index_job.as_ref().and_then(|(_, job)| job_result(job)) {
            changed = true;
            if let Some((commit, _)) = self.index_job.take() {
                match result {
                    Ok(index) => {
                        self.indexes.insert(commit, index);
                    }
                    Err(error) => self.index_error = Some(error),
                }
            }
        }
        if let Some(result) = self
            .colors_job
            .as_ref()
            .and_then(|(_, job)| job_result(job))
        {
            if let Some((key, _)) = self.colors_job.take() {
                if key.base == self.comparison.merge_base && key.head == self.comparison.head_commit
                {
                    // Cache failure as plain text too, so redraws never retry a failed job.
                    self.colors.push_back((key, result.unwrap_or_default()));
                    while self.colors.len() > 6 {
                        self.colors.pop_front();
                    }
                    changed = true;
                }
            }
        }
        if let Overlay::Source(source) = &mut self.overlay {
            if let Some(result) = source.colors_job.as_ref().and_then(job_result) {
                source.colors_job = None;
                source.colors = result.ok().flatten();
                changed = true;
            }
        }
        if matches!(self.overlay, Overlay::Symbols(_)) {
            changed |= self.poll_symbols();
        }
        if matches!(self.overlay, Overlay::AllFiles(_)) {
            changed |= self.poll_all_files();
        }
        changed |= self.poll_file_browser();
        changed |= self.poll_result_preview();
        self.start_colors();
        changed
    }

    fn reset_position(&mut self) {
        self.search_position = None;
        self.diff_offset = 0;
        self.horizontal = 0;
        self.cursor = Default::default();
    }

    fn apply_comparison(&mut self, comparison: Comparison) {
        self.comparison = comparison;
        self.file_tabs = Default::default();
        self.colors.clear();
        self.select_first_tree_file();
        self.reset_position();
        self.refresh_file_browser();
    }

    /// HEAD と作業ツリーの差分（未コミットのみ）と、元の比較を切り替える。
    fn toggle_worktree(&mut self) {
        let result = match &self.worktree_return {
            Some((base, head)) => self.repository.compare(base, head),
            None => self.repository.compare_worktree("HEAD"),
        };
        match result {
            Ok(comparison) => {
                self.worktree_return = if self.worktree_return.is_some() {
                    None
                } else {
                    let base = self.comparison.base.clone();
                    let head = self.comparison.head.clone();
                    Some((base, head))
                };
                self.overlay = Overlay::None;
                self.apply_comparison(comparison);
            }
            Err(error) => self.error = Some(format!("比較を切り替えられません: {error:#}")),
        }
    }

    /// コミット一覧をたどる起点。作業ツリーの比較では一時コミットではなく HEAD から読む。
    fn commit_list_head(&self) -> String {
        if self.comparison.worktree {
            "HEAD".into()
        } else {
            self.comparison.head_commit.clone()
        }
    }

    fn load_commits(&mut self, limit: usize) {
        let head = self.commit_list_head();
        match self.repository.recent_commits(&head, limit) {
            Ok(choices) => self.commits = CommitList { head, limit, choices },
            Err(error) => self.error = Some(format!("コミットを読み込めません: {error:#}")),
        }
    }

    fn new_picker(&self) -> Picker {
        let base = RefChoice {
            label: short_ref(&self.comparison.base),
            revision: self.comparison.base.clone(),
            kind: CURRENT_CHOICE,
        };
        let head = RefChoice {
            label: self.head_label(),
            revision: self.comparison.head.clone(),
            kind: CURRENT_CHOICE,
        };
        Picker {
            target: 0,
            commits: false,
            query: String::new(),
            caret: Default::default(),
            selected: 0,
            current: [base, head],
            picked: [None, None],
        }
    }

    /// 先頭に「今のまま」の項目、続けてブランチかコミットの一覧。どちらも検索語で絞る。
    fn picker_choices<'a>(&'a self, picker: &'a Picker) -> Vec<&'a RefChoice> {
        let list = if picker.commits {
            &self.commits.choices
        } else {
            &self.refs
        };
        let current = std::slice::from_ref(&picker.current[picker.target]);
        let mut choices = matching_refs(current, &picker.query);
        let listed = matching_refs(list, &picker.query);
        choices.extend(listed);
        choices
    }

    /// base と head の両方を選んだら比較を変える。閉じてよければ true を返す。
    fn apply_picked(&mut self, picker: &Picker) -> bool {
        let [Some(base), Some(head)] = &picker.picked else {
            return false;
        };
        let base_unchanged = base.kind == CURRENT_CHOICE;
        let head_unchanged = head.kind == CURRENT_CHOICE;
        if base_unchanged && head_unchanged {
            return true;
        }
        // 作業ツリーとの比較で head をそのままにしたときは、作業ツリーとの比較を続ける
        let result = if self.comparison.worktree && head_unchanged {
            self.repository.compare_worktree(&base.revision)
        } else {
            self.repository.compare(&base.revision, &head.revision)
        };
        match result {
            Ok(comparison) => {
                if !comparison.worktree {
                    self.worktree_return = None;
                }
                self.apply_comparison(comparison);
                true
            }
            Err(error) => {
                self.error = Some(format!("比較を変更できません: {error:#}"));
                false
            }
        }
    }

    fn head_label(&self) -> String {
        if self.comparison.worktree {
            "作業ツリー（未コミット）".into()
        } else {
            short_ref(&self.comparison.head)
        }
    }

    fn move_file(&mut self, delta: isize) {
        let order: Vec<usize> = self
            .tree_rows(&HashSet::new())
            .iter()
            .filter_map(|row| {
                if let TreeRow::File { index, .. } = row {
                    Some(*index)
                } else {
                    None
                }
            })
            .collect();
        let position = self
            .current()
            .and_then(|index| order.iter().position(|i| *i == index))
            .unwrap_or(0);
        if let Some(&index) = order.get(shifted(position, delta, order.len())) {
            self.selected = self.visible().iter().position(|i| *i == index).unwrap_or(0);
            self.reveal_file(index);
        }
        self.reset_position();
    }

    fn diff_length(&self) -> usize {
        self.current()
            .map_or(0, |index| self.display_file(index).lines.len())
    }

    fn search(&mut self, backwards: bool, include_current: bool) {
        let Some(index) = self.current() else { return };
        if self.query.is_empty() {
            self.error = Some("検索語が空です。/ で入力してください".into());
            return;
        }
        let files = if self.combined() { self.visible() } else { vec![index] };
        let heading = usize::from(self.combined() && self.diff_offset == 0);
        let height = self.page_height.saturating_sub(heading).max(1);
        let visible = self.diff_offset..self.diff_offset.saturating_add(height);
        let start = self.cursor.position
            .map(|p| p.row)
            .filter(|row| visible.contains(row))
            .unwrap_or(self.diff_offset);
        if let Some((file, offset, expanded, ordinal, total)) =
            self.counted_match(&files, index, start, backwards, include_current)
        {
            if file != index {
                self.select_page_file(file);
            }
            let lines = &self.display_file(file).lines;
            let text = clean(&lines[offset].text);
            if expanded || file != index || !visible.contains(&offset) {
                let last_page = lines.len().saturating_sub(height);
                self.diff_offset = offset.saturating_sub(height / 2).min(last_page);
            }
            self.horizontal = 0;
            self.cursor = Default::default();
            self.cursor.position = Some(cursor::Position {
                row: offset,
                byte: text.find(&self.query).unwrap_or(0),
            });
            self.search_position = Some((ordinal, total));
            return;
        }
        self.search_position = Some((0, 0));
        self.error = Some(format!("「{}」の一致は0件です", self.query));
    }

    fn inline_code(&self) -> bool {
        matches!(self.overlay, Overlay::Source(_) | Overlay::SymbolPicker(_))
    }

    fn key(&mut self, key: KeyEvent) -> bool {
        self.key_with_copy_selection(key, Self::copy_cursor_selection)
    }

    fn key_with_copy_selection(
        &mut self,
        key: KeyEvent,
        copy: impl FnOnce(&mut Self, &mut cursor::CodeCursor),
    ) -> bool {
        self.mouse_down = None;
        self.remember_file_tab();
        self.cancel_browser_reveal();
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            return true;
        }
        self.error = None;
        self.notice = None;
        if !self.file_browser.editing && self.file_tab_key(key) {
            return false;
        }
        if key.code != KeyCode::Esc {
            self.esc_armed = false;
        } else if self.focus == Focus::Diff && matches!(self.overlay, Overlay::None) {
            // 差分では、1 回目の Esc で検索や選択などを解除し、続けてもう一度押したときだけ一覧へ戻る
            if std::mem::take(&mut self.esc_armed) {
                self.focus = Focus::Files;
            } else {
                self.code_cursor_key(key);
                self.query.clear();
                self.search_position = None;
                self.esc_armed = true;
            }
            return false;
        }
        if key.modifiers == KeyModifiers::ALT && self.can_resize_panes() {
            match key.code {
                KeyCode::Left | KeyCode::Right => {
                    let step = if key.code == KeyCode::Left { -5 } else { 5 };
                    self.set_file_pane_percent(self.file_pane_percent.saturating_add_signed(step));
                    return false;
                }
                _ => {}
            }
        }
        if self.file_browser.editing {
            self.path_filter_key(key);
            return false;
        }
        if key.code == KeyCode::Char('c') && key.modifiers == KeyModifiers::SUPER {
            self.command_copy_selection(copy);
            return false;
        }
        // JetBrains と同じく Cmd+B で定義へ移る（定義の上なら使用箇所を出す）
        if key.code == KeyCode::Char('b') && key.modifiers == KeyModifiers::SUPER {
            self.jump_from_cursor();
            return false;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('p') {
            self.open_all_files();
            return false;
        }
        if self.focus == Focus::Files
            && key.modifiers == KeyModifiers::NONE
            && (matches!(self.overlay, Overlay::None) || self.browser_source())
        {
            if key.code == KeyCode::Char('f') {
                self.toggle_file_browser();
                return false;
            }
            if key.code == KeyCode::Char('p') {
                self.start_path_filter();
                return false;
            }
            if key.code == KeyCode::Char('y') {
                self.copy_path();
                return false;
            }
            if key.code == KeyCode::Char('t') && !self.file_browser.active {
                self.toggle_flat_files();
                return false;
            }
            if self.file_browser.active && self.file_browser_key(key.code) {
                return false;
            }
        }
        if self.code_cursor_key(key) {
            return false;
        }
        if matches!(key.code, KeyCode::Tab | KeyCode::BackTab)
            && matches!(self.overlay, Overlay::None | Overlay::Source(_))
        {
            self.cursor.anchor = None;
            self.cursor.cancel_pending();
            if let Overlay::Source(s) = &mut self.overlay {
                s.cursor.anchor = None;
                s.cursor.cancel_pending();
            }
        }
        if matches!(key.code, KeyCode::Tab | KeyCode::BackTab) && self.inline_code() {
            if self.browser_source() {
                self.focus = if self.focus == Focus::Files {
                    Focus::Diff
                } else {
                    Focus::Files
                };
            } else {
                self.overlay = Overlay::None;
                self.focus = Focus::Files;
            }
            return false;
        }
        let overlay = std::mem::replace(&mut self.overlay, Overlay::None);
        match overlay {
            Overlay::None => return self.main_key(key),
            Overlay::AllFiles(search) => self.all_files_key(key, search),
            Overlay::SymbolPicker(picker) => self.symbol_picker_key(key, picker),
            Overlay::Symbols(search) => self.symbols_key(key, search),
            Overlay::Markdown(view) => self.markdown_key(key, view),
            Overlay::Settings(selected) => self.settings_key(key, selected),
            Overlay::Help(mut offset) => {
                if self.help_editing {
                    match key.code {
                        KeyCode::Esc => {
                            self.help_editing = false;
                            self.help_query.clear();
                        }
                        KeyCode::Enter => self.help_editing = false,
                        _ => {
                            if self.help_caret.edit(&mut self.help_query, key, 256) {
                                offset = 0;
                            }
                        }
                    }
                    self.overlay = Overlay::Help(offset);
                    return false;
                }
                match key.code {
                    KeyCode::Char('/') => {
                        self.help_editing = true;
                        self.help_caret = SearchCaret::default();
                    }
                    // 検索中の 1 回目の Esc は検索の解除だけにする
                    KeyCode::Esc if !self.help_query.is_empty() => {
                        self.help_query.clear();
                        offset = 0;
                    }
                    KeyCode::Esc | KeyCode::Char('?') | KeyCode::Char('q') => return false,
                    KeyCode::Up | KeyCode::Char('k') => offset = offset.saturating_sub(1),
                    KeyCode::Down | KeyCode::Char('j') => {
                        offset = offset.saturating_add(1).min(self.help_max)
                    }
                    KeyCode::PageUp => offset = offset.saturating_sub(self.help_page),
                    KeyCode::PageDown => {
                        offset = offset.saturating_add(self.help_page).min(self.help_max)
                    }
                    KeyCode::Home => offset = 0,
                    KeyCode::End => offset = self.help_max,
                    _ => {}
                }
                self.overlay = Overlay::Help(offset);
            }
            Overlay::SourceSearch(mut source, mut input) => {
                match key.code {
                    KeyCode::Esc => {}
                    KeyCode::Enter => {
                        source.find_text(input);
                        source.visit_match(false, true, self.page_height.saturating_sub(1), usize::from(self.mouse_panes[1].width.saturating_sub(2)));
                        self.focus = Focus::Diff;
                    }
                    _ => {
                        self.diff_query_caret.edit(&mut input, key, 4096);
                        self.overlay = Overlay::SourceSearch(source, input);
                        return false;
                    }
                }
                self.overlay = Overlay::Source(*source);
            }
            Overlay::Search(mut input) => {
                match key.code {
                    KeyCode::Esc => return false,
                    KeyCode::Enter => {
                        self.search_position = None;
                        self.query = input;
                        if !self.query.is_empty() {
                            self.search(false, true);
                            if self.search_position.is_some_and(|(_, total)| total > 0) {
                                self.focus = Focus::Diff;
                                if let Some(index) = self.current() { self.reveal_file(index); }
                            }
                        }
                        return false;
                    }
                    _ => {
                        self.diff_query_caret.edit(&mut input, key, 4096);
                    }
                }
                self.overlay = Overlay::Search(input);
            }
            Overlay::Command(mut input, origin) => {
                let restore = |origin: Option<Box<Source>>| origin.map_or(Overlay::None, |source| Overlay::Source(*source));
                match key.code {
                    KeyCode::Esc => {
                        self.overlay = restore(origin);
                        return false;
                    }
                    KeyCode::Backspace if input.is_empty() => {
                        self.overlay = restore(origin);
                        return false;
                    }
                    KeyCode::Backspace => {
                        input.pop();
                    }
                    KeyCode::Enter => {
                        let command = input.trim();
                        if matches!(command, "q" | "q!" | "qa" | "qa!" | "wq" | "x" | "quit") {
                            return true;
                        }
                        self.overlay = restore(origin);
                        if matches!(command, "tabclose" | "tabc") {
                            self.close_current_file_tab();
                        } else if matches!(command, "tabonly" | "tabo") {
                            self.close_other_file_tabs();
                        } else if !command.is_empty() {
                            self.error = Some(format!("不明なコマンドです: :{}", clean(command)));
                        }
                        return false;
                    }
                    KeyCode::Char(c) => input.push(c),
                    _ => {}
                }
                self.overlay = Overlay::Command(input, origin);
            }
            Overlay::Branches(mut picker) => {
                let count = self.picker_choices(&picker).len();
                let more = picker.commits && self.commits.has_more();
                match key.code {
                    KeyCode::Esc => return false,
                    KeyCode::Char('t') if key.modifiers == KeyModifiers::CONTROL => {
                        picker.commits = !picker.commits;
                        picker.selected = 0;
                        if picker.commits && self.commits.head != self.commit_list_head() {
                            self.load_commits(COMMIT_PAGE);
                        }
                    }
                    KeyCode::Tab | KeyCode::BackTab => {
                        picker.target = 1 - picker.target;
                    }
                    KeyCode::Up => picker.selected = shifted(picker.selected, -1, count),
                    // 一覧の末尾から下へ進むと、続きのコミットを読み足す
                    KeyCode::Down if more && picker.selected + 1 >= count => {
                        self.load_commits(self.commits.limit + COMMIT_PAGE);
                        let count = self.picker_choices(&picker).len();
                        picker.selected = shifted(picker.selected, 1, count);
                    }
                    KeyCode::Down => picker.selected = shifted(picker.selected, 1, count),
                    // 「さらに読み込む」の行（クリックで選ばれる）
                    KeyCode::Enter if more && picker.selected >= count => {
                        self.load_commits(self.commits.limit + COMMIT_PAGE);
                    }
                    // 選んだ側を覚え、もう片方がまだなら続けてそちらを選ばせる
                    KeyCode::Enter => {
                        let choice = self.picker_choices(&picker).get(picker.selected).copied().cloned();
                        if let Some(choice) = choice {
                            picker.picked[picker.target] = Some(choice);
                            let other = 1 - picker.target;
                            if picker.picked[other].is_none() {
                                picker.target = other;
                                picker.query.clear();
                                picker.caret = Default::default();
                                picker.selected = 0;
                            } else if self.apply_picked(&picker) {
                                return false;
                            }
                        }
                    }
                    _ => {
                        if picker.caret.edit(&mut picker.query, key, 4096) {
                            picker.selected = 0;
                        }
                    }
                }
                self.overlay = Overlay::Branches(picker);
            }
            Overlay::References {
                mut tab,
                mut selected,
            } => {
                match key.code {
                    KeyCode::Esc | KeyCode::Char('q') => return false,
                    _ if is_test_filter_key(key, true) => {
                        self.exclude_test_refs = !self.exclude_test_refs;
                        selected = 0;
                    }
                    KeyCode::Tab | KeyCode::BackTab => {
                        tab = 1 - tab;
                        selected = 0;
                    }
                    KeyCode::Up | KeyCode::Char('k') => selected = selected.saturating_sub(1),
                    KeyCode::Down | KeyCode::Char('j') => {
                        selected = shifted(selected, 1, self.references(tab).count());
                    }
                    _ if is_reveal_key(key) => {
                        let target = self.references(tab).nth(selected).and_then(|reference| {
                            let file = self.current()?;
                            let (commit, _) = self.comparison.files[file].source(&self.comparison);
                            Some((commit.to_owned(), reference.path.clone(), reference.line))
                        });
                        if let Some((commit, path, line)) = target {
                            if self.request_browser_reveal(&commit, &path, line) {
                                return false;
                            }
                        }
                    }
                    KeyCode::Enter => {
                        let reference = self.references(tab).nth(selected);
                        if let Some(reference) = reference {
                            if let Some(file) = self.current() {
                                let (commit, _) =
                                    self.comparison.files[file].source(&self.comparison);
                                match self.repository.file_text(commit, &reference.path) {
                                    Ok(text) => {
                                        let mut source = Source::new(
                                            commit.to_owned(),
                                            reference.path.clone(),
                                            reference.line,
                                            text,
                                        );
                                        source.return_focus = Some(self.focus);
                                        self.focus = Focus::Diff;
                                        self.overlay = Overlay::Source(source);
                                        return false;
                                    }
                                    Err(error) => {
                                        self.error = Some(format!("ソースを開けません: {error:#}"))
                                    }
                                }
                            }
                        }
                    }
                    _ => {}
                }
                self.overlay = Overlay::References { tab, selected };
            }
            Overlay::Source(mut source) => {
                match key.code {
                    KeyCode::Char(':') if source.from_browser => {
                        self.overlay = Overlay::Command(String::new(), Some(Box::new(source)));
                        return false;
                    }
                    _ if is_reveal_key(key) => {
                        if source.from_browser {
                            self.target_browser_source_in_filer(&source.path);
                        } else if source.from_diff {
                            self.target_diff_in_filer();
                        } else if self.request_browser_reveal(
                            &source.commit,
                            &source.path,
                            (source.matched as u32).saturating_add(1),
                        ) {
                            return false;
                        }
                    }
                    KeyCode::Char('s') if !source.is_ignored_local() => {
                        self.open_source_symbol_picker(source);
                        return false;
                    }
                    KeyCode::Char('d') if !source.is_ignored_local() => {
                        self.open_source_symbols(source, SymbolMode::Definitions);
                        return false;
                    }
                    KeyCode::Char('R') if !source.is_ignored_local() => {
                        self.open_source_symbols(source, SymbolMode::Usages);
                        return false;
                    }
                    KeyCode::Char('/') => {
                        self.diff_query_caret = SearchCaret::default();
                        let input = source.find.query.clone();
                        self.overlay = Overlay::SourceSearch(Box::new(source), input);
                        return false;
                    }
                    KeyCode::Char('n' | 'N') if !source.find.query.is_empty() => {
                        let backwards = key.code == KeyCode::Char('N');
                        source.visit_match(backwards, false, self.page_height.saturating_sub(1), usize::from(self.mouse_panes[1].width.saturating_sub(2)));
                    }
                    KeyCode::Char('n' | 'N') if source.symbols.is_some() => {
                        self.step_symbol_result(source, key.code == KeyCode::Char('N'));
                        return false;
                    }
                    KeyCode::Char('A') if source.from_diff => {
                        self.focus = Focus::Diff;
                        return false;
                    }
                    KeyCode::Char('P') if markdown::is_markdown(&source.path) => {
                        self.open_source_markdown_preview(source);
                        return false;
                    }
                    KeyCode::Esc | KeyCode::Char('q') => {
                        if source.from_browser {
                            if key.code == KeyCode::Esc || self.focus == Focus::Diff {
                                self.overlay = Overlay::Source(source);
                            }
                            self.focus = Focus::Files;
                        } else if let Some(mut search) = source.symbols.take() {
                            if key.code == KeyCode::Esc {
                                if let Some(origin) = search.origin.take() {
                                    self.overlay = Overlay::Source(*origin);
                                }
                            } else {
                                self.overlay = Overlay::Symbols(search);
                            }
                        } else if let Some(search) = source.all_files.take() {
                            if key.code == KeyCode::Esc {
                                self.restore_all_files_origin(search);
                            } else {
                                self.overlay = Overlay::AllFiles(search);
                            }
                        } else {
                            self.focus = source.return_focus.unwrap_or(Focus::Files);
                        }
                        return false;
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        source.offset = shifted(source.offset, 1, source.lines.len())
                    }
                    KeyCode::Up | KeyCode::Char('k') => {
                        source.offset = source.offset.saturating_sub(1)
                    }
                    KeyCode::PageDown => {
                        source.offset =
                            shifted(source.offset, self.page_height as isize, source.lines.len())
                    }
                    KeyCode::PageUp => {
                        source.offset = source.offset.saturating_sub(self.page_height)
                    }
                    KeyCode::Home => source.offset = 0,
                    KeyCode::End => {
                        source.offset = source.lines.len().saturating_sub(self.page_height)
                    }
                    KeyCode::Left | KeyCode::Char('h') => {
                        source.horizontal = source.horizontal.saturating_sub(4)
                    }
                    KeyCode::Right | KeyCode::Char('l') => {
                        source.horizontal = source.horizontal.saturating_add(4)
                    }
                    _ => {}
                }
                self.overlay = Overlay::Source(source);
            }
        }
        false
    }

    fn main_key(&mut self, key: KeyEvent) -> bool {
        match key.code {
            KeyCode::Char('e') => self.expand_visible_gap(false),
            _ if is_reveal_key(key) => self.target_diff_in_filer(),
            KeyCode::Char('a') => self.toggle_full_file(),
            KeyCode::Char('A') => self.open_head_source(),
            KeyCode::Char('P') => self.open_markdown_preview(),
            KeyCode::Char('S') => self.open_settings(),
            KeyCode::Char('D') if !self.file_browser.active => {
                self.combined_diff = !self.combined_diff;
                self.search_position = None;
            }
            KeyCode::Down | KeyCode::Up | KeyCode::PageDown | KeyCode::PageUp
                if self.focus == Focus::Diff && self.combined() => {
                    let steps = if matches!(key.code, KeyCode::PageDown | KeyCode::PageUp) { self.page_height } else { 1 };
                    self.scroll_combined(matches!(key.code, KeyCode::Up | KeyCode::PageUp), steps);
                }
            KeyCode::Char('d') => self.open_diff_symbols(SymbolMode::Definitions),
            KeyCode::Char('R') => self.open_diff_symbols(SymbolMode::Usages),
            KeyCode::Char('p') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.open_all_files()
            }
            // q は w などの近くにあり誤って押しやすいので、終了には使わない。Vim と同じく :q で終了する
            KeyCode::Char(':') => self.overlay = Overlay::Command(String::new(), None),
            KeyCode::Char('?') => {
                self.help_query.clear();
                self.help_editing = false;
                self.overlay = Overlay::Help(0);
            }
            KeyCode::Esc => self.focus = Focus::Files,
            KeyCode::Tab | KeyCode::BackTab => {
                self.focus = if self.focus == Focus::Files {
                    Focus::Diff
                } else {
                    Focus::Files
                };
            }
            KeyCode::Char('b') => {
                self.start_refs();
                self.overlay = Overlay::Branches(self.new_picker());
            }
            KeyCode::Char('w') => self.toggle_worktree(),
            KeyCode::Char('r') => {
                self.start_index();
                self.overlay = Overlay::References {
                    tab: 0,
                    selected: 0,
                };
            }
            KeyCode::Char('/') => {
                self.diff_query_caret = SearchCaret::default();
                self.overlay = Overlay::Search(self.query.clone());
            }
            KeyCode::Char('n') => self.search(false, false),
            KeyCode::Char('N') => self.search(true, false),
            KeyCode::Char('u') if !self.file_browser.active => {
                let previous = self.current();
                self.only_unviewed = !self.only_unviewed;
                let visible = self.visible();
                self.selected = previous
                    .and_then(|old| visible.iter().position(|&i| i >= old))
                    .unwrap_or_else(|| visible.len().saturating_sub(1));
                self.reconcile_tree();
                self.reset_position();
            }
            KeyCode::Char(' ') if !self.folder_focused() => {
                if let Some(index) = self.current() {
                    let file = &self.comparison.files[index];
                    let value = !self.viewed.is_viewed(&self.comparison, file);
                    match self.viewed.set_viewed(&self.comparison, file, value) {
                        Ok(()) => {
                            if self.only_unviewed && !self.file_browser.active {
                                self.selected =
                                    self.selected.min(self.visible().len().saturating_sub(1));
                                self.reconcile_tree();
                                self.reset_position();
                            }
                        }
                        Err(error) => {
                            self.error = Some(format!("確認状態を保存できません: {error:#}"))
                        }
                    }
                }
            }
            KeyCode::Char('j') if self.focus == Focus::Files => self.move_file(1),
            KeyCode::Char('k') if self.focus == Focus::Files => self.move_file(-1),
            KeyCode::Down if self.focus == Focus::Files => self.move_tree(1),
            KeyCode::Up if self.focus == Focus::Files => self.move_tree(-1),
            KeyCode::Enter if self.focus == Focus::Files => {
                if self.folder_focused() {
                    self.tree_control(None);
                } else if let Some(index) = self.current() {
                    self.pin_file_tab(file_tabs::Target::Diff(index));
                    self.focus = Focus::Diff;
                }
            }
            KeyCode::Char('s') if self.focus == Focus::Diff => self.open_diff_symbol_picker(),
            KeyCode::Left | KeyCode::Char('h')
                if self.focus == Focus::Files && key.modifiers == KeyModifiers::NONE =>
            {
                self.tree_control(Some(false));
            }
            KeyCode::Right | KeyCode::Char('l')
                if self.focus == Focus::Files && key.modifiers == KeyModifiers::NONE =>
            {
                self.tree_control(Some(true));
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.diff_offset = shifted(self.diff_offset, 1, self.diff_length())
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.diff_offset = self.diff_offset.saturating_sub(1)
            }
            KeyCode::PageDown => {
                self.diff_offset = shifted(
                    self.diff_offset,
                    self.page_height as isize,
                    self.diff_length(),
                )
            }
            KeyCode::PageUp => self.diff_offset = self.diff_offset.saturating_sub(self.page_height),
            KeyCode::Home => self.diff_offset = 0,
            KeyCode::End => self.diff_offset = self.diff_length().saturating_sub(self.page_height),
            KeyCode::Left | KeyCode::Char('h') => {
                self.horizontal = self.horizontal.saturating_sub(4)
            }
            KeyCode::Right | KeyCode::Char('l') => {
                self.horizontal = self.horizontal.saturating_add(4)
            }
            _ => {}
        }
        false
    }

    fn references(&self, tab: usize) -> impl Iterator<Item = &FileReference> {
        let rows = self.current().and_then(|file| {
            let (commit, path) = self.comparison.files[file].source(&self.comparison);
            self.indexes.get(commit).map(|index| index.rows(path, tab))
        });
        rows.unwrap_or_default()
            .iter()
            .filter(|row| !self.exclude_test_refs || !super::test_paths::is_test_path(&row.path))
    }

    fn can_resize_panes(&self) -> bool {
        let [left, right] = self.mouse_panes;
        !left.is_empty()
            && !right.is_empty()
            && left.x < right.x
            && (matches!(self.overlay, Overlay::None) || self.inline_code())
    }

    fn set_file_pane_percent(&mut self, percent: u16) -> bool {
        let percent = percent.clamp(*FILE_PANE_PERCENT_RANGE.start(), *FILE_PANE_PERCENT_RANGE.end());
        let changed = self.file_pane_percent != percent;
        self.file_pane_percent = percent;
        changed
    }

    fn open_file_line_changes(&self) -> Option<LineChanges> {
        if let Overlay::Source(source) = &self.overlay {
            let comparison = &self.comparison;
            let head = source.commit == comparison.head_commit;
            if !head && source.commit != comparison.merge_base {
                return None;
            }
            let file = comparison.files.iter().find(|file| {
                if head {
                    file.status != 'D' && file.new_path == source.path
                } else {
                    file.status != 'A' && file.old_path == source.path
                }
            });
            return Some(file.map_or_else(LineChanges::default, |file| file.line_changes));
        }
        self.current()
            .map(|index| self.comparison.files[index].line_changes)
    }

    fn draw(&mut self, frame: &mut Frame) {
        self.prepare_code_cursor();
        self.code_viewport.borrow_mut().take();
        self.mouse_targets.borrow_mut().clear();
        let area = frame.area();
        let show_tabs = self.has_file_tabs();
        let sections = Layout::vertical([
            Constraint::Length(if show_tabs { 5 } else { 3 }),
            Constraint::Min(1),
            Constraint::Length(2),
        ])
        .split(area);
        let viewed_count = self
            .comparison
            .files
            .iter()
            .filter(|file| self.viewed.is_viewed(&self.comparison, file))
            .count();
        let (label, color) = if self.comparison.worktree {
            (" 未コミット差分 ", Color::Yellow)
        } else {
            (" ブランチ差分 ", Color::Cyan)
        };
        let badge = Style::default()
            .fg(Color::Black)
            .bg(color)
            .add_modifier(Modifier::BOLD);
        let comparison_line = Line::from(vec![
            Span::raw(format!("base: {} ", short_ref(&self.comparison.base))),
            Span::styled(label, badge),
            Span::raw(format!(" → head: {}", self.head_label())),
        ]);
        let mut progress = Line::raw("全体 ");
        progress
            .spans
            .extend(line_change_spans(self.comparison.line_changes()));
        if let Some(file) = self.open_file_line_changes() {
            progress.spans.push(Span::raw("   このファイル "));
            progress.spans.extend(line_change_spans(file));
        }
        progress.spans.push(Span::raw(format!(
            "   確認 {}/{}{}",
            viewed_count,
            self.comparison.files.len(),
            if self.only_unviewed && !self.file_browser.active {
                "  [未確認のみ]"
            } else {
                ""
            }
        )));
        let markdown_file = self
            .current()
            .is_some_and(|index| markdown::is_markdown(self.comparison.files[index].path()));
        let hints: &[(&str, &str)] = if self.file_browser.editing {
            &[("絞り込みを確定", "Enter"), ("入力を消去", "Ctrl+U")]
        } else {
            match &self.overlay {
                Overlay::None if self.focus == Focus::Files && self.file_browser.active => &[
                    ("操作一覧", "?"), ("変更ファイルに戻る", "f"), ("パスで絞る", "p"), ("ファイル検索", "Ctrl+P"),
                ],
                Overlay::None if self.focus == Focus::Files => &[
                    ("操作一覧", "?"), ("ブランチ差分／未コミット", "w"), ("全差分／1ファイル", "D"),
                    ("パスで絞る", "p"), ("全ファイル", "f"), ("ツリー／一覧", "t"),
                ],
                Overlay::None if markdown_file => &[
                    ("操作一覧", "?"), ("整形表示", "P"), ("差分を検索", "/"),
                    ("省略区間を開閉", "ze"), ("全体／差分", "a"), ("全差分／1ファイル", "D"),
                ],
                Overlay::None => &[
                    ("操作一覧", "?"), ("差分を検索", "/"), ("定義／使用箇所", "Cmd+B"),
                    ("省略区間を開閉", "ze"), ("全体／差分", "a"), ("全差分／1ファイル", "D"),
                ],
                Overlay::Source(s) if s.symbols.is_some() => &[
                    ("全ファイルで開く", "E"), ("ジャンプ元に戻る", "Esc"), ("ファイル内検索", "/"), ("検索結果に戻る", "q"),
                ],
                Overlay::Source(s) if s.from_diff && markdown::is_markdown(&s.path) => {
                    &[("差分に戻る", "A"), ("整形表示", "P"), ("ファイル内検索", "/")]
                }
                Overlay::Source(s) if s.from_diff => &[("差分に戻る", "A"), ("ファイル内検索", "/"), ("定義を探す", "gd")],
                Overlay::Source(s) if markdown::is_markdown(&s.path) => {
                    &[("整形表示", "P"), ("ファイル内検索", "/")]
                }
                Overlay::Source(_) => &[("ファイル内検索", "/")],
                Overlay::Markdown(_) => &[("閉じる", "Esc"), ("次のページ", "Space"), ("先頭／末尾", "g/G")],
                Overlay::Settings(_) => &[("選ぶ", "j/k"), ("決定", "Enter"), ("閉じる", "Esc")],
                Overlay::Branches(_) => &[
                    ("選択（両方で適用）", "Enter"), ("base／head", "Tab"), ("ブランチ／コミット", "Ctrl+T"), ("戻る", "Esc"),
                ],
                _ => &[],
            }
        };
        let mut guide = Line::default();
        for &(action, key) in hints {
            let label = Span::raw(format!("{action}: "));
            let binding = Span::styled(key, Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD));
            let spacing = if guide.spans.is_empty() { "" } else { "   " };
            if guide.width() + spacing.len() + label.width() + binding.width() > usize::from(area.width) {
                break;
            }
            guide.spans.extend([Span::raw(spacing), label, binding]);
        }
        frame.render_widget(
            Paragraph::new(vec![comparison_line, progress, guide])
                .style(Style::default().fg(Color::Cyan)),
            sections[0],
        );
        if show_tabs && sections[0].height >= 5 {
            self.draw_file_tabs(frame, Rect::new(area.x, sections[0].y + 3, area.width, 2));
        }
        let panes = if area.width < 72 {
            Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Percentage(30), Constraint::Percentage(70)])
                .split(sections[1])
        } else {
            let width = (u32::from(area.width) * u32::from(self.file_pane_percent) + 50) / 100;
            Layout::horizontal([
                Constraint::Length((width as u16).max(MIN_FILE_PANE_WIDTH)),
                Constraint::Min(0),
            ])
            .split(sections[1])
        };
        self.mouse_panes = [panes[0], panes[1]];
        let file_list = self.draw_path_filter(frame, panes[0]);
        if self.file_browser.active {
            self.draw_file_browser(frame, file_list);
        } else {
            self.draw_files(frame, file_list);
        }
        self.draw_diff(frame, panes[1]);
        if sections[2].height >= 2 {
            let status = Rect::new(sections[2].x, sections[2].y + 1, sections[2].width, 1);
            let source_find = match &self.overlay {
                Overlay::Source(s) if !s.find.query.is_empty() => Some(&s.find),
                _ => None,
            };
            let message = self
                .error
                .as_ref()
                .map(|error| (clean(error), Color::Red))
                .or_else(|| self.notice.as_ref().map(|notice| (clean(notice), Color::Green)));
            let (text, color) = message.map_or_else(
                || {
                    (
                        if self.esc_armed {
                            "もう一度 Esc を押すとファイル一覧へ戻ります".into()
                        } else if self.browser_reveal_pending() {
                            "全ファイルを読み込み中…".into()
                        } else if self.browser_loading_source() || self.head_source_job.is_some() {
                            "ソースを読み込み中…".into()
                        } else if let Some(find) = source_find {
                            let total = find.hits.len();
                            let count = if total == 0 { "0件".into() } else { format!("{}/{total}件", find.ordinal) };
                            format!("検索「{}」 {count}  n:次 N:前", clean(&find.query))
                        } else if let (Overlay::None, Some((current, total))) = (&self.overlay, self.search_position) {
                            if total == 0 {
                                format!("検索「{}」 0件", clean(&self.query))
                            } else {
                                format!("検索「{}」 {current}/{total}件   n:次  N:前", clean(&self.query))
                            }
                        } else if self.focus == Focus::Files && self.browser_selected_ignored_file() {
                            "Git の無視ファイル（赤字）: Enter でローカルの内容を開く".into()
                        } else if matches!(self.overlay, Overlay::SymbolPicker(_)) {
                            "j/k・↑↓ 行 / h/l・←→ 名前 / Enter 定義 / R 使用箇所 / Esc 戻る".into()
                        } else {
                            format!(
                                "{}   検索={} 横位置={}",
                                if self.file_browser.active && self.focus == Focus::Files {
                                    "j/k:移動 h/l:階層 Enter:開閉/操作 p:パス絞り込み f:差分のみ"
                                } else if matches!(self.overlay, Overlay::Source(_)) {
                                    "h/j/k/l w/b/e:移動 v/V:選択 iw:単語 y/⌘C:コピー"
                                } else if self.focus == Focus::Files {
                                    "j/k:次/前のファイル h/l:階層 p:パス絞り込み ?:ヘルプ"
                                } else {
                                    "h/j/k/l w/b/e:移動 v/V:選択 iw:単語 y/⌘C:コピー ?:ヘルプ"
                                },
                                clean(&self.query),
                                self.horizontal
                            )
                        },
                        Color::Gray,
                    )
                },
                |message| message,
            );
            frame.render_widget(
                Paragraph::new(text).style(Style::default().fg(color)),
                status,
            );
        }
        if matches!(self.overlay, Overlay::None) {
            self.draw_click_buttons(
                frame,
                sections[2],
                &[
                    ("確認", MouseAction::Key(KeyCode::Char(' '))),
                    ("未確認のみ", MouseAction::Key(KeyCode::Char('u'))),
                    ("前の一致", MouseAction::Key(KeyCode::Char('N'))),
                    ("次の一致", MouseAction::Key(KeyCode::Char('n'))),
                    ("ヘルプ", MouseAction::Key(KeyCode::Char('?'))),
                    ("設定", MouseAction::Key(KeyCode::Char('S'))),
                    ("終了", MouseAction::Quit),
                ],
            );
        }
        match &self.overlay {
            Overlay::None => {}
            Overlay::AllFiles(search) => self.draw_all_files(frame, search),
            Overlay::SymbolPicker(picker) => self.draw_symbol_picker(frame, picker, panes[1]),
            Overlay::Symbols(search) => self.draw_symbols(frame, search),
            Overlay::Help(offset) => self.draw_help(frame, *offset),
            Overlay::Search(input) | Overlay::SourceSearch(_, input) => {
                let source_search = matches!(self.overlay, Overlay::SourceSearch(_, _));
                let area = popup(frame.area(), 90, 30);
                frame.render_widget(Clear, area);
                let block = panel(if source_search { "ファイル内を文字列検索" } else { "差分内を文字列検索" }, true);
                let inner = block.inner(area);
                frame.render_widget(block, area);
                let regions =
                    Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).split(inner);
                let [field, hint] =
                    Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(regions[0]);
                draw_search_input(
                    frame, field, "/ ", input, Some(self.diff_query_caret), "", Style::default(),
                );
                frame.render_widget(Paragraph::new("空欄で検索を解除 / n:次 N:前"), hint);
                self.draw_click_buttons(
                    frame,
                    regions[1],
                    &[
                        ("検索", MouseAction::Key(KeyCode::Enter)),
                        ("戻る", MouseAction::Key(KeyCode::Esc)),
                    ],
                );
            }
            Overlay::Command(input, origin) => {
                if let Some(source) = origin {
                    self.draw_source(frame, source, panes[1]);
                }
                // Vim と同じく、画面の最下行に入力欄を出す
                let screen = frame.area();
                let line = Rect::new(screen.x, screen.bottom().saturating_sub(1), screen.width, 1);
                frame.render_widget(Clear, line);
                draw_search_input(
                    frame,
                    line,
                    ":",
                    input,
                    Some(SearchCaret::default()),
                    "  :tabclose タブを閉じる / :tabonly 他を閉じる / :q 終了",
                    Style::default(),
                );
            }
            Overlay::Branches(picker) => self.draw_picker(frame, picker),
            Overlay::References { tab, selected } => self.draw_references(frame, *tab, *selected),
            Overlay::Source(source) => self.draw_source(frame, source, panes[1]),
            Overlay::Markdown(_) => {}
            Overlay::Settings(selected) => self.draw_settings(frame, *selected),
        }
        if matches!(self.overlay, Overlay::Markdown(_)) {
            self.draw_markdown(frame);
        }
        if self.can_resize_panes() && panes[0].height > 2 {
            let left = panes[0];
            let grip = Rect::new(left.right() - 1, left.y + left.height / 2, 1, 1);
            frame.render_widget(Paragraph::new("↔").style(Style::default().fg(Color::Gray)), grip);
        }
        self.prepare_code_cursor();
        self.align_code_cursor();
        self.start_blame();
        self.draw_inline_blame(frame);
        self.draw_code_cursor(frame);
    }

    fn draw_files(&self, frame: &mut Frame, area: Rect) {
        let visible = self.visible();
        let title = match (self.flat_files, self.focus == Focus::Files) {
            (true, true) => "変更ファイル（一覧） [操作中]",
            (true, false) => "変更ファイル（一覧）",
            (false, true) => "変更ファイル [操作中]",
            (false, false) => "変更ファイル",
        };
        let block = panel(title, self.focus == Focus::Files);
        if visible.is_empty() {
            frame.render_widget(
                Paragraph::new(if !self.file_browser.query.is_empty() {
                    "一致するパスはありません"
                } else if self.only_unviewed {
                    "未確認ファイルはありません"
                } else {
                    "変更ファイルはありません"
                })
                .block(block),
                area,
            );
            return;
        }
        let rows = self.tree_rows(&self.collapsed);
        let items: Vec<ListItem> = rows
            .iter()
            .map(|row| {
                let (depth, label) = match row {
                    TreeRow::Dir { depth, key, label } => (
                        *depth,
                        Line::raw(format!(
                            "{} {}/",
                            if self.collapsed.contains(key) {
                                "▸"
                            } else {
                                "▾"
                            },
                            clean(label)
                        )),
                    ),
                    TreeRow::File { depth, index } => {
                        let file = &self.comparison.files[*index];
                        let mark = if self.viewed.is_viewed(&self.comparison, file) {
                            "✓"
                        } else {
                            "□"
                        };
                        let name = if self.flat_files {
                            // 枠と「✓ M 」の分を除いた幅に収まらなければ、ファイル名の側を残す
                            let width = usize::from(area.width).saturating_sub(6);
                            path_tail(&clean(file.path()), width)
                        } else {
                            clean(file.path().rsplit('/').next().unwrap_or_default())
                        };
                        // ファイル名は種類（コード・テスト・ドキュメント）で色を分ける
                        let name_style = file_kind::file_name_style(file.path());
                        let label = Line::from(vec![
                            Span::raw(format!("{mark} {} ", file.status)),
                            Span::styled(name, name_style),
                        ]);
                        (*depth, label)
                    }
                };
                // Keep a name visible even when a deep tree is shown in a narrow pane.
                let indent = depth
                    .saturating_mul(2)
                    .min(area.width.saturating_sub(12) as usize);
                let mut spans = vec![Span::raw(" ".repeat(indent))];
                spans.extend(label.spans);
                ListItem::new(Line::from(spans))
            })
            .collect();
        let mut state = ListState::default().with_selected(self.tree_selected(&rows));
        let inner = block.inner(area);
        frame.render_stateful_widget(
            List::new(items)
                .block(block)
                .highlight_style(selected_style()),
            area,
            &mut state,
        );
        self.draw_filer_target_button(frame, area);
        if matches!(self.overlay, Overlay::None) || self.inline_code() {
            let start = state.offset();
            self.register_list_rows(inner, start, rows.len().saturating_sub(start));
            for (row, entry) in rows
                .iter()
                .skip(start)
                .take(usize::from(inner.height))
                .enumerate()
            {
                if let TreeRow::File { depth, .. } = entry {
                    let indent = depth
                        .saturating_mul(2)
                        .min(area.width.saturating_sub(12) as usize);
                    let mark = Rect::new(inner.x + indent as u16, inner.y + row as u16, 1, 1);
                    self.register_click(
                        mark.intersection(inner),
                        MouseAction::MarkRow(start + row),
                    );
                }
            }
        }
    }

    fn diff_view(&self, index: Option<usize>) -> CodeView {
        if index
            .and_then(|i| self.expanded_file(i))
            .is_some_and(|expanded| expanded.is_full())
        {
            CodeView::FullDiff
        } else {
            CodeView::Diff
        }
    }

    fn combined(&self) -> bool {
        self.combined_diff && !self.file_browser.active
    }

    fn select_page_file(&mut self, index: usize) {
        if let Some(selected) = self.visible().iter().position(|&file| file == index) {
            self.selected = selected;
            self.reveal_file(index);
            self.reset_position();
            self.code_viewport.borrow_mut().take();
        }
    }

    fn scroll_combined(&mut self, backwards: bool, steps: usize) {
        let files = self.visible();
        let mut selected = self.selected;
        let mut offset = self.diff_offset;
        for _ in 0..steps {
            let Some(&index) = files.get(selected) else { break };
            if backwards && offset > 0 {
                offset -= 1;
            } else if backwards && selected > 0 {
                selected -= 1;
                offset = self.display_file(files[selected]).lines.len().saturating_sub(1);
            } else if !backwards && offset + 1 < self.display_file(index).lines.len() {
                offset += 1;
            } else if !backwards && selected + 1 < files.len() {
                selected += 1;
                offset = 0;
            } else {
                break;
            }
        }
        if selected != self.selected {
            self.select_page_file(files[selected]);
        }
        self.diff_offset = offset;
    }

    fn draw_combined(&self, frame: &mut Frame, area: Rect, current: usize) {
        let mut y = area.y;
        for index in self.visible().into_iter().skip(self.selected) {
            if y >= area.bottom() { break; }
            let active = index == current;
            let offset = if active { self.diff_offset } else { 0 };
            let file = self.display_file(index);
            if offset == 0 && (area.height > 1 || !active) {
                let header = Rect::new(area.x, y, area.width, 1);
                let title = format!(" ━━ {}", clean(file.path()));
                let band = Style::default()
                    .fg(Color::White)
                    .bg(Color::Rgb(49, 73, 97))
                    .add_modifier(Modifier::BOLD);
                frame.render_widget(Paragraph::new(title).style(band), header);
                if !active && matches!(self.overlay, Overlay::None) {
                    self.register_click(header, MouseAction::PageRow(index, 0));
                }
                y += 1;
            }
            let remaining = file.lines.len().saturating_sub(offset).max(1);
            let height = remaining.min(usize::from(area.bottom() - y)) as u16;
            if height == 0 { break; }
            let rows = Rect::new(area.x, y, area.width, height);
            self.draw_diff_rows(frame, rows, index, offset, active);
            if !active && matches!(self.overlay, Overlay::None) {
                for row in 0..height {
                    self.register_click(Rect::new(area.x, y + row, area.width, 1), MouseAction::PageRow(index, usize::from(row)));
                }
            }
            y += height;
        }
    }

    fn draw_diff(&mut self, frame: &mut Frame, area: Rect) {
        let index = self.current();
        let path = index.map_or("", |i| self.comparison.files[i].path());
        let focused = self.focus == Focus::Diff;
        let block = code_panel(
            self.diff_view(index),
            &format!(
                "{path}{}  旧行/新行  Esc 2回:ファイル一覧へ",
                if focused { " [操作中]" } else { "" },
            ),
            focused,
        );
        let inner = block.inner(area);
        self.page_height = usize::from(inner.height).max(1);
        let Some(index) = index else {
            frame.render_widget(
                Paragraph::new("表示する差分はありません").block(block),
                area,
            );
            return;
        };
        frame.render_widget(block, area);
        if self.combined() {
            self.draw_combined(frame, inner, index);
        } else {
            self.draw_diff_rows(frame, inner, index, self.diff_offset, true);
        }
    }

    fn draw_diff_rows(&self, frame: &mut Frame, inner: Rect, index: usize, offset: usize, active: bool) {
        let file = self.display_file(index);
        let mut gutters = Vec::new();
        let mut lines = Vec::new();
        let digits = file
            .lines
            .iter()
            .filter_map(|line| line.old_line.max(line.new_line))
            .max()
            .unwrap_or(0)
            .to_string()
            .len()
            .max(3);
        let key = self.color_key(index);
        let colors = self
            .colors
            .iter()
            .find(|(cached, _)| cached == &key)
            .map(|(_, colors)| colors);
        for (line_index, line) in file
            .lines
            .iter()
            .enumerate()
            .skip(offset)
            .take(usize::from(inner.height))
        {
            let (sign, color) = match line.kind {
                LineKind::Added => ('+', Color::Green),
                LineKind::Removed => ('-', Color::Red),
                LineKind::Header => (' ', Color::Cyan),
                LineKind::Context => (' ', Color::Gray),
            };
            let old = line.old_line.map_or(String::new(), |n| n.to_string());
            let new = line.new_line.map_or(String::new(), |n| n.to_string());
            let text = clean(&line.text);
            // 追加・削除は行番号の横の印と背景色で示し、コードの文字は通常の色で読めるようにする。
            let changed = matches!(line.kind, LineKind::Added | LineKind::Removed);
            let text_color = match line.kind {
                LineKind::Header => color,
                LineKind::Added | LineKind::Removed => self.diff_theme.foreground(),
                LineKind::Context => self.diff_theme.context_foreground(),
            };
            let style = if line.kind != LineKind::Header
                && !self.query.is_empty()
                && text.contains(&self.query)
            {
                Style::default()
                    .fg(text_color)
                    .bg(if changed {
                        self.diff_theme.search_background()
                    } else {
                        Color::DarkGray
                    })
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(text_color)
            };
            gutters.push(Line::styled(
                format!("{old:>digits$} {new:>digits$} {sign} "),
                Style::default().fg(color),
            ));
            let line_colors = colors
                .and_then(|colors| colors.get(line_index))
                .and_then(Option::as_ref);
            let mut code = code_line(&text, line_colors, style);
            // 白背景では、シンタックスハイライトも濃い色に置き換える
            self.diff_theme.recolor_tokens(&mut code.spans);
            lines.push(intraline::emphasize_changes(
                code,
                &file.lines,
                line_index,
                self.diff_theme,
            ));
        }
        let columns = Layout::horizontal([
            Constraint::Length((digits * 2 + 4) as u16),
            Constraint::Min(1),
        ])
        .split(inner);
        let (code_area, minimap_area) = if self.combined() {
            (columns[1], Rect::default())
        } else {
            minimap::split(columns[1])
        };
        if active && matches!(self.overlay, Overlay::None) {
            self.record_code_viewport(
                code_area,
                offset,
                self.horizontal,
                &lines,
                vec![0; lines.len()],
            );
        }
        frame.render_widget(Paragraph::new(gutters), columns[0]);
        // 追加・削除行は右端まで背景色を付ける。文字ごとの強調はこの上に重ねる。
        for (visible_row, line) in file
            .lines
            .iter()
            .skip(offset)
            .take(usize::from(inner.height))
            .enumerate()
        {
            let Some(background) = self.diff_theme.line_background(line.kind) else {
                continue;
            };
            let row = Rect::new(
                code_area.x,
                code_area.y + visible_row as u16,
                code_area.width,
                1,
            )
            .intersection(code_area);
            frame
                .buffer_mut()
                .set_style(row, Style::default().bg(background));
        }
        frame.render_widget(
            Paragraph::new(lines).scroll((0, self.horizontal)),
            code_area,
        );
        if active && matches!(self.overlay, Overlay::None) {
            for (visible_row, line) in file
                .lines
                .iter()
                .skip(offset)
                .take(usize::from(inner.height))
                .enumerate()
            {
                let row = offset + visible_row;
                if line.kind == LineKind::Header && self.context_gap_action(row, 0).is_some() {
                    let area = Rect::new(
                        code_area.x,
                        code_area.y + visible_row as u16,
                        code_area.width,
                        1,
                    )
                    .intersection(code_area);
                    self.draw_gap_controls(frame, area, row, &line.text);
                } else if line.kind == LineKind::Header && self.is_fold_summary(row) {
                    let area = Rect::new(
                        code_area.x,
                        code_area.y + visible_row as u16,
                        code_area.width,
                        1,
                    )
                    .intersection(code_area);
                    self.register_click(area, MouseAction::OpenFold(row));
                }
            }
        }
        if file.lines.is_empty() {
            frame.render_widget(
                Paragraph::new("テキスト差分はありません（バイナリなど）"),
                inner,
            );
        }
        self.draw_minimap(frame, minimap_area, &file.lines);
    }

    fn draw_picker(&self, frame: &mut Frame, picker: &Picker) {
        let area = popup(frame.area(), 94, 90);
        frame.render_widget(Clear, area);
        frame.render_widget(
            panel(
                &format!(
                    "選択先: {}  Tab:base/head Ctrl+T:ブランチ/コミット Enter:選択（両方選ぶと適用） Esc:戻る",
                    if picker.target == 0 { "base" } else { "head" }
                ),
                true,
            ),
            area,
        );
        let regions = Layout::vertical([
            Constraint::Length(3),
            Constraint::Length(2),
            Constraint::Min(1),
            Constraint::Length(1),
        ])
        .split(area.inner(Margin::new(2, 1)));
        let [target_tabs, list_tabs, _] = Layout::vertical([Constraint::Length(1); 3]).areas(regions[0]);
        self.draw_click_tabs(
            frame,
            target_tabs,
            &["base（比較元）", "head（比較先）"],
            picker.target,
        );
        let head = self.head_label();
        let commit_tab = format!("{head} のコミット");
        self.draw_click_tabs_with(
            frame,
            list_tabs,
            &["ブランチ", &commit_tab],
            usize::from(picker.commits),
            MouseAction::PickerList,
        );
        self.draw_click_buttons(
            frame,
            regions[3],
            &[("戻る", MouseAction::Key(KeyCode::Esc))],
        );
        let [current, field] =
            Layout::vertical([Constraint::Length(1), Constraint::Length(1)]).areas(regions[1]);
        let status = |index: usize| match &picker.picked[index] {
            Some(choice) => format!("{} ✓", clean(&choice.label)),
            None => "未選択".to_owned(),
        };
        let summary = format!("base: {}  →  head: {}", status(0), status(1));
        frame.render_widget(Paragraph::new(summary), current);
        draw_search_input(
            frame, field, "検索: ", &picker.query, Some(picker.caret), "", Style::default(),
        );
        let choices = self.picker_choices(picker);
        let more = picker.commits && self.commits.has_more();
        if choices.is_empty() {
            frame.render_widget(
                Paragraph::new(if picker.commits {
                    "一致するコミットはありません"
                } else if self.refs_job.is_some() {
                    "参照一覧を読み込み中…"
                } else {
                    "一致する参照はありません"
                }),
                regions[2],
            );
        } else {
            let mut items: Vec<ListItem> = choices
                .iter()
                .map(|choice| {
                    ListItem::new(format!("[{}] {}", clean(choice.kind), clean(&choice.label)))
                })
                .collect();
            if more {
                let label = format!("↓ さらに読み込む（最大 {COMMIT_LIMIT} 件）");
                items.push(ListItem::new(label).style(Style::default().fg(Color::Gray)));
            }
            let count = items.len();
            let mut state =
                ListState::default().with_selected(Some(picker.selected.min(items.len() - 1)));
            frame.render_stateful_widget(
                List::new(items).highlight_style(selected_style()),
                regions[2],
                &mut state,
            );
            self.register_list_rows(
                regions[2],
                state.offset(),
                count.saturating_sub(state.offset()),
            );
        }
    }

    fn draw_references(&self, frame: &mut Frame, tab: usize, selected: usize) {
        let area = popup(frame.area(), 94, 90);
        frame.render_widget(Clear, area);
        frame.render_widget(
            panel(
                &format!(
                    "{}  Tab:切替 j/k:選択 t:テスト除外 Enter:開く Esc:差分へ",
                    if tab == 0 { "参照元" } else { "参照先" }
                ),
                true,
            ),
            area,
        );
        let references = self.current().and_then(|file| {
            let (commit, _) = self.comparison.files[file].source(&self.comparison);
            self.indexes.get(commit)
        });
        let note_height = if references.and_then(ReferenceIndex::note).is_some() {
            if area.height >= 16 {
                4
            } else {
                2
            }
        } else {
            0
        };
        let regions = Layout::vertical([
            Constraint::Length(2),
            Constraint::Length(note_height),
            Constraint::Min(1),
            Constraint::Length(1),
        ])
        .split(area.inner(Margin::new(2, 1)));
        let result_area =
            self.result_preview_area(frame, regions[2], area.inner(Margin::new(2, 1)).height);
        self.draw_click_tabs(
            frame,
            regions[0],
            &[
                "参照元（このファイルを使う）",
                "参照先（このファイルが使う）",
            ],
            tab,
        );
        self.draw_click_buttons(
            frame,
            regions[3],
            &[
                ("開く", MouseAction::Key(KeyCode::Enter)),
                (
                    test_filter_label(self.exclude_test_refs),
                    MouseAction::ToggleTestReferences,
                ),
                ("戻る", MouseAction::Key(KeyCode::Esc)),
            ],
        );
        if self.current().is_none() {
            frame.render_widget(Paragraph::new("ファイルが選択されていません"), result_area);
            return;
        };
        let Some(references) = references else {
            let message = self
                .index_error
                .as_ref()
                .map(|error| format!("参照を読み込めません: {}", clean(error)))
                .unwrap_or_else(|| "参照を読み込み中… Escで差分へ戻れます".into());
            frame.render_widget(
                Paragraph::new(message).wrap(Wrap { trim: false }),
                result_area,
            );
            return;
        };
        if let Some(note) = references.note() {
            frame.render_widget(
                Paragraph::new(clean(note))
                    .style(Style::default().fg(Color::Gray))
                    .wrap(Wrap { trim: false }),
                regions[1],
            );
        }
        let items: Vec<ListItem> = self
            .references(tab)
            .map(|reference| {
                ListItem::new(format!(
                    "{}:{}  {}",
                    clean(&reference.path),
                    reference.line,
                    clean(&reference.text)
                ))
            })
            .collect();
        if items.is_empty() {
            frame.render_widget(Paragraph::new("該当する参照はありません"), result_area);
        } else {
            let count = items.len();
            let mut state = ListState::default().with_selected(Some(selected.min(items.len() - 1)));
            frame.render_stateful_widget(
                List::new(items).highlight_style(selected_style()),
                result_area,
                &mut state,
            );
            self.register_list_rows(
                result_area,
                state.offset(),
                count.saturating_sub(state.offset()),
            );
        }
    }

    fn draw_source(&self, frame: &mut Frame, source: &Source, pane: Rect) {
        let area = pane;
        frame.render_widget(Clear, area);
        let query = source
            .symbols
            .as_ref()
            .map(|search| {
                // 結果が複数あるときは、何件目かと n / N で移れることを示す
                let position = match search.position() {
                    Some((current, count)) if count > 1 => {
                        format!(" ({current}/{count}件 n/N:次/前)")
                    }
                    _ => String::new(),
                };
                format!(" 検索語: {}{position}", clean(search.query()))
            })
            .unwrap_or_default();
        let symbols_hint = if source.is_ignored_local() { "" } else { " s:名前を選ぶ d:定義 R:使用箇所" };
        let block = code_panel(
            source.code_view(),
            &format!(
                "{}{query}{}{symbols_hint} j/k ↑↓:移動 Esc:{}",
                source.path,
                if self.focus == Focus::Diff {
                    " [操作中]"
                } else {
                    ""
                },
                if source.from_browser {
                    "全ファイルへ"
                } else if source.from_diff {
                    "差分へ"
                } else if source.symbols.is_some() {
                    "ジャンプ元へ"
                } else if source.all_files.is_some() || source.return_focus.is_some() {
                    "元の画面へ"
                } else {
                    "ファイル一覧へ"
                }
            ),
            self.focus == Focus::Diff,
        );
        let regions =
            Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).split(block.inner(area));
        let inner = regions[0];
        frame.render_widget(block, area);
        let mut lines: Vec<Line> = source
            .lines
            .iter()
            .enumerate()
            .skip(source.offset)
            .take(inner.height as usize)
            .map(|(index, text)| {
                let hit = !source.find.query.is_empty() && text.contains(&source.find.query);
                let style = if hit || (!source.from_diff && index == source.matched) {
                    Style::default()
                        .bg(Color::DarkGray)
                        .add_modifier(Modifier::UNDERLINED)
                } else {
                    Style::default()
                };
                let mut line = code_line(
                    text,
                    source.colors.as_ref().and_then(|colors| colors.get(index)),
                    style,
                );
                self.diff_theme.recolor_tokens(&mut line.spans);
                line.spans.insert(
                    0,
                    Span::styled(
                        format!("{:>6}  ", index + 1),
                        Style::default().fg(Color::Gray),
                    ),
                );
                line
            })
            .collect();
        if source.symbols.is_some() {
            self.paint_source_changes(frame, inner, &source.commit, &source.path, source.offset, &mut lines);
        }
        let prefixes = source
            .lines
            .iter()
            .enumerate()
            .skip(source.offset)
            .take(lines.len())
            .map(|(index, _)| format!("{:>6}  ", index + 1).len())
            .collect();
        self.record_code_viewport(inner, source.offset, source.horizontal, &lines, prefixes);
        frame.render_widget(Paragraph::new(lines).scroll((0, source.horizontal)), inner);
        let buttons: &[_] = if source.symbols.is_some() {
            &[
                ("全ファイルで開く", MouseAction::RevealInBrowser),
                ("ジャンプ元へ戻る", MouseAction::Key(KeyCode::Esc)),
            ]
        } else if !source.from_browser && !source.from_diff {
            &[
                ("全ファイルで開く", MouseAction::RevealInBrowser),
                ("戻る", MouseAction::Key(KeyCode::Char('q'))),
            ]
        } else {
            &[("戻る", MouseAction::Key(KeyCode::Char('q')))]
        };
        self.draw_click_buttons(frame, regions[1], buttons);
    }
}

// Apply the same sanitization to tokens as to plain code. A malformed or incomplete
// result falls back to the original text, so coloring can never remove code.
fn code_line(text: &str, colors: Option<&Spans>, style: Style) -> Line<'static> {
    if let Some(colors) = colors {
        let spans: Vec<Span<'static>> = colors
            .iter()
            .map(|span| {
                let mut token_style = span.style;
                if style.bg.is_some() && token_style.fg == style.bg {
                    token_style.fg = Some(style.fg.unwrap_or(Color::Gray));
                }
                Span::styled(clean(&span.content), token_style)
            })
            .collect();
        if spans
            .iter()
            .flat_map(|span| span.content.chars())
            .eq(text.chars())
        {
            return Line::from(spans).style(style);
        }
    }
    Line::styled(text.to_owned(), style)
}

fn job_result<T>(job: &Job<T>) -> Option<std::result::Result<T, String>> {
    match job.try_recv() {
        Ok(result) => Some(result),
        Err(TryRecvError::Empty) => None,
        Err(TryRecvError::Disconnected) => Some(Err("読み込み処理が終了しました".into())),
    }
}

fn is_reveal_key(key: KeyEvent) -> bool {
    key.code == KeyCode::Char('E')
        && !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
}

fn is_test_filter_key(key: KeyEvent, browsing_results: bool) -> bool {
    key.code == KeyCode::Char('t')
        && (key.modifiers == KeyModifiers::CONTROL
            || (browsing_results && key.modifiers == KeyModifiers::NONE))
}

fn test_filter_label(exclude: bool) -> &'static str {
    if exclude {
        "テスト除外:ON"
    } else {
        "テスト除外:OFF"
    }
}

fn matching_refs<'a>(refs: &'a [RefChoice], query: &str) -> Vec<&'a RefChoice> {
    let query = query.to_lowercase();
    refs.iter()
        .filter(|choice| clean(&choice.label).to_lowercase().contains(&query))
        .collect()
}

fn short_ref(revision: &str) -> String {
    let full_commit = revision.len() == 40 && revision.bytes().all(|byte| byte.is_ascii_hexdigit());
    if full_commit {
        return revision[..7].to_owned();
    }
    clean(
        revision
            .strip_prefix("refs/heads/")
            .or_else(|| revision.strip_prefix("refs/remotes/"))
            .or_else(|| revision.strip_prefix("refs/tags/"))
            .unwrap_or(revision),
    )
}

fn shifted(position: usize, delta: isize, count: usize) -> usize {
    position
        .saturating_add_signed(delta)
        .min(count.saturating_sub(1))
}

/// 幅に収まらないパスは先頭を「…」に置き換え、末尾（ファイル名の側）を残す。
fn path_tail(path: &str, width: usize) -> String {
    if Span::raw(path).width() <= width {
        return path.to_owned();
    }
    let mut tail: Vec<char> = Vec::new();
    let mut used = 1; // 「…」の分
    for c in path.chars().rev() {
        let mut buffer = [0; 4];
        let cells = Span::raw(&*c.encode_utf8(&mut buffer)).width();
        if used + cells > width {
            break;
        }
        used += cells;
        tail.push(c);
    }
    tail.reverse();
    let tail: String = tail.into_iter().collect();
    format!("…{tail}")
}

fn clean(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

fn line_change_spans(counts: LineChanges) -> [Span<'static>; 3] {
    [
        Span::styled(format!("+{}", counts.added), Style::default().fg(Color::Green)),
        Span::raw(" "),
        Span::styled(format!("-{}", counts.removed), Style::default().fg(Color::Red)),
    ]
}

fn panel(title: &str, focused: bool) -> Block<'static> {
    bordered_panel(focused).title(clean(title))
}

fn code_panel(view: CodeView, title: &str, focused: bool) -> Block<'static> {
    let (label, color) = match view {
        CodeView::Diff => ("[差分]", Color::Cyan),
        CodeView::FullDiff => ("[全体＋差分]", Color::LightYellow),
        CodeView::Source => ("[ファイル全体]", Color::LightGreen),
        CodeView::HeadSource => ("[ソースのみ]", Color::LightGreen),
        CodeView::LocalIgnored => ("[Git無視・ローカル]", Color::LightRed),
    };
    bordered_panel(focused).title(Line::from(vec![
        Span::styled(
            label,
            Style::default()
                .fg(Color::Black)
                .bg(color)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(format!("  {}", clean(title))),
    ]))
}

fn bordered_panel(focused: bool) -> Block<'static> {
    Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(if focused {
            Color::Cyan
        } else {
            Color::DarkGray
        }))
}

fn selected_style() -> Style {
    Style::default()
        .fg(Color::Black)
        .bg(Color::Cyan)
        .add_modifier(Modifier::BOLD)
}

fn popup(area: Rect, width: u16, height: u16) -> Rect {
    let rows = Layout::vertical([
        Constraint::Percentage((100 - height) / 2),
        Constraint::Percentage(height),
        Constraint::Min(0),
    ])
    .split(area);
    Layout::horizontal([
        Constraint::Percentage((100 - width) / 2),
        Constraint::Percentage(width),
        Constraint::Min(0),
    ])
    .split(rows[1])[1]
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) struct Fixture(std::path::PathBuf);

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn wide_review_uses_fifteen_percent_for_the_file_list_with_a_minimum_width() {
        use ratatui::backend::TestBackend;

        let (_fixture, mut app) = app();
        for (width, expected) in [(80, 14), (120, 18), (240, 36)] {
            let mut terminal = Terminal::new(TestBackend::new(width, 24)).unwrap();
            terminal.draw(|frame| app.draw(frame)).unwrap();
            assert_eq!(app.mouse_panes[0].width, expected);
            assert_eq!(app.mouse_panes[1].width, width - expected);
        }
    }

    #[test]
    fn review_pane_width_can_be_adjusted_by_dragging_or_with_alt_arrows() {
        use ratatui::backend::TestBackend;

        let (_fixture, mut app) = app();
        let mut terminal = Terminal::new(TestBackend::new(120, 24)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let row = app.mouse_panes[0].y + 4;
        let left_mouse = |kind, column| MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        };
        let divider = app.mouse_panes[1].x - 1;
        assert!(!app.mouse(left_mouse(MouseEventKind::Down(MouseButton::Left), divider)));
        assert!(app.mouse(left_mouse(MouseEventKind::Drag(MouseButton::Left), 47)));
        terminal.draw(|frame| app.draw(frame)).unwrap();
        assert_eq!(app.mouse_panes[0].width, 48);
        assert!(app.mouse(left_mouse(MouseEventKind::Up(MouseButton::Left), 119)));
        terminal.draw(|frame| app.draw(frame)).unwrap();
        assert_eq!(app.mouse_panes[0].width, 72); // Clamp to 60%.

        assert!(!app.key(KeyEvent::new(KeyCode::Left, KeyModifiers::ALT)));
        terminal.draw(|frame| app.draw(frame)).unwrap();
        assert_eq!(app.mouse_panes[0].width, 66);

        let mut narrow = Terminal::new(TestBackend::new(60, 24)).unwrap();
        narrow.draw(|frame| app.draw(frame)).unwrap();
        assert!(!app.can_resize_panes());
        assert_eq!(app.mouse_panes[0].width, 60);
        assert_eq!(app.mouse_panes[1].y, app.mouse_panes[0].bottom());
        terminal.draw(|frame| app.draw(frame)).unwrap();
        assert_eq!(app.mouse_panes[0].width, 66);
    }

    pub(super) fn app() -> (Fixture, App) {
        use super::super::git::{DiffLine, FileDiff};
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "review-tui-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        let viewed = ViewedStore::load_at(path.clone(), path.join("viewed.json")).unwrap();
        let files = ["a.rs", "b.rs", "c.rs"]
            .iter()
            .map(|path| {
                let lines = vec![
                    DiffLine {
                        kind: LineKind::Removed,
                        text: "old needle".into(),
                        old_line: Some(12),
                        new_line: None,
                    },
                    DiffLine {
                        kind: LineKind::Added,
                        text: "new value".into(),
                        old_line: None,
                        new_line: Some(12),
                    },
                    DiffLine {
                        kind: LineKind::Context,
                        text: "second needle".into(),
                        old_line: Some(13),
                        new_line: Some(13),
                    },
                ];
                FileDiff::new((*path).into(), (*path).into(), 'M', "digest".into(), lines)
            })
            .collect();
        let app = App {
            repository: Repository {
                root: path.clone(),
                identity: path.clone(),
            },
            comparison: Comparison {
                base: "refs/heads/main".into(),
                head: "refs/heads/topic".into(),
                base_key: "refs/heads/main".into(),
                head_key: "refs/heads/topic".into(),
                merge_base: "basecommit".into(),
                head_commit: "headcommit".into(),
                files,
                worktree: false,
            },
            viewed,
            file_browser: Default::default(),
            file_tabs: Default::default(),
            all_files_memory: Default::default(),
            diff_query_caret: Default::default(),
            selected: 0,
            only_unviewed: false,
            collapsed: HashSet::new(),
            folder: None,
            focus: Focus::Diff,
            diff_offset: 0,
            cursor: Default::default(),
            horizontal: 0,
            query: String::new(),
            search_position: None,
            overlay: Overlay::None,
            error: None,
        notice: None,
            clipboard: None,
            refs: Vec::new(),
            refs_job: None,
        commits: Default::default(),
            indexes: HashMap::new(),
            exclude_test_refs: false,
            index_job: None,
            index_error: None,
            page_height: 10,
            help_max: 0,
            help_page: 1,
            history: Default::default(),
            diff_theme: Default::default(),
            settings: Default::default(),
            settings_path: path.join("settings.json"),
            colors: VecDeque::new(),
            result_preview: Default::default(),
            colors_job: None,
            code_viewport: Default::default(),
            mouse_down: None,
            mouse_dragged: false,
            expanded: None,
            context_job: None,
            head_source_job: None,
            context_attempt: None,
            context_history: HashMap::new(),
            mouse_targets: Default::default(),
            mouse_panes: Default::default(),
            file_pane_percent: DEFAULT_FILE_PANE_PERCENT,
            exit_requested: false,
            worktree_return: None,
            esc_armed: false,
            help_query: String::new(),
            help_caret: SearchCaret::default(),
            help_editing: false,
            flat_files: false,
            combined_diff: false,
        };
        (Fixture(path), app)
    }

    pub(super) fn press(app: &mut App, code: KeyCode) -> bool {
        app.key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    #[test]
    fn escape_focuses_files_without_changing_diff_position() {
        let (_fixture, mut app) = app();
        app.selected = 1;
        app.diff_offset = 2;
        app.horizontal = 8;
        app.focus = Focus::Diff;
        app.query = "needle".into();
        // 1 回目は検索を解除するだけで、右ペインに留まる
        assert!(!press(&mut app, KeyCode::Esc));
        assert!(app.focus == Focus::Diff);
        assert!(app.query.is_empty());
        // ほかのキーを挟むと、また 1 回目から数え直す
        press(&mut app, KeyCode::Char('l'));
        press(&mut app, KeyCode::Esc);
        assert!(app.focus == Focus::Diff);
        app.horizontal = 8;
        for _ in 0..2 {
            assert!(!press(&mut app, KeyCode::Esc));
            assert!(app.focus == Focus::Files);
            assert_eq!((app.selected, app.diff_offset, app.horizontal), (1, 2, 8));
        }
        press(&mut app, KeyCode::Tab);
        assert!(app.focus == Focus::Diff);
        assert_eq!((app.selected, app.diff_offset, app.horizontal), (1, 2, 8));
    }

    #[test]
    fn q_does_not_quit_but_vim_style_colon_q_does() {
        let (_fixture, mut app) = app();
        for focus in [Focus::Files, Focus::Diff] {
            app.focus = focus;
            assert!(!press(&mut app, KeyCode::Char('q')));
        }
        press(&mut app, KeyCode::Char(':'));
        press(&mut app, KeyCode::Char('z'));
        assert!(!press(&mut app, KeyCode::Enter));
        assert!(app.error.as_deref().is_some_and(|error| error.contains(":z")));
        press(&mut app, KeyCode::Char(':'));
        press(&mut app, KeyCode::Char('q'));
        press(&mut app, KeyCode::Esc);
        assert!(matches!(app.overlay, Overlay::None));
        press(&mut app, KeyCode::Char(':'));
        press(&mut app, KeyCode::Char('q'));
        assert!(press(&mut app, KeyCode::Enter));
    }

    #[test]
    fn search_and_reference_modals_restore_the_origin_pane_and_selection() {
        for focus in [Focus::Files, Focus::Diff] {
            let (_fixture, mut app) = app();
            app.focus = focus;
            app.cursor.position = Some(cursor::Position { row: 1, byte: 0 });
            app.cursor.anchor = app.cursor.position;
            for overlay in [
                Overlay::Search("needle".into()),
                Overlay::References {
                    tab: 0,
                    selected: 0,
                },
            ] {
                app.overlay = overlay;
                press(&mut app, KeyCode::Tab);
                press(&mut app, KeyCode::Esc);
                assert!(matches!(app.overlay, Overlay::None));
                assert!(app.focus == focus);
                assert_eq!(app.cursor.anchor, app.cursor.position);
            }
            for close in [KeyCode::Esc, KeyCode::Char('q')] {
                let mut source = Source::new("commit".into(), "a.rs".into(), 1, "source".into());
                source.return_focus = Some(focus);
                app.overlay = Overlay::Source(source);
                app.focus = Focus::Diff;
                press(&mut app, close);
                assert!(matches!(app.overlay, Overlay::None));
                assert!(app.focus == focus);
                assert_eq!(app.cursor.anchor, app.cursor.position);
            }
        }
    }

    #[test]
    fn file_focus_search_and_source_return_preserve_expected_position() {
        let (_fixture, mut app) = app();
        press(&mut app, KeyCode::Down);
        assert_eq!(app.diff_offset, 1);
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Down);
        assert_eq!(app.current(), Some(1));
        assert_eq!(app.diff_offset, 0);
        app.query = "needle".into();
        press(&mut app, KeyCode::Char('n'));
        assert_eq!(app.cursor.position.unwrap().row, 2);
        assert_eq!(app.diff_offset, 0);
        press(&mut app, KeyCode::Char('n'));
        assert_eq!(app.cursor.position.unwrap().row, 0);
        press(&mut app, KeyCode::Char('N'));
        assert_eq!(app.cursor.position.unwrap().row, 2);
        assert_eq!(app.diff_offset, 0);
        app.horizontal = 8;
        app.overlay = Overlay::Source(Source {
            find: Box::default(),
            commit: "headcommit".into(),
            symbols: None,
            all_files: None,
            return_focus: None,
            from_browser: false,
            from_diff: false,
            path: "a.rs".into(),
            lines: vec!["source".into()],
            offset: 0,
            matched: 0,
            horizontal: 0,
            colors: None,
            colors_job: None,
            cursor: Default::default(),
        });
        press(&mut app, KeyCode::Right);
        press(&mut app, KeyCode::Esc);
        assert!(matches!(app.overlay, Overlay::None));
        assert_eq!(app.current(), Some(1));
        assert_eq!(app.diff_offset, 0);
        assert_eq!(app.horizontal, 8);
        assert!(app.key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)));
    }

    #[test]
    fn header_shows_comparison_and_open_file_line_counts() {
        use ratatui::backend::TestBackend;
        let (_fixture, mut app) = app();
        app.comparison.files[1].line_changes.added = 4;
        let mut terminal = Terminal::new(TestBackend::new(70, 20)).unwrap();
        let mut header = |app: &mut App| {
            let frame = terminal.draw(|frame| app.draw(frame)).unwrap();
            (0..70)
                .map(|x| frame.buffer[(x, 1)].symbol())
                .collect::<String>()
                .chars()
                .filter(|ch| !ch.is_whitespace())
                .collect::<String>()
        };
        assert!(header(&mut app).contains("全体+6-3このファイル+1-1"));
        app.file_browser.query = "b.rs".into();
        assert!(header(&mut app).contains("全体+6-3このファイル+4-1"));
        app.overlay = Overlay::Source(Source::new(
            "headcommit".into(), "plain.txt".into(), 1, "unchanged".into(),
        ));
        assert!(header(&mut app).contains("全体+6-3このファイル+0-0"));
        app.comparison.files[1].old_path = "old.rs".into();
        app.overlay = Overlay::Source(Source::new(
            "basecommit".into(), "old.rs".into(), 1, "old".into(),
        ));
        assert!(header(&mut app).contains("全体+6-3このファイル+4-1"));
    }

    #[test]
    fn combined_diff_shows_both_files_and_search_wraps_between_them() {
        use ratatui::backend::TestBackend;
        let (_fixture, mut app) = app();
        press(&mut app, KeyCode::Char('D'));
        let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
        terminal.draw(|f| app.draw(f)).unwrap();
        let buffer = terminal.backend().buffer();
        let screen: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
        for file in &app.comparison.files {
            assert!(screen.contains(&format!("━━ {}", file.path())));
        }
        // 短いパスでも、見出しの帯は右ペインの端まで続く。
        let right = app.mouse_panes[1].right() - 2;
        let bands = (0..buffer.area.height)
            .filter(|&y| buffer[(right, y)].bg == Color::Rgb(49, 73, 97))
            .count();
        assert_eq!(bands, app.comparison.files.len());
        press(&mut app, KeyCode::Char('/'));
        for ch in "needle".chars() {
            press(&mut app, KeyCode::Char(ch));
        }
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.search_position, Some((1, 6)));
        for (key, file, row, ordinal) in [('N', 2, 2, 6), ('n', 0, 0, 1), ('n', 0, 2, 2), ('n', 1, 0, 3)] {
            press(&mut app, KeyCode::Char(key));
            assert_eq!(app.search_position, Some((ordinal, 6)));
            assert_eq!(app.current(), Some(file));
            assert_eq!(app.cursor.position.unwrap().row, row);
        }
        press(&mut app, KeyCode::Char('D'));
        press(&mut app, KeyCode::Char('N'));
        assert_eq!(app.current(), Some(1));
        assert_eq!(app.cursor.position.unwrap().row, 2);
        assert_eq!(app.search_position, Some((2, 2)));
        app.query = "no such line".into();
        app.search(false, true);
        assert_eq!(app.search_position, Some((0, 0)));
    }

    #[test]
    fn source_search_cancel_and_submit_do_not_add_a_back_step() {
        let (_fixture, mut app) = app();
        let source = Source::new("headcommit".into(), "file.rs".into(), 1, "first\n名前 hit\nnext hit".into());
        app.overlay = Overlay::Source(source);
        press(&mut app, KeyCode::Char('/'));
        press(&mut app, KeyCode::Char('x'));
        press(&mut app, KeyCode::Esc);
        assert!(matches!(&app.overlay, Overlay::Source(s) if s.find.query.is_empty()));
        press(&mut app, KeyCode::Char('/'));
        for c in "hit".chars() { press(&mut app, KeyCode::Char(c)); }
        press(&mut app, KeyCode::Enter);
        assert!(matches!(&app.overlay, Overlay::Source(s) if s.cursor.position == Some(cursor::Position { row: 1, byte: "名前 ".len() }) && s.find.hits.len() == 2));
        press(&mut app, KeyCode::Char('n'));
        assert!(matches!(&app.overlay, Overlay::Source(s) if s.find.ordinal == 2));
        press(&mut app, KeyCode::Char('N'));
        assert!(matches!(&app.overlay, Overlay::Source(s) if s.find.ordinal == 1));
        press(&mut app, KeyCode::Esc);
        assert!(matches!(app.overlay, Overlay::None));
    }

    #[test]
    fn slash_search_centers_an_offscreen_match() {
        let (_fixture, mut app) = app();
        let index = app.current().unwrap();
        let lines = &mut app.comparison.files[index].lines;
        let mut line = lines[0].clone();
        line.kind = LineKind::Context;
        line.text = "other".into();
        *lines = vec![line; 40];
        lines[20].text = "a needle".into();
        app.focus = Focus::Files;
        app.page_height = 10;
        press(&mut app, KeyCode::Char('/'));
        for ch in "needle".chars() {
            press(&mut app, KeyCode::Char(ch));
        }
        press(&mut app, KeyCode::Enter);
        assert!(app.focus == Focus::Diff);
        assert_eq!(app.diff_offset, 15);
        assert_eq!(app.cursor.position, Some(cursor::Position { row: 20, byte: 2 }));
    }

    #[test]
    fn failed_comparison_keeps_existing_diff() {
        let (_fixture, mut app) = app();
        app.selected = 1;
        app.diff_offset = 2;
        app.refs.push(RefChoice {
            label: "invalid".into(),
            revision: "missing".into(),
            kind: "branch",
        });
        app.overlay = Overlay::Branches(app.new_picker());
        // base に壊れた参照を選び、head は今のまま
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Enter);
        assert!(app.error.is_none());
        assert!(matches!(&app.overlay, Overlay::Branches(picker) if picker.target == 1));
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.comparison.base, "refs/heads/main");
        assert_eq!(app.current(), Some(1));
        assert_eq!(app.diff_offset, 2);
        assert!(app.error.is_some());
        assert!(matches!(app.overlay, Overlay::Branches(_)));
    }

    #[test]
    fn filtering_keeps_the_nearest_remaining_file() {
        let (fixture, mut app) = app();
        let state = serde_json::json!({ "comparisons": [{ "repository": fixture.0, "base": "refs/heads/main", "head": "refs/heads/topic", "files": {"b.rs": "digest"} }] });
        std::fs::write(
            fixture.0.join("viewed.json"),
            serde_json::to_vec(&state).unwrap(),
        )
        .unwrap();
        app.viewed =
            ViewedStore::load_at(fixture.0.clone(), fixture.0.join("viewed.json")).unwrap();
        app.selected = 1;
        press(&mut app, KeyCode::Char('u'));
        assert_eq!(app.current(), Some(2));
        press(&mut app, KeyCode::Char('u'));
        assert_eq!(app.current(), Some(2));
    }

    #[test]
    fn ctrl_t_lists_head_commits_and_down_loads_more_up_to_the_limit() {
        let (_fixture, mut app) = app();
        let root = app.repository.root.clone();
        let git = |args: &[&str]| {
            let output = std::process::Command::new("git").current_dir(&root).args(args).output().unwrap();
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            String::from_utf8(output.stdout).unwrap().trim().to_owned()
        };
        git(&["init", "-q"]);
        for index in 0..105 {
            let message = format!("change {index}");
            git(&["-c", "user.name=test", "-c", "user.email=test@example.invalid", "commit", "-q", "--allow-empty", "-m", &message]);
        }
        app.comparison.head = "HEAD".into();
        app.comparison.head_commit = git(&["rev-parse", "HEAD"]);
        app.focus = Focus::Files;
        press(&mut app, KeyCode::Char('b'));
        let ctrl_t = KeyEvent::new(KeyCode::Char('t'), KeyModifiers::CONTROL);
        assert!(!app.key(ctrl_t));
        assert!(matches!(&app.overlay, Overlay::Branches(picker) if picker.commits));
        assert_eq!(app.commits.choices.len(), COMMIT_PAGE);
        assert!(app.commits.choices[0].label.contains("change 104"));
        // 先頭の「今のまま」の項目のぶん、1 行多い
        for _ in 0..=COMMIT_PAGE {
            press(&mut app, KeyCode::Down);
        }
        assert_eq!(app.commits.choices.len(), COMMIT_PAGE * 2);
        assert!(matches!(&app.overlay, Overlay::Branches(picker) if picker.selected == COMMIT_PAGE + 1));
        for _ in 0..200 {
            press(&mut app, KeyCode::Down);
        }
        assert_eq!(app.commits.choices.len(), COMMIT_LIMIT);
        assert!(!app.commits.has_more());

        // コミットも検索で絞り込み、Enter で比較元にできる
        for character in "change 100".chars() {
            press(&mut app, KeyCode::Char(character));
        }
        press(&mut app, KeyCode::Enter);
        // base を選ぶと head の選択に移り、先頭の「今のまま」で適用する
        assert!(matches!(&app.overlay, Overlay::Branches(picker) if picker.target == 1 && picker.query.is_empty()));
        press(&mut app, KeyCode::Enter);
        assert!(matches!(app.overlay, Overlay::None), "{:?}", app.error);
        let expected = git(&["rev-parse", "HEAD~4"]);
        assert_eq!(app.comparison.base, expected);
        assert_eq!(short_ref(&app.comparison.base), expected[..7]);

        // 戻すとブランチの一覧になる
        press(&mut app, KeyCode::Char('b'));
        assert!(!app.key(ctrl_t));
        assert!(!app.key(ctrl_t));
        assert!(matches!(&app.overlay, Overlay::Branches(picker) if !picker.commits));
    }

    #[test]
    fn all_overlays_render_in_short_and_narrow_terminals() {
        use ratatui::backend::TestBackend;
        let (_fixture, mut app) = app();
        for width in [1, 10, 30, 80] {
            for height in [1, 5, 12, 30] {
                for overlay in [
                    Overlay::None,
                    Overlay::Help(0),
                    Overlay::Search("needle".into()),
                    Overlay::Branches(app.new_picker()),
                    Overlay::References {
                        tab: 1,
                        selected: 0,
                    },
                    Overlay::Source(Source {
                        find: Box::default(),
                        commit: "headcommit".into(),
                        symbols: None,
                        all_files: None,
                        return_focus: None,
                        from_browser: false,
                        from_diff: false,
                        path: "control\x1b.rs".into(),
                        lines: vec!["text".into()],
                        offset: 0,
                        matched: 0,
                        horizontal: 0,
                        colors: None,
                        colors_job: None,
                        cursor: Default::default(),
                    }),
                ] {
                    app.overlay = overlay;
                    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
                    terminal.draw(|frame| app.draw(frame)).unwrap();
                }
            }
        }
    }

    #[test]
    fn help_can_scroll_to_exit_controls_on_a_short_terminal() {
        use ratatui::backend::TestBackend;
        let (_fixture, mut app) = app();
        press(&mut app, KeyCode::Char('?'));
        let mut terminal = Terminal::new(TestBackend::new(55, 16)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        assert!(app.help_max > 0);
        press(&mut app, KeyCode::End);
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let buffer = terminal.backend().buffer();
        let text: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
        assert!(text.contains("Ctrl+C"), "{text}");
        press(&mut app, KeyCode::Esc);
        assert!(matches!(app.overlay, Overlay::None));
    }

    #[test]
    fn horizontal_scroll_keeps_line_numbers_and_diff_signs_visible() {
        use ratatui::backend::TestBackend;
        let (_fixture, mut app) = app();
        app.horizontal = 4;
        let mut terminal = Terminal::new(TestBackend::new(100, 20)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let buffer = terminal.backend().buffer();
        let rows: Vec<String> = (0..20)
            .map(|y| (0..100).map(|x| buffer[(x, y)].symbol()).collect())
            .collect();
        assert!(rows.iter().any(|row| row.contains("12     -")), "{rows:?}");
        assert!(rows.iter().any(|row| row.contains("12 +")), "{rows:?}");
        assert!(buffer
            .content
            .iter()
            .any(|cell| cell.symbol() == "-" && cell.fg == Color::Red));
        assert!(buffer
            .content
            .iter()
            .any(|cell| cell.symbol() == "+" && cell.fg == Color::Green));
    }

    #[test]
    fn diff_jobs_are_single_cached_and_ignore_results_from_another_comparison() {
        let (_fixture, mut app) = app();
        let key = app.color_key(0);
        let (tx, rx) = mpsc::channel();
        app.colors_job = Some((key.clone(), rx));
        app.selected = 1;
        app.start_colors();
        assert!(app
            .colors_job
            .as_ref()
            .is_some_and(|(active, _)| active == &key));
        app.comparison.head_commit = "different-head".into();
        // Avoid starting an unrelated real Git job after rejecting the stale result.
        app.comparison.files[1].old_path = "b.txt".into();
        app.comparison.files[1].new_path = "b.txt".into();
        tx.send(Ok(vec![Some(vec![Span::raw("stale")])])).unwrap();
        app.poll_jobs();
        assert!(app.colors.is_empty());
        assert!(app.colors_job.is_none());

        app.selected = 0;
        for version in 0..8 {
            app.comparison.files[0].digest = format!("version-{version}");
            let key = app.color_key(0);
            let (tx, rx) = mpsc::channel();
            app.colors_job = Some((key, rx));
            tx.send(Ok(Vec::new())).unwrap();
            app.poll_jobs();
            assert!(
                app.colors_job.is_none(),
                "cached files must not start another worker"
            );
        }
        assert_eq!(app.colors.len(), 6);
        assert_eq!(app.colors.front().unwrap().0.digest, "version-2");
        assert_eq!(app.colors.back().unwrap().0.digest, "version-7");
    }

    #[test]
    fn syntax_tokens_keep_diff_gutters_search_and_horizontal_clipping() {
        use ratatui::backend::TestBackend;
        let (_fixture, mut app) = app();
        let key = app.color_key(0);
        app.colors.push_back((
            key,
            vec![
                None,
                Some(vec![
                    Span::styled("new", Style::default().fg(Color::Magenta)),
                    Span::raw(" value"),
                ]),
                None,
            ],
        ));
        let mut terminal = Terminal::new(TestBackend::new(100, 20)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let buffer = terminal.backend().buffer();
        for (symbol, background) in [("v", intraline::ADDED_LINE), ("o", intraline::REMOVED_LINE)] {
            assert!(buffer.content.iter().any(|cell| cell.symbol() == symbol
                && cell.fg == intraline::CODE_FOREGROUND
                && cell.bg == background));
        }
        assert!(buffer.content.iter().any(|cell| cell.symbol() == "n"
            && cell.fg == Color::Magenta));

        app.query = "new".into();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let buffer = terminal.backend().buffer();
        assert!(buffer.content.iter().any(|cell| cell.symbol() == "n"
            && cell.fg == Color::Magenta
            && cell.bg == Color::DarkGray));
        assert!(buffer
            .content
            .iter()
            .any(|cell| cell.symbol() == "+" && cell.fg == Color::Green));
        assert!(buffer
            .content
            .iter()
            .any(|cell| cell.symbol() == "-" && cell.fg == Color::Red));
        app.horizontal = 4;
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let buffer = terminal.backend().buffer();
        let rows: Vec<String> = (0..20)
            .map(|y| (0..100).map(|x| buffer[(x, y)].symbol()).collect())
            .collect();
        assert!(
            rows.iter().any(|row| row.contains("12 + value")),
            "{rows:?}"
        );
    }

    #[test]
    fn light_diff_colors_the_whole_row_and_distinguishes_inline_edits() {
        use ratatui::backend::TestBackend;
        let (_fixture, mut app) = app();
        app.diff_theme = intraline::DiffTheme::Light;
        app.comparison.files[0].lines[0].text = "terms: 7,".into();
        app.comparison.files[0].lines[1].text = "terms: 7.6,".into();
        let key = app.color_key(0);
        app.colors.push_back((
            key,
            vec![
                None,
                Some(vec![
                    Span::raw("terms: "),
                    Span::styled("7.6", Style::default().fg(highlight::CONSTANT)),
                    Span::raw(","),
                ]),
                None,
            ],
        ));
        let mut terminal = Terminal::new(TestBackend::new(100, 20)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let buffer = terminal.backend().buffer();
        let added = Color::Rgb(230, 249, 235);
        let removed = Color::Rgb(255, 235, 233);
        let (x, y) = (0..20)
            .flat_map(|y| (0..100).map(move |x| (x, y)))
            .find(|&(x, y)| buffer[(x, y)].symbol() == "t" && buffer[(x, y)].bg == added)
            .unwrap();
        assert_eq!(buffer[(x, y - 1)].bg, removed);
        assert_eq!(buffer[(x, y)].fg, Color::Rgb(31, 35, 40));
        assert!(buffer.content.iter().filter(|cell| cell.bg == added).count() > 30);
        assert_eq!(buffer[(x + 7, y)].symbol(), "7");
        assert_eq!(buffer[(x + 7, y)].bg, added);
        assert_eq!(buffer[(x + 8, y)].symbol(), ".");
        assert_eq!(buffer[(x + 8, y)].bg, Color::Rgb(173, 228, 190));
        assert_eq!(buffer[(x + 9, y)].fg, Color::Rgb(124, 53, 14));
        assert_eq!(buffer[(x, y + 1)].bg, Color::Reset);
    }

    #[test]
    fn source_match_keeps_syntax_foreground_and_diff_position() {
        use ratatui::backend::TestBackend;
        let (_fixture, mut app) = app();
        app.diff_offset = 2;
        app.horizontal = 8;
        app.overlay = Overlay::Source(Source {
            find: Box::default(),
            commit: "headcommit".into(),
            symbols: None,
            all_files: None,
            return_focus: None,
            from_browser: false,
            from_diff: false,
            path: "a.rs".into(),
            lines: vec!["fn main() {}".into()],
            offset: 0,
            matched: 0,
            horizontal: 0,
            colors: Some(vec![vec![
                Span::styled("fn", Style::default().fg(Color::Magenta)),
                Span::raw(" main() {}"),
            ]]),
            colors_job: None,
            cursor: Default::default(),
        });
        let mut terminal = Terminal::new(TestBackend::new(100, 20)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let buffer = terminal.backend().buffer();
        assert!(buffer.content.iter().any(|cell| cell.symbol() == "f"
            && cell.fg == Color::Magenta
            && cell.bg == Color::DarkGray
            && cell.modifier.contains(Modifier::UNDERLINED)));
        press(&mut app, KeyCode::Esc);
        assert_eq!(app.diff_offset, 2);
        assert_eq!(app.horizontal, 8);
    }

    #[test]
    fn matched_comments_remain_visible_against_the_highlight_background() {
        let spans = vec![Span::styled(
            "// comment",
            Style::default().fg(Color::DarkGray),
        )];
        let diff = code_line(
            "// comment",
            Some(&spans),
            Style::default().fg(Color::Green).bg(Color::DarkGray),
        );
        assert_eq!(diff.spans[0].style.fg, Some(Color::Green));
        let source = code_line(
            "// comment",
            Some(&spans),
            Style::default().bg(Color::DarkGray),
        );
        assert_eq!(source.spans[0].style.fg, Some(Color::Gray));
    }

    #[test]
    fn token_sanitization_preserves_visible_text_and_falls_back_on_incomplete_results() {
        let spans = vec![
            Span::styled("fn\x1b\t", Style::default().fg(Color::Magenta)),
            Span::raw(" name"),
        ];
        let line = code_line("fn   name", Some(&spans), Style::default());
        assert_eq!(line.to_string(), "fn   name");
        assert_eq!(line.spans[0].style.fg, Some(Color::Magenta));
        let incomplete = vec![Span::raw("fn")];
        assert_eq!(
            code_line("fn main() {}", Some(&incomplete), Style::default()).to_string(),
            "fn main() {}"
        );
    }

    #[test]
    fn repository_text_cannot_inject_terminal_controls() {
        assert_eq!(clean("a\x1b[31m\t\r\n\x7fb"), "a [31m    b");
        assert!(!clean("\x1b\u{009b}\0").chars().any(char::is_control));
    }

    #[test]
    fn movement_is_safe_for_empty_lists_and_large_offsets() {
        assert_eq!(shifted(0, -1, 0), 0);
        assert_eq!(shifted(0, 1, 0), 0);
        assert_eq!(shifted(usize::MAX, 1, 3), 2);
        assert_eq!(shifted(2, -1, 3), 1);
    }

    #[test]
    fn popups_fit_tiny_terminals() {
        for width in 0..12 {
            for height in 0..8 {
                let area = Rect::new(0, 0, width, height);
                let popup = popup(area, 94, 90);
                assert!(popup.right() <= area.right());
                assert!(popup.bottom() <= area.bottom());
            }
        }
    }
}
