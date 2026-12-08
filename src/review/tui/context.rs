//! Desktop context expansion is egui-specific; build terminal-only display rows from its hunk ranges.
use super::super::git::{DiffLine, FileDiff};
use super::*;

const EXPAND_STEP: usize = 20;

#[derive(Clone, Copy)]
pub(super) struct Gap {
    old: u32,
    new: u32,
    len: usize,
    pub(super) top: bool,
    bottom: bool,
}

pub(super) struct Expanded {
    pub(super) key: ColorKey,
    source: Vec<String>,
    original: FileDiff,
    file: FileDiff,
    pub(super) gaps: HashMap<usize, Gap>,
    /// 全開になった区間の先頭と末尾（折りたたみ前の行）
    opened: Vec<(usize, usize, (u32, u32))>,
    revealed: HashMap<(u32, u32), (usize, usize)>,
    full: bool,
    /// 閉じているブロックの先頭の行
    pub(super) folded: HashSet<fold::FoldKey>,
    /// 折りたたむ前の行。ブロックの範囲はこの行で決める
    unfolded: Vec<DiffLine>,
    /// 表示する行ごとの、折りたたむ前の行の位置。折りたたみの案内の行は None
    origins: Vec<Option<usize>>,
    /// 折りたたみの案内の行の位置から、そのブロックのキーを引く表
    pub(super) fold_summaries: HashMap<usize, fold::FoldKey>,
}

/// 表示の行を作り直す前後で、カーソルの位置を保つための目印
struct CursorAnchor {
    line: fold::FoldKey,
    byte: usize,
    screen_row: usize,
}

pub(super) struct OpenedContext {
    revealed: HashMap<(u32, u32), (usize, usize)>,
    full: bool,
    folded: HashSet<fold::FoldKey>,
}

impl Expanded {
    pub(super) fn is_full(&self) -> bool {
        self.full
    }

    fn new(key: ColorKey, file: FileDiff, text: String) -> Self {
        let mut result = Self {
            key,
            source: text.lines().map(str::to_owned).collect(),
            original: file.clone(),
            file,
            gaps: HashMap::new(),
            opened: Vec::new(),
            revealed: HashMap::new(),
            full: false,
            folded: HashSet::new(),
            unfolded: Vec::new(),
            origins: Vec::new(),
            fold_summaries: HashMap::new(),
        };
        result.rebuild();
        result
    }
    fn gap(&mut self, old: u32, new: u32, len: usize, top: bool, bottom: bool) {
        if len == 0 {
            return;
        }
        let (front, back) = self.revealed.get(&(old, new)).copied().unwrap_or_default();
        let front = if self.full { len } else { front.min(len) };
        let back = back.min(len - front);
        let start_row = self.file.lines.len();
        for offset in 0..front {
            self.context(old, new, offset);
        }
        let hidden = len - front - back;
        if hidden > 0 {
            self.gaps.insert(
                self.file.lines.len(),
                Gap {
                    old,
                    new,
                    len,
                    top,
                    bottom,
                },
            );
            self.file.lines.push(DiffLine {
                kind: LineKind::Header,
                text: if hidden <= EXPAND_STEP {
                    format!("[全{hidden}行を表示]")
                } else if top {
                    format!("↑ 20行  [全{hidden}行を表示]")
                } else if bottom {
                    format!("↓ 20行  [全{hidden}行を表示]")
                } else {
                    format!("↓ 20行  ↑ 20行  [全{hidden}行を表示]")
                },
                old_line: None,
                new_line: None,
            });
        }
        for offset in len - back..len {
            self.context(old, new, offset);
        }
        if !self.full && hidden == 0 && self.file.lines.len() > start_row {
            let end = self.file.lines.len() - 1;
            self.opened.push((start_row, end, (old, new)));
        }
    }
    fn context(&mut self, old: u32, new: u32, offset: usize) {
        let n = new + offset as u32;
        if let Some(text) = self.source.get(n.saturating_sub(1) as usize) {
            self.file.lines.push(DiffLine {
                kind: LineKind::Context,
                text: text.clone(),
                old_line: Some(old + offset as u32),
                new_line: Some(n),
            });
        }
    }
    pub(super) fn rebuild(&mut self) {
        self.file.lines.clear();
        self.gaps.clear();
        self.opened.clear();
        let mut end = (1u32, 1u32);
        let mut seen = false;
        for line in self.original.lines.clone() {
            // 行番号が飛んだ分だけ、旧側・新側に共通の省略区間がある。
            let gap = if let Some(old) = line.old_line {
                old.saturating_sub(end.0)
            } else if let Some(new) = line.new_line {
                new.saturating_sub(end.1)
            } else {
                self.file.lines.push(line);
                continue;
            };
            self.gap(end.0, end.1, gap as usize, !seen, false);
            end.0 += gap + u32::from(line.old_line.is_some());
            end.1 += gap + u32::from(line.new_line.is_some());
            seen = true;
            self.file.lines.push(line);
        }
        let remaining = self.source.len().saturating_sub((end.1 - 1) as usize);
        self.gap(end.0, end.1, remaining, false, true);
        self.apply_folds();
        use std::hash::{Hash, Hasher};
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        for line in &self.file.lines {
            line.text.hash(&mut hash);
            line.old_line.hash(&mut hash);
            line.new_line.hash(&mut hash);
        }
        self.file.digest = format!("{}:context:{}", self.key.digest, hash.finish());
    }
}

impl Expanded {
    /// 閉じたブロックを案内の行に置き換え、省略区間の行の位置も付け直す。
    fn apply_folds(&mut self) {
        self.unfolded = std::mem::take(&mut self.file.lines);
        let (shown, origins, summaries) = fold::apply_folds(&self.unfolded, &self.folded);
        let mut gaps = HashMap::new();
        for (row, origin) in origins.iter().enumerate() {
            if let Some(gap) = origin.and_then(|origin| self.gaps.get(&origin)) {
                gaps.insert(row, *gap);
            }
        }
        self.gaps = gaps;
        self.file.lines = shown;
        self.origins = origins;
        self.fold_summaries = summaries;
    }

    pub(super) fn unfolded_lines(&self) -> &[DiffLine] {
        &self.unfolded
    }

    /// 表示中の行に対応する、折りたたむ前の行の位置。
    pub(super) fn unfolded_index(&self, row: usize) -> Option<usize> {
        self.origins.get(row).copied().flatten()
    }

    /// 折りたたむ前の行が表示される位置。閉じたブロックの中なら、そのブロックの先頭の位置。
    pub(super) fn visible_row(&self, line: usize) -> Option<usize> {
        let mut nearest = None;
        for (row, origin) in self.origins.iter().enumerate() {
            match origin {
                Some(origin) if *origin == line => return Some(row),
                Some(origin) if *origin < line => nearest = Some(row),
                Some(_) => break,
                None => {}
            }
        }
        nearest
    }
}

impl App {
    fn load_search_context(&self, index: usize) -> Option<Expanded> {
        let original = &self.comparison.files[index];
        if original.status == 'D' || self.expanded_file(index).is_some() {
            return None;
        }
        let text = self.repository.file_text(&self.comparison.head_commit, &original.new_path).ok()?;
        let mut e = Expanded::new(self.original_color_key(index), original.clone(), text);
        if let Some(saved) = self.context_history.get(&e.key) {
            e.revealed.clone_from(&saved.revealed);
            e.folded.clone_from(&saved.folded);
            e.full = saved.full;
            e.rebuild();
        }
        Some(e)
    }

    /// 一致行を表示順に数え、カーソル位置を境に移動先を選ぶ。省略区間でも一致した行ごとに1件とする。
    pub(super) fn counted_match(
        &mut self, files: &[usize], current: usize, start: usize, backwards: bool, include_current: bool,
    ) -> Option<(usize, usize, bool, usize, usize)> {
        let mut total = 0;
        let mut direct = None;
        let mut wrap = None;
        for &index in files {
            let loaded = self.load_search_context(index);
            let expanded = loaded.as_ref().or_else(|| self.expanded_file(index));
            let original = &self.comparison.files[index];
            let file = expanded.map_or(original, |e| &e.file);
            let boundary = if index == current && loaded.is_some() {
                original.lines.get(start).and_then(|line| file.lines.iter().position(|shown|
                    shown.kind == line.kind && fold::fold_key(shown) == fold::fold_key(line)
                )).unwrap_or(0)
            } else { start };
            let mut candidate = None;
            let mut fallback = None;
            let mut hit = |row, hidden| {
                total += 1;
                let entry = (row, hidden, total);
                if backwards || (wrap.is_none() && fallback.is_none()) {
                    fallback = Some(entry);
                }
                let eligible = if backwards {
                    (index, row) < (current, boundary)
                } else {
                    (index, row) > (current, boundary) || (include_current && (index, row) == (current, boundary))
                };
                if eligible && (backwards || (direct.is_none() && candidate.is_none())) {
                    candidate = Some(entry);
                }
            };
            for (row, line) in file.lines.iter().enumerate() {
                if line.kind != LineKind::Header && clean(&line.text).contains(&self.query) {
                    hit(row, None);
                }
                let Some(e) = expanded else { continue };
                let Some(gap) = e.gaps.get(&row) else { continue };
                let counts = e.revealed.get(&(gap.old, gap.new)).copied().unwrap_or_default();
                for offset in counts.0..gap.len - counts.1 {
                    let n = gap.new as usize - 1 + offset;
                    if e.source.get(n).is_some_and(|text| clean(text).contains(&self.query)) {
                        hit(row, Some((*gap, offset)));
                    }
                }
            }
            if let Some(found) = candidate {
                direct = Some((index, found, loaded));
            } else if let Some(found) = fallback {
                wrap = Some((index, found, loaded));
            }
        }
        let (index, (row, hidden, ordinal), loaded) = direct.or(wrap)?;
        let installed = loaded.is_some();
        if let Some(e) = loaded {
            self.context_job = None;
            self.context_attempt = Some(e.key.clone());
            self.context_history.remove(&e.key);
            if let Some(previous) = self.expanded.replace(e) {
                self.context_history.insert(previous.key, OpenedContext {
                    revealed: previous.revealed, folded: previous.folded, full: previous.full,
                });
            }
        }
        let Some((gap, offset)) = hidden else { return Some((index, row, installed, ordinal, total)) };
        let e = self.expanded.as_mut()?;
        let counts = e.revealed.entry((gap.old, gap.new)).or_default();
        if offset + 1 - counts.0 <= gap.len - offset - counts.1 {
            counts.0 = (offset + 1).div_ceil(EXPAND_STEP).saturating_mul(EXPAND_STEP).min(gap.len - counts.1);
        } else {
            counts.1 = (gap.len - offset).div_ceil(EXPAND_STEP).saturating_mul(EXPAND_STEP).min(gap.len - counts.0);
        }
        e.rebuild();
        let number = Some(gap.new + offset as u32);
        let row = e.file.lines.iter().position(|line| line.new_line == number)?;
        Some((index, row, true, ordinal, total))
    }

    pub(super) fn expanded_file(&self, index: usize) -> Option<&Expanded> {
        self.expanded
            .as_ref()
            .filter(|e| e.key == self.original_color_key(index))
    }

    pub(super) fn display_file(&self, index: usize) -> &FileDiff {
        self.expanded_file(index)
            .map_or(&self.comparison.files[index], |e| &e.file)
    }
    pub(super) fn original_color_key(&self, index: usize) -> ColorKey {
        let file = &self.comparison.files[index];
        ColorKey {
            base: self.comparison.merge_base.clone(),
            head: self.comparison.head_commit.clone(),
            path: file.path().into(),
            digest: file.digest.clone(),
        }
    }
    fn start_context(&mut self) {
        if self.context_job.is_some() {
            return;
        }
        let Some(index) = self.current() else { return };
        let key = self.original_color_key(index);
        if self.context_attempt.as_ref() == Some(&key)
            || self
                .expanded
                .as_ref()
                .is_some_and(|expanded| expanded.key == key)
        {
            return;
        }
        self.context_attempt = Some(key.clone());
        let file = self.comparison.files[index].clone();
        if file.status == 'D' {
            return;
        }
        let repo = self.repository_copy();
        let commit = key.head.clone();
        let path = file.new_path.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(
                repo.file_text(&commit, &path)
                    .map(|text| Expanded::new(key, file, text))
                    .map_err(|e| format!("{e:#}")),
            );
        });
        self.context_job = Some(rx);
    }
    pub(super) fn poll_context(&mut self) -> bool {
        let mut changed = false;
        if let Some(result) = self.context_job.as_ref().and_then(job_result) {
            self.context_job = None;
            if self.current().map(|i| self.original_color_key(i)).as_ref()
                != self.context_attempt.as_ref()
            {
                self.context_attempt = None;
            }
            if let Ok(mut expanded) = result {
                if let Some(index) = self
                    .current()
                    .filter(|&i| expanded.key == self.original_color_key(i))
                {
                    if let Some(previous) = self.expanded.take() {
                        if previous.full
                            || !previous.revealed.is_empty()
                            || !previous.folded.is_empty()
                        {
                            self.context_history.insert(
                                previous.key,
                                OpenedContext {
                                    revealed: previous.revealed,
                                    full: previous.full,
                                    folded: previous.folded,
                                },
                            );
                        }
                    }
                    if let Some(opened) = self.context_history.remove(&expanded.key) {
                        expanded.revealed = opened.revealed;
                        expanded.full = opened.full;
                        expanded.folded = opened.folded;
                        expanded.rebuild();
                    }
                    let original = &self.comparison.files[index].lines;
                    let row_for = |row: usize| {
                        original.get(row).and_then(|anchor| {
                            expanded.file.lines.iter().position(|line| {
                                line.kind == anchor.kind
                                    && line.old_line == anchor.old_line
                                    && line.new_line == anchor.new_line
                                    && line.text == anchor.text
                            })
                        })
                    };
                    // Offset zero stays at the new beginning so the first gap remains discoverable.
                    if self.diff_offset > 0 {
                        if let Some(row) = row_for(self.diff_offset) {
                            self.diff_offset = row;
                        }
                    }
                    self.cursor.remap_rows(row_for);
                    self.expanded = Some(expanded);
                    self.mouse_down = None;
                    changed = true;
                }
            }
        }
        self.start_context();
        changed
    }
    /// Return (all, backwards) only over a rendered action label, excluding separator spaces.
    pub(super) fn context_gap_action(&self, row: usize, byte: usize) -> Option<(bool, bool)> {
        let index = self.current()?;
        let expanded = self
            .expanded
            .as_ref()
            .filter(|e| e.key == self.original_color_key(index))?;
        let gap = expanded.gaps.get(&row)?;
        let text = &expanded.file.lines.get(row)?.text;
        let counts = expanded
            .revealed
            .get(&(gap.old, gap.new))
            .copied()
            .unwrap_or_default();
        let hidden = gap.len.saturating_sub(counts.0 + counts.1);
        let mut offset = 0;
        if hidden > EXPAND_STEP {
            let label = if gap.top { "↑ 20行" } else { "↓ 20行" };
            if byte < label.len() {
                return Some((false, gap.top));
            }
            offset = label.len() + 2;
            if !gap.top && !gap.bottom {
                if (offset..offset + "↑ 20行".len()).contains(&byte) {
                    return Some((false, true));
                }
                offset += "↑ 20行".len() + 2;
            }
        }
        if (offset..text.len()).contains(&byte) {
            Some((true, gap.top))
        } else {
            None
        }
    }
    pub(super) fn expand_gap(&mut self, row: usize, all: bool, backwards: bool) -> bool {
        self.expand_gap_with_anchor(row, all, backwards, false)
    }

    fn expand_gap_with_anchor(&mut self, row: usize, all: bool, backwards: bool, keep_screen_row: bool) -> bool {
        let Some(index) = self.current() else {
            return false;
        };
        if !self
            .expanded
            .as_ref()
            .is_some_and(|e| e.key == self.original_color_key(index))
        {
            return false;
        }
        let expanded = self.expanded.as_mut().unwrap();
        let Some(gap) = expanded.gaps.get(&row).copied() else {
            return false;
        };
        let counts = expanded.revealed.entry((gap.old, gap.new)).or_default();
        let remaining = gap.len.saturating_sub(counts.0 + counts.1);
        let amount = if all {
            remaining
        } else {
            remaining.min(EXPAND_STEP)
        };
        if backwards {
            counts.1 += amount
        } else {
            counts.0 += amount
        }
        let anchor = self.cursor_anchor();
        self.expanded.as_mut().unwrap().rebuild();
        // Keep the clicked gap's near edge at its screen position.
        if row < self.diff_offset {
            self.diff_offset += amount;
        }
        // 画面はそのままにして、カーソルは同じ行に残す（広げた行の分だけ下にずれることがある）
        if !self.restore_cursor_anchor(anchor, keep_screen_row) {
            self.cursor = Default::default();
        }
        true
    }

    /// 表示の行を作り直す前に、カーソルの行（旧行番号と新行番号）と、画面上の高さを覚える。
    fn cursor_anchor(&self) -> Option<CursorAnchor> {
        let index = self.current()?;
        let position = self.cursor.position?;
        let line = self.display_file(index).lines.get(position.row)?;
        if line.kind == LineKind::Header {
            return None;
        }
        Some(CursorAnchor {
            line: fold::fold_key(line),
            byte: position.byte,
            screen_row: position.row.checked_sub(self.diff_offset)?,
        })
    }

    /// 作り直したあとも、同じ行にカーソルを置く。keep_screen_row が true なら画面上の同じ高さに見えるようにする。
    /// false なら画面（スクロール位置）は動かさず、カーソルが画面の外に出るときは画面の端の行に留める。
    /// その行が見つからなければ false を返す。
    fn restore_cursor_anchor(&mut self, anchor: Option<CursorAnchor>, keep_screen_row: bool) -> bool {
        let Some(anchor) = anchor else {
            return false;
        };
        let Some(index) = self.current() else {
            return false;
        };
        let lines = &self.display_file(index).lines;
        let Some(row) = lines
            .iter()
            .position(|line| line.kind != LineKind::Header && fold::fold_key(line) == anchor.line)
        else {
            return false;
        };
        let mut row = row;
        let mut byte = anchor.byte;
        if keep_screen_row {
            self.diff_offset = row.saturating_sub(anchor.screen_row);
        } else {
            let last_visible = (self.diff_offset + self.page_height).saturating_sub(1);
            let clamped = row.clamp(self.diff_offset, last_visible);
            if clamped != row {
                row = clamped;
                byte = 0;
                // 見出しの行にはカーソルを置けないので、その上の行にする
                while row > self.diff_offset
                    && lines.get(row).is_some_and(|line| line.kind == LineKind::Header)
                {
                    row -= 1;
                }
            }
        }
        self.cursor = Default::default();
        self.cursor.position = Some(super::cursor::Position { row, byte });
        true
    }
    pub(super) fn toggle_gap_above_cursor(&mut self, all: bool) {
        if !matches!(self.overlay, Overlay::None) {
            return;
        }
        let Some(anchor) = self.cursor_anchor() else { return };
        let row = self.cursor.position.unwrap().row;
        let index = self.current().unwrap();
        let Some(e) = self.expanded_file(index) else { return };
        let Some(origin) = e.unfolded_index(row) else { return };
        let hidden = e.gaps.keys().filter(|&&r| r < row).max().copied();
        let hidden_origin = hidden.and_then(|r| e.unfolded_index(r));
        let opened = e.opened.iter().rev().find(|(_, end, _)| *end < origin);
        if let Some(&(_, _, key)) = opened.filter(|(_, end, _)| hidden_origin.is_none_or(|r| *end > r)) {
            let e = self.expanded.as_mut().unwrap();
            e.revealed.remove(&key);
            e.rebuild();
        } else if let Some(target) = hidden {
            self.expand_gap_with_anchor(target, all, true, true);
            return;
        } else {
            return;
        }
        self.restore_cursor_anchor(Some(anchor), true);
    }

    /// ze の逆向き。カーソルの真下の区間を、カーソル側から下へ開く。すでに全開なら閉じる。
    pub(super) fn toggle_gap_below_cursor(&mut self, all: bool) {
        if !matches!(self.overlay, Overlay::None) {
            return;
        }
        let Some(anchor) = self.cursor_anchor() else { return };
        let row = self.cursor.position.unwrap().row;
        let index = self.current().unwrap();
        let Some(e) = self.expanded_file(index) else { return };
        let Some(origin) = e.unfolded_index(row) else { return };
        let hidden = e.gaps.keys().filter(|&&r| r > row).min().copied();
        let hidden_origin = hidden.and_then(|r| e.unfolded_index(r));
        let opened = e.opened.iter().find(|(start, _, _)| *start > origin);
        if let Some(&(_, _, key)) = opened.filter(|(start, _, _)| hidden_origin.is_none_or(|r| *start < r)) {
            let e = self.expanded.as_mut().unwrap();
            e.revealed.remove(&key);
            e.rebuild();
        } else if let Some(target) = hidden {
            self.expand_gap_with_anchor(target, all, false, true);
            return;
        } else {
            return;
        }
        self.restore_cursor_anchor(Some(anchor), true);
    }

    pub(super) fn expand_visible_gap(&mut self, all: bool) {
        let Some(index) = self.current() else { return };
        if let Some((row, top)) = self
            .expanded
            .as_ref()
            .filter(|e| e.key == self.original_color_key(index))
            .and_then(|e| {
                e.gaps
                    .iter()
                    .filter(|(r, _)| {
                        **r >= self.diff_offset && **r < self.diff_offset + self.page_height
                    })
                    .min_by_key(|(r, _)| **r)
                    .map(|(r, g)| (*r, g.top))
            })
        {
            self.expand_gap(row, all, top);
        }
    }
    pub(super) fn open_head_source(&mut self) {
        let Some(index) = self.current() else { return };
        let file = &self.comparison.files[index];
        if file.status == 'D' {
            self.error = Some("比較先にはこのファイルがありません（削除済み）".into());
            return;
        }
        if let Some(expanded) = self.expanded_file(index) {
            // Context expansion already fetched the exact head snapshot.
            let text = expanded.source.join("\n");
            self.head_source_job = None;
            self.show_head_source(index, text);
            return;
        }
        let key = self.original_color_key(index);
        if self
            .head_source_job
            .as_ref()
            .is_some_and(|(pending, _)| pending == &key)
        {
            return;
        }
        let repository = self.repository_copy();
        let commit = key.head.clone();
        let path = file.new_path.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(
                repository
                    .file_text(&commit, &path)
                    .map_err(|e| format!("{e:#}")),
            );
        });
        self.head_source_job = Some((key, rx));
    }

    pub(super) fn poll_head_source(&mut self) -> bool {
        let Some((key, _)) = &self.head_source_job else {
            return false;
        };
        let index = self.current().filter(|&i| {
            matches!(self.overlay, Overlay::None) && self.original_color_key(i) == *key
        });
        let Some(index) = index else {
            self.head_source_job = None;
            return true;
        };
        let Some(result) = self
            .head_source_job
            .as_ref()
            .and_then(|(_, job)| job_result(job))
        else {
            return false;
        };
        self.head_source_job = None;
        match result {
            Ok(text) => self.show_head_source(index, text),
            Err(error) => self.error = Some(format!("比較先のソースを開けません: {error}")),
        }
        true
    }

    fn show_head_source(&mut self, index: usize, text: String) {
        let rows = &self.display_file(index).lines;
        let row = self
            .cursor
            .position
            .map_or(self.diff_offset, |p| p.row)
            .min(rows.len());
        // A deleted or header row has no exact head line; start at the closest
        // following line, or fall back to an earlier line at EOF.
        let line = rows[row..]
            .iter()
            .find_map(|row| row.new_line)
            .or_else(|| rows[..row].iter().rev().find_map(|row| row.new_line))
            .unwrap_or(1);
        let mut source = Source::new(
            self.comparison.head_commit.clone(),
            self.comparison.files[index].new_path.clone(),
            line,
            text,
        );
        source.from_diff = true;
        source.return_focus = Some(Focus::Diff);
        self.overlay = Overlay::Source(source);
        self.focus = Focus::Diff;
    }

    pub(super) fn toggle_full_file(&mut self) {
        let Some(index) = self.current() else { return };
        if !self
            .expanded
            .as_ref()
            .is_some_and(|e| e.key == self.original_color_key(index))
        {
            return;
        }
        let cursor_anchor = self.cursor_anchor();
        let anchor = self
            .display_file(index)
            .lines
            .get(self.diff_offset)
            .map(|l| (l.old_line, l.new_line));
        let e = self.expanded.as_mut().unwrap();
        e.full = !e.full;
        e.rebuild();
        self.focus = Focus::Diff;
        if self.restore_cursor_anchor(cursor_anchor, true) {
            return;
        }
        let e = self.expanded.as_ref().unwrap();
        self.cursor = Default::default();
        self.diff_offset = anchor
            .and_then(|(old, new)| {
                e.file.lines.iter().position(|l| {
                    if let Some(new) = new {
                        l.new_line == Some(new)
                    } else {
                        old.is_some() && l.old_line == old
                    }
                })
            })
            .unwrap_or(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn expanded() -> (super::super::tests::Fixture, App) {
        let (fixture, mut app) = super::super::tests::app();
        let f = &mut app.comparison.files[0];
        f.lines = vec![
            DiffLine {
                kind: LineKind::Context,
                text: "line51".into(),
                old_line: Some(51),
                new_line: Some(51),
            },
            DiffLine {
                kind: LineKind::Removed,
                text: "old".into(),
                old_line: Some(52),
                new_line: None,
            },
            DiffLine {
                kind: LineKind::Added,
                text: "line52".into(),
                old_line: None,
                new_line: Some(52),
            },
            DiffLine {
                kind: LineKind::Added,
                text: "line53".into(),
                old_line: None,
                new_line: Some(53),
            },
            DiffLine {
                kind: LineKind::Removed,
                text: "old104".into(),
                old_line: Some(103),
                new_line: None,
            },
            DiffLine {
                kind: LineKind::Added,
                text: "line104".into(),
                old_line: None,
                new_line: Some(104),
            },
        ];
        let text = (1..=155).map(|n| format!("line{n}\n")).collect();
        app.expanded = Some(Expanded::new(
            app.original_color_key(0),
            app.comparison.files[0].clone(),
            text,
        ));
        (fixture, app)
    }
    #[test]
    fn repeated_top_twenty_and_middle_both_edges_preserve_number_shifts() {
        let (_fixture, mut app) = expanded();
        assert!(app.expand_gap(0, false, true));
        assert_eq!(app.display_file(0).lines[1].new_line, Some(31));
        assert!(app.expand_gap(0, false, true));
        assert_eq!(app.display_file(0).lines[1].new_line, Some(11));
        assert!(app.expand_gap(0, false, true));
        assert_eq!(app.display_file(0).lines[0].new_line, Some(1));
        let row = *app.expanded.as_ref().unwrap().gaps.keys().min().unwrap();
        assert!(app.expand_gap(row, false, false));
        let line = &app.display_file(0).lines[row];
        assert_eq!((line.old_line, line.new_line), (Some(53), Some(54)));
        let row = *app.expanded.as_ref().unwrap().gaps.keys().min().unwrap();
        assert!(app.expand_gap(row, false, true));
        let e = app.expanded.as_ref().unwrap();
        let row = *e.gaps.keys().min().unwrap();
        assert_eq!(
            (
                e.file.lines[row + 1].old_line,
                e.file.lines[row + 1].new_line
            ),
            (Some(83), Some(84))
        );
    }
    #[test]
    fn full_toggle_preserves_canonical_and_restores_partial_ranges() {
        let (_fixture, mut app) = expanded();
        let canonical = app.comparison.files[0].lines.len();
        app.expand_gap(0, false, true);
        let partial = app.display_file(0).lines.len();
        super::super::tests::press(&mut app, KeyCode::Char('a'));
        assert!(app.expanded.as_ref().unwrap().gaps.is_empty());
        assert_eq!(
            app.display_file(0)
                .lines
                .iter()
                .filter(|l| l.kind == LineKind::Added)
                .count(),
            3
        );
        assert_eq!(app.comparison.files[0].lines.len(), canonical);
        assert_eq!(app.comparison.files[0].digest, "digest");
        super::super::tests::press(&mut app, KeyCode::Char('a'));
        assert_eq!(app.display_file(0).lines.len(), partial);
    }

    #[test]
    fn head_source_shows_only_head_contents_and_returns_to_the_previous_diff() {
        use super::super::tests::press;
        use ratatui::backend::TestBackend;

        let (_fixture, mut app) = expanded();
        app.focus = Focus::Files;
        press(&mut app, KeyCode::Char('a'));
        let row = app
            .display_file(0)
            .lines
            .iter()
            .position(|line| line.kind == LineKind::Removed)
            .unwrap();
        app.cursor.position = Some(cursor::Position { row, byte: 0 });
        app.diff_offset = row;
        assert!(app.expanded.as_ref().unwrap().is_full());
        press(&mut app, KeyCode::Char('A'));
        assert!(matches!(&app.overlay, Overlay::Source(source)
            if source.from_diff && source.commit == "headcommit" && source.path == "a.rs"
            && source.lines.len() == 155 && source.lines.first().unwrap() == "line1"
            && source.lines[51] == "line52" && !source.lines.iter().any(|line| line == "old")
            && source.offset == 46
                && source.cursor.position.map(|p| p.row) == Some(51)));
        assert!(app.focus == Focus::Diff);
        let mut terminal = Terminal::new(TestBackend::new(90, 24)).unwrap();
        let buffer = terminal.draw(|frame| app.draw(frame)).unwrap().buffer;
        let text: String = buffer
            .content
            .iter()
            .flat_map(|cell| cell.symbol().chars())
            .filter(|c| !c.is_whitespace())
            .collect();
        assert!(text.contains("[ソースのみ]a.rs[操作中]"));
        press(&mut app, KeyCode::Char('j'));
        press(&mut app, KeyCode::Char('A'));
        assert!(matches!(app.overlay, Overlay::None));
        assert_eq!(app.diff_offset, row);
        assert_eq!(app.cursor.position.unwrap().row, row);
        assert!(app.expanded.as_ref().unwrap().is_full());
    }

    #[test]
    fn loading_head_source_uses_the_current_snapshot_and_ignores_stale_results() {
        use super::super::tests::{app, press};

        let (_fixture, mut app) = app();
        press(&mut app, KeyCode::Char('A'));
        let key = app.head_source_job.take().unwrap().0;
        assert_eq!(key.head, "headcommit");
        let (tx, rx) = mpsc::channel();
        app.head_source_job = Some((key.clone(), rx));
        tx.send(Ok("new value".into())).unwrap();
        assert!(app.poll_head_source());
        assert!(matches!(&app.overlay, Overlay::Source(source)
            if source.from_diff && source.lines == ["new value"]));
        press(&mut app, KeyCode::Esc);
        let (tx, rx) = mpsc::channel();
        app.head_source_job = Some((key, rx));
        tx.send(Ok("stale".into())).unwrap();
        app.comparison.head_commit = "different-head".into();
        assert!(app.poll_head_source());
        assert!(matches!(app.overlay, Overlay::None));
    }

    #[test]
    fn opening_full_view_from_file_list_makes_jk_move_the_code_cursor() {
        use super::super::tests::press;

        let (_fixture, mut app) = expanded();
        app.focus = Focus::Files;
        press(&mut app, KeyCode::Char('a'));
        assert!(app.focus == Focus::Diff);
        assert!(app.expanded.as_ref().unwrap().is_full());

        press(&mut app, KeyCode::Char('j'));
        assert_eq!(app.cursor.position.unwrap().row, 1);
        assert_eq!(app.current(), Some(0));
        press(&mut app, KeyCode::Char('k'));
        assert_eq!(app.cursor.position.unwrap().row, 0);
    }

    #[test]
    fn code_title_identifies_the_active_view_independently_of_focus() {
        use super::super::tests::press;
        use ratatui::backend::TestBackend;

        let (_fixture, mut app) = expanded();
        let mut terminal = Terminal::new(TestBackend::new(90, 24)).unwrap();
        let mut check = |app: &mut App, title: &str, hint: Option<&str>| {
            let buffer = terminal.draw(|frame| app.draw(frame)).unwrap().buffer;
            let pane = app.mouse_panes[1];
            let row = |x, end, y| {
                (x..end)
                    .flat_map(|x| buffer[(x, y)].symbol().chars())
                    .filter(|c| !c.is_whitespace())
                    .collect::<String>()
            };
            let actual = row(pane.x + 1, pane.right() - 1, pane.y);
            assert!(actual.starts_with(title), "{actual:?}");
            if let Some(hint) = hint {
                assert!(row(0, buffer.area.width, 2).contains(hint));
                assert!((0..buffer.area.width).all(|x| app.mouse_control_at(x, 2).is_none()));
            }
        };

        app.focus = Focus::Files;
        app.expand_gap(0, false, true);
        check(&mut app, "[差分]a.rs", Some("ブランチ差分／未コミット:w"));
        press(&mut app, KeyCode::Char('a'));
        check(&mut app, "[全体＋差分]a.rs[操作中]", Some("差分を検索:/"));
        press(&mut app, KeyCode::Tab);
        check(&mut app, "[全体＋差分]a.rs旧行/新行", None);
        press(&mut app, KeyCode::Tab);
        check(&mut app, "[全体＋差分]a.rs[操作中]", None);
        press(&mut app, KeyCode::Char('s'));
        check(&mut app, "[全体＋差分]名前を選ぶ", None);
        press(&mut app, KeyCode::Esc);

        let mut source = Source::new(
            "headcommit".into(),
            "plain.txt".into(),
            1,
            "file contents".into(),
        );
        source.return_focus = Some(Focus::Diff);
        app.overlay = Overlay::Source(source);
        check(&mut app, "[ファイル全体]plain.txt", None);
        press(&mut app, KeyCode::Char('s'));
        check(&mut app, "[ファイル全体]名前を選ぶ", None);
        press(&mut app, KeyCode::Esc);
        press(&mut app, KeyCode::Esc);
        check(&mut app, "[全体＋差分]a.rs[操作中]", None);
        press(&mut app, KeyCode::Char('a'));
        check(&mut app, "[差分]a.rs[操作中]", Some("定義／使用箇所:Cmd+B"));
    }

    #[test]
    fn search_reveals_hidden_matches_in_both_directions() {
        let (_fixture, mut app) = expanded();
        let e = app.expanded.as_mut().unwrap();
        e.source[7] = "first needle".into();
        e.source[97] = "second needle".into();
        app.query = "needle".into();
        for (backwards, include_current, expected) in [
            (false, true, 8), (false, false, 98), (true, false, 8), (true, false, 98),
        ] {
            app.search(backwards, include_current);
            let p = app.cursor.position.unwrap();
            let line = &app.display_file(0).lines[p.row];
            assert_eq!(line.new_line, Some(expected));
            assert_eq!(app.search_position, Some((if expected == 8 { 1 } else { 2 }, 2)));
            assert!(line.text[p.byte..].starts_with("needle"));
            assert!(!app.expanded_file(0).unwrap().is_full());
        }
    }

    #[test]
    fn combined_search_reveals_context_in_an_unopened_file() {
        let (_fixture, mut app) = expanded();
        let root = &app.repository.root;
        let git = |args: &[&str]| {
            let output = std::process::Command::new("git").current_dir(root).args(args).output().unwrap();
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            String::from_utf8(output.stdout).unwrap().trim().to_owned()
        };
        git(&["init", "-q"]);
        let mut lines = vec!["unchanged"; 30];
        lines[25] = "hidden in second file";
        std::fs::write(root.join("b.rs"), lines.join("\n")).unwrap();
        git(&["add", "b.rs"]);
        git(&["-c", "user.name=test", "-c", "user.email=test@example.invalid", "commit", "-qm", "snapshot"]);
        app.comparison.head_commit = git(&["rev-parse", "HEAD"]);
        std::fs::write(root.join("b.rs"), "different working copy").unwrap();
        app.combined_diff = true;
        app.query = "hidden in second file".into();
        app.search(false, true);
        assert_eq!(app.current(), Some(1));
        let row = app.cursor.position.unwrap().row;
        assert_eq!(app.display_file(1).lines[row].new_line, Some(26));
    }

    #[test]
    fn switching_files_restores_only_their_own_opened_context() {
        let (_fixture, mut app) = expanded();
        assert!(app.expand_gap(0, false, true));
        let known = app.display_file(0).lines.len();
        let load = |app: &mut App, index| {
            app.selected = index;
            let key = app.original_color_key(index);
            let expanded = Expanded::new(
                key.clone(),
                app.comparison.files[index].clone(),
                (1..=155).map(|n| format!("line{n}\n")).collect(),
            );
            let (tx, rx) = mpsc::channel();
            tx.send(Ok(expanded)).unwrap();
            app.context_attempt = Some(key);
            app.context_job = Some(rx);
            app.poll_context();
        };
        load(&mut app, 1);
        assert_eq!(app.expanded.as_ref().unwrap().key.path, "b.rs");
        load(&mut app, 0);
        assert_eq!(app.display_file(0).lines.len(), known);
        assert_eq!(app.display_file(0).lines[1].new_line, Some(31));
    }
    #[test]
    fn zero_count_hunks_start_after_the_named_line() {
        let (_fixture, mut app) = expanded();
        let mut f = app.comparison.files[0].clone();
        f.lines = vec![
            DiffLine {
                kind: LineKind::Added,
                text: "inserted".into(),
                old_line: None,
                new_line: Some(1),
            },
        ];
        let mut e = Expanded::new(app.original_color_key(0), f, "inserted\noriginal\n".into());
        e.full = true;
        e.rebuild();
        let last = e.file.lines.last().unwrap();
        assert_eq!((last.old_line, last.new_line), (Some(1), Some(2)));
        app.query = "20行".into();
        app.search(false, true);
        assert_eq!(app.diff_offset, 0);
    }
    #[test]
    fn expanding_a_gap_keeps_the_screen_and_the_cursor_line() {
        use ratatui::{backend::TestBackend, Terminal};
        let (_fixture, mut app) = expanded();
        app.focus = Focus::Diff;
        let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
        terminal.draw(|f| app.draw(f)).unwrap();
        // 見出しでない 2 行目にカーソルを置く
        let lines = &app.display_file(0).lines;
        let mut target = None;
        for (row, line) in lines.iter().enumerate() {
            if line.kind != LineKind::Header && target.is_none() && row > 1 {
                target = Some(row);
            }
        }
        let row = target.unwrap();
        let line = (lines[row].old_line, lines[row].new_line);
        app.cursor.position = Some(super::super::cursor::Position { row, byte: 0 });
        let offset = app.diff_offset;

        // 上の区間を広げても、画面は動かず、カーソルは同じ行に残る
        assert!(app.expand_gap(0, false, true));
        assert_eq!(app.diff_offset, offset);
        let cursor_row = app.cursor.position.unwrap().row;
        let cursor_line = &app.display_file(0).lines[cursor_row];
        assert_eq!((cursor_line.old_line, cursor_line.new_line), line);

        // ファイル全体の表示に切り替えても、同じ行が画面上の同じ高さに残る
        let screen_row = cursor_row - app.diff_offset;
        app.toggle_full_file();
        let cursor_row = app.cursor.position.unwrap().row;
        let cursor_line = &app.display_file(0).lines[cursor_row];
        assert_eq!((cursor_line.old_line, cursor_line.new_line), line);
        assert_eq!(cursor_row - app.diff_offset, screen_row);
    }

    #[test]
    fn cursor_opens_and_closes_the_nearest_preceding_gap() {
        let (_fixture, mut app) = expanded();
        let row = app.display_file(0).lines.iter().position(|l| l.new_line == Some(104)).unwrap();
        app.cursor.position = Some(super::super::cursor::Position { row, byte: 2 });
        app.toggle_gap_above_cursor(false);
        let e = app.expanded_file(0).unwrap();
        assert_eq!(e.revealed.get(&(53, 54)), Some(&(0, 20)));
        assert!(e.gaps.contains_key(&0));
        app.toggle_gap_above_cursor(true);
        assert_eq!(app.expanded_file(0).unwrap().gaps.len(), 2);
        app.toggle_gap_above_cursor(false);
        let e = app.expanded_file(0).unwrap();
        assert!(e.revealed.is_empty());
        assert_eq!(e.gaps.len(), 3);
        let cursor = app.cursor.position.unwrap();
        assert_eq!(e.file.lines[cursor.row].new_line, Some(104));
        assert_eq!(cursor.byte, 2);
    }

    #[test]
    fn keyboard_and_rendered_arrow_click_reveal_same_top_rows() {
        use ratatui::{backend::TestBackend, Terminal};
        let (_fixture, mut app) = expanded();
        let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
        terminal.draw(|f| app.draw(f)).unwrap();
        let b = terminal.backend().buffer();
        let mut arrow = None;
        for y in 0..30 {
            for x in 0..120 {
                if b[(x, y)].symbol() == "↑" {
                    arrow = Some((x, y));
                    break;
                }
            }
            if arrow.is_some() {
                break;
            }
        }
        let (column, row) = arrow.unwrap();
        assert!(!app.mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE
        }));
        assert!(app.mouse(MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE
        }));
        assert_eq!(app.display_file(0).lines[1].new_line, Some(31));
        super::super::tests::press(&mut app, KeyCode::Char('z'));
        super::super::tests::press(&mut app, KeyCode::Char('e'));
        assert_eq!(app.display_file(0).lines[1].new_line, Some(11));
        super::super::tests::press(&mut app, KeyCode::Char('z'));
        super::super::tests::press(&mut app, KeyCode::Char('E'));
        assert_eq!(app.display_file(0).lines[0].new_line, Some(1));
    }
    #[test]
    fn zj_opens_the_gap_below_the_cursor_downward_and_closes_it_when_full() {
        let (_fixture, mut app) = expanded();
        let press = |app: &mut App, keys: &str| {
            for key in keys.chars() {
                super::super::tests::press(app, KeyCode::Char(key));
            }
        };
        let row_of = |app: &App, number: u32| {
            let lines = &app.display_file(0).lines;
            lines.iter().position(|line| line.kind != LineKind::Header && line.new_line == Some(number))
        };
        let cursor_row = row_of(&app, 53).unwrap();
        app.cursor.position = Some(cursor::Position { row: cursor_row, byte: 0 });
        let gap_row = cursor_row + 1;
        assert_eq!(app.display_file(0).lines[gap_row].kind, LineKind::Header);

        press(&mut app, "zj");
        let lines = &app.display_file(0).lines;
        assert_eq!((lines[gap_row].old_line, lines[gap_row].new_line), (Some(53), Some(54)));
        assert_eq!(lines[gap_row + 20].kind, LineKind::Header);
        assert_eq!(app.cursor.position.unwrap().row, cursor_row);

        press(&mut app, "zj");
        assert_eq!(app.display_file(0).lines[gap_row + 39].new_line, Some(93));
        press(&mut app, "zJ");
        assert!(row_of(&app, 102).is_some());
        assert!(app.display_file(0).lines[cursor_row + 1..].iter().take(50).all(|line| line.kind != LineKind::Header));

        // 全開のときは閉じる。ze と同じく、カーソルは同じ行に残る
        press(&mut app, "zj");
        assert_eq!(app.display_file(0).lines[gap_row].kind, LineKind::Header);
        assert!(row_of(&app, 54).is_none());
        assert_eq!(app.cursor.position.unwrap().row, cursor_row);

        // 最後のブロックでは、ファイル末尾までの区間を下へ開く
        let last = row_of(&app, 104).unwrap();
        app.cursor.position = Some(cursor::Position { row: last, byte: 0 });
        press(&mut app, "zj");
        assert_eq!(app.display_file(0).lines[last + 1].new_line, Some(105));
    }

    #[test]
    fn gap_actions_follow_visible_labels_and_ignore_separator_and_end() {
        let (_fixture, mut app) = expanded();
        assert_eq!(app.context_gap_action(0, 0), Some((false, true)));
        assert_eq!(app.context_gap_action(0, "↑ 20行".len()), None);
        let row = *app.expanded.as_ref().unwrap().gaps.keys().max().unwrap();
        let text = app.display_file(0).lines[row].text.clone();
        assert!(text.starts_with("↓ 20行  [全"));
        assert!(!text.contains('↑'));
        assert_eq!(app.context_gap_action(row, 0), Some((false, false)));
        assert_eq!(
            app.context_gap_action(row, "↓ 20行  ".len()),
            Some((true, false))
        );
        assert_eq!(app.context_gap_action(row, text.len()), None);
        app.expand_gap(0, false, true);
        app.expand_gap(0, false, true);
        assert_eq!(app.context_gap_action(0, 0), Some((true, true)));
    }
    #[test]
    fn lazy_load_preserves_original_content_hit_but_keeps_zero_at_top() {
        for offset in [0, 3] {
            let (_fixture, mut app) = expanded();
            let expanded = app.expanded.take().unwrap();
            let anchor = app.comparison.files[0].lines[offset].clone();
            app.diff_offset = offset;
            app.cursor.position = Some(super::super::cursor::Position { row: 3, byte: 2 });
            app.cursor.anchor = Some(super::super::cursor::Position { row: 1, byte: 1 });
            let (tx, rx) = mpsc::channel();
            tx.send(Ok(expanded)).unwrap();
            app.context_job = Some(rx);
            app.context_attempt = Some(app.original_color_key(0));
            assert!(app.poll_context());
            let cursor = app.cursor.position.unwrap();
            let start = app.cursor.anchor.unwrap();
            assert_eq!(
                (start.row, start.byte, cursor.row, cursor.byte),
                (2, 1, 4, 2)
            );
            if offset == 0 {
                assert_eq!(app.diff_offset, 0);
            } else {
                let row = &app.display_file(0).lines[app.diff_offset];
                assert_eq!(
                    (row.old_line, row.new_line, row.text.as_str()),
                    (anchor.old_line, anchor.new_line, anchor.text.as_str())
                );
            }
        }
    }
    #[test]
    fn metadata_only_text_can_expand_without_interpreting_hunk_shaped_code() {
        let (_fixture, app) = expanded();
        let mut file = app.comparison.files[0].clone();
        file.lines = vec![DiffLine {
            kind: LineKind::Header,
            text: "old mode 100644".into(),
            old_line: None,
            new_line: None,
        }];
        let mut e = Expanded::new(
            app.original_color_key(0),
            file,
            "@@ -3 +3 @@\nplain\n".into(),
        );
        assert_eq!(e.gaps.len(), 1);
        e.full = true;
        e.rebuild();
        assert_eq!(e.file.lines.len(), 3);
        assert_eq!(e.file.lines[1].kind, LineKind::Context);
        assert_eq!(
            (e.file.lines[1].old_line, e.file.lines[1].new_line),
            (Some(1), Some(1))
        );
    }
}
