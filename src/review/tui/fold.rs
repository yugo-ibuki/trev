//! 関数などのブロックの折りたたみ。言語の文法は見ず、字下げの深さでブロックを決める。
//! 次の行のほうが深く字下げされている行をブロックの先頭とし、それより深い行が続くところまでを隠す。
//! 閉じかっこ（`}` など）は先頭の行と同じ深さなので、隠さずに残る。
use super::super::git::DiffLine;
use super::*;

/// 折りたたみを見分けるキー。行の旧行番号と新行番号の組は、表示する行の中で重ならない。
pub(super) type FoldKey = (Option<u32>, Option<u32>);

const TAB_WIDTH: usize = 4;

pub(super) fn fold_key(line: &DiffLine) -> FoldKey {
    (line.old_line, line.new_line)
}

/// 字下げの深さ。空行と見出しの行は None（ブロックの切れ目の判定に使わない）。
fn indent(line: &DiffLine) -> Option<usize> {
    if line.kind == LineKind::Header || line.text.trim().is_empty() {
        return None;
    }
    let mut width = 0;
    for c in line.text.chars() {
        match c {
            ' ' => width += 1,
            '\t' => width += TAB_WIDTH,
            _ => break,
        }
    }
    Some(width)
}

/// start がブロックの先頭なら、隠す範囲の終わり（この位置の行は隠さない）を返す。
pub(super) fn fold_end(lines: &[DiffLine], start: usize) -> Option<usize> {
    let base = indent(lines.get(start)?)?;
    let mut last_deeper = None;
    for (index, line) in lines.iter().enumerate().skip(start + 1) {
        let Some(depth) = indent(line) else { continue };
        if depth <= base {
            break;
        }
        last_deeper = Some(index);
    }
    last_deeper.map(|last| last + 1)
}

/// index の行を含む、いちばん内側のブロックの先頭。index 自体が先頭ならそれを返す。
pub(super) fn enclosing_fold(lines: &[DiffLine], index: usize) -> Option<usize> {
    if fold_end(lines, index).is_some() {
        return Some(index);
    }
    let mut depth = lines.get(index).and_then(indent).unwrap_or(usize::MAX);
    for start in (0..index).rev() {
        let Some(start_depth) = indent(&lines[start]) else {
            continue;
        };
        if start_depth >= depth {
            continue;
        }
        if fold_end(lines, start).is_some_and(|end| end > index) {
            return Some(start);
        }
        depth = start_depth;
    }
    None
}

/// すべてのブロックの先頭。
fn all_fold_starts(lines: &[DiffLine]) -> Vec<usize> {
    let mut starts = Vec::new();
    for start in 0..lines.len() {
        if fold_end(lines, start).is_some() {
            starts.push(start);
        }
    }
    starts
}

/// 閉じたブロックの中身を 1 行の案内に置き換えた行を返す。
/// あわせて、表示する行ごとの折りたたむ前の位置（案内の行は None）と、案内の行からブロックのキーを引く表を返す。
pub(super) fn apply_folds(
    lines: &[DiffLine],
    folded: &HashSet<FoldKey>,
) -> (Vec<DiffLine>, Vec<Option<usize>>, HashMap<usize, FoldKey>) {
    let mut shown = Vec::new();
    let mut origins = Vec::new();
    let mut summaries = HashMap::new();
    let mut index = 0;
    while index < lines.len() {
        let line = &lines[index];
        shown.push(line.clone());
        origins.push(Some(index));
        let key = fold_key(line);
        let end = if folded.contains(&key) {
            fold_end(lines, index)
        } else {
            None
        };
        let Some(end) = end else {
            index += 1;
            continue;
        };
        let hidden = end - index - 1;
        let mut changed = false;
        for hidden_line in &lines[index + 1..end] {
            if matches!(hidden_line.kind, LineKind::Added | LineKind::Removed) {
                changed = true;
            }
        }
        // 変更を見落とさないよう、隠した行に追加・削除があれば案内に書く
        let note = if changed { "（変更を含む）" } else { "" };
        summaries.insert(shown.len(), key);
        shown.push(DiffLine {
            kind: LineKind::Header,
            text: format!("⋯ {hidden}行を折りたたみ中{note}  [開く]"),
            old_line: None,
            new_line: None,
        });
        origins.push(None);
        index = end;
    }
    (shown, origins, summaries)
}

impl App {
    /// `za`（切り替え）、`zc`（閉じる）、`zo`（開く）、`zM`（すべて閉じる）、`zR`（すべて開く）。
    pub(super) fn fold_command(&mut self, command: char) {
        let Some(index) = self.current() else { return };
        if self.expanded_file(index).is_none() {
            self.error = Some("折りたたみはファイルを読み込んでから使えます".into());
            return;
        }
        let cursor_row = self.cursor.position.map(|position| position.row);
        let expanded = self.expanded.as_mut().unwrap();
        let cursor_line = cursor_row.and_then(|row| expanded.unfolded_index(row));
        let mut focus_line = cursor_line;
        match command {
            'M' => {
                let unfolded = expanded.unfolded_lines();
                let mut keys = HashSet::new();
                for start in all_fold_starts(unfolded) {
                    keys.insert(fold_key(&unfolded[start]));
                }
                expanded.folded = keys;
            }
            'R' => expanded.folded.clear(),
            'a' | 'c' | 'o' => {
                let unfolded = expanded.unfolded_lines();
                let Some(start) = cursor_line.and_then(|line| enclosing_fold(unfolded, line))
                else {
                    self.error = Some("カーソル行には折りたためるブロックがありません".into());
                    return;
                };
                let key = fold_key(&unfolded[start]);
                let close = match command {
                    'c' => true,
                    'o' => false,
                    _ => !expanded.folded.contains(&key),
                };
                if close {
                    expanded.folded.insert(key);
                    focus_line = Some(start);
                } else {
                    expanded.folded.remove(&key);
                }
            }
            _ => return,
        }
        expanded.rebuild();
        // カーソルが隠れた行にあったときは、それを含む閉じたブロックの先頭へ移す。
        let row = focus_line.and_then(|line| expanded.visible_row(line));
        self.cursor = Default::default();
        if let Some(row) = row {
            self.cursor.position = Some(super::cursor::Position { row, byte: 0 });
            let visible = self.diff_offset..self.diff_offset + self.page_height;
            if !visible.contains(&row) {
                self.diff_offset = row.saturating_sub(self.page_height / 2);
            }
        }
        let length = self.diff_length();
        self.diff_offset = self.diff_offset.min(length.saturating_sub(1));
    }

    /// 案内の行がクリックされたら、そのブロックを開く。
    pub(super) fn open_fold_row(&mut self, row: usize) {
        let Some(index) = self.current() else { return };
        if self.expanded_file(index).is_none() {
            return;
        }
        let expanded = self.expanded.as_mut().unwrap();
        let Some(key) = expanded.fold_summaries.get(&row).copied() else {
            return;
        };
        expanded.folded.remove(&key);
        expanded.rebuild();
        self.cursor = Default::default();
    }

    /// 表示中の行が折りたたみの案内かどうか。
    pub(super) fn is_fold_summary(&self, row: usize) -> bool {
        let Some(index) = self.current() else {
            return false;
        };
        self.expanded_file(index)
            .is_some_and(|expanded| expanded.fold_summaries.contains_key(&row))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(texts: &[&str]) -> Vec<DiffLine> {
        let mut lines = Vec::new();
        for (index, text) in texts.iter().enumerate() {
            let number = index as u32 + 1;
            lines.push(DiffLine {
                kind: LineKind::Context,
                text: (*text).into(),
                old_line: Some(number),
                new_line: Some(number),
            });
        }
        lines
    }

    const SOURCE: &[&str] = &[
        "fn main() {",
        "    let a = 1;",
        "",
        "    if a > 0 {",
        "        print(a);",
        "    }",
        "}",
        "fn other() {}",
    ];

    #[test]
    fn blocks_end_before_the_closing_line() {
        let lines = lines(SOURCE);
        assert_eq!(fold_end(&lines, 0), Some(6));
        assert_eq!(fold_end(&lines, 3), Some(5));
        assert_eq!(fold_end(&lines, 1), None);
        assert_eq!(fold_end(&lines, 7), None);
    }

    #[test]
    fn finds_the_innermost_enclosing_block() {
        let lines = lines(SOURCE);
        assert_eq!(enclosing_fold(&lines, 4), Some(3));
        assert_eq!(enclosing_fold(&lines, 3), Some(3));
        assert_eq!(enclosing_fold(&lines, 1), Some(0));
        assert_eq!(enclosing_fold(&lines, 2), Some(0));
        assert_eq!(enclosing_fold(&lines, 5), Some(0));
        assert_eq!(enclosing_fold(&lines, 7), None);
    }

    #[test]
    fn closed_blocks_become_one_summary_row() {
        let lines = lines(SOURCE);
        let mut folded = HashSet::new();
        folded.insert(fold_key(&lines[0]));
        let (shown, origins, summaries) = apply_folds(&lines, &folded);
        let mut texts = Vec::new();
        for line in &shown {
            texts.push(line.text.as_str());
        }
        assert_eq!(
            texts,
            ["fn main() {", "⋯ 5行を折りたたみ中  [開く]", "}", "fn other() {}"]
        );
        assert_eq!(origins, [Some(0), None, Some(6), Some(7)]);
        assert_eq!(summaries.get(&1), Some(&fold_key(&lines[0])));
    }

    #[test]
    fn summary_mentions_hidden_changes() {
        let mut lines = lines(SOURCE);
        lines[4].kind = LineKind::Added;
        let mut folded = HashSet::new();
        folded.insert(fold_key(&lines[0]));
        let (shown, _, _) = apply_folds(&lines, &folded);
        assert_eq!(shown[1].text, "⋯ 5行を折りたたみ中（変更を含む）  [開く]");
    }
}
