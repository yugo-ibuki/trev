//! 削除行と追加行を組にして、同じ行の中で変わった文字の範囲を求める。
use std::{io::IsTerminal, ops::Range};

use ratatui::{
    style::{Color, Style},
    text::{Line, Span},
};

use crate::review::{
    git::{DiffLine, LineKind},
    highlight,
};

/// 暗い差分背景に合わせる、端末のパレットに依存しない既定の文字色。
pub(super) const CODE_FOREGROUND: Color = Color::Rgb(216, 222, 233);
/// 削除行の背景
pub(super) const REMOVED_LINE: Color = Color::Rgb(46, 27, 30);
/// 追加行の背景
pub(super) const ADDED_LINE: Color = Color::Rgb(23, 38, 29);
/// 削除行の中で変わった文字の背景
const REMOVED_CHANGE: Color = Color::Rgb(100, 40, 47);
/// 追加行の中で変わった文字の背景
const ADDED_CHANGE: Color = Color::Rgb(38, 82, 52);

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum DiffTheme {
    #[default]
    Dark,
    Light,
}

impl DiffTheme {
    /// 起動時の配色。環境変数 TREV_THEME、設定画面で選んだ値、端末の背景色の順に見る。
    pub(super) fn detect(choice: super::settings::ThemeChoice, no_color: bool) -> Self {
        use super::settings::ThemeChoice;
        match (std::env::var("TREV_THEME").as_deref(), choice) {
            (Ok("light"), _) => Self::Light,
            (Ok("dark"), _) => Self::Dark,
            (_, ThemeChoice::Light) => Self::Light,
            (_, ThemeChoice::Dark) => Self::Dark,
            _ if !no_color => Self::from_terminal().unwrap_or_default(),
            _ => Self::Dark,
        }
    }

    /// 端末に背景色を問い合わせて決める。端末につながっていないときや、答えが返らないときは None。
    /// OS の外観設定は端末の配色と食い違うことがあるので見ない。
    pub(super) fn from_terminal() -> Option<Self> {
        if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
            return None;
        }
        match terminal_colorsaurus::theme_mode(Default::default()) {
            Ok(terminal_colorsaurus::ThemeMode::Light) => Some(Self::Light),
            Ok(terminal_colorsaurus::ThemeMode::Dark) => Some(Self::Dark),
            Err(_) => None,
        }
    }

    pub(super) fn foreground(self) -> Color {
        match self {
            Self::Dark => CODE_FOREGROUND,
            Self::Light => Color::Rgb(31, 35, 40),
        }
    }

    /// 変更のない行の文字色
    pub(super) fn context_foreground(self) -> Color {
        match self {
            Self::Dark => Color::Gray,
            Self::Light => Color::Rgb(66, 74, 83),
        }
    }

    pub(super) fn line_background(self, kind: LineKind) -> Option<Color> {
        match (self, kind) {
            (Self::Dark, LineKind::Added) => Some(ADDED_LINE),
            (Self::Dark, LineKind::Removed) => Some(REMOVED_LINE),
            (Self::Light, LineKind::Added) => Some(Color::Rgb(230, 249, 235)),
            (Self::Light, LineKind::Removed) => Some(Color::Rgb(255, 235, 233)),
            (_, LineKind::Header | LineKind::Context) => None,
        }
    }

    fn change_background(self, removed: bool) -> Color {
        match (self, removed) {
            (Self::Dark, true) => REMOVED_CHANGE,
            (Self::Dark, false) => ADDED_CHANGE,
            (Self::Light, true) => Color::Rgb(255, 185, 185),
            (Self::Light, false) => Color::Rgb(173, 228, 190),
        }
    }

    /// ミニマップの帯。表示中の範囲は太線を濃く、それ以外は細線を薄くする。
    pub(super) fn minimap_thumb(self, in_view: bool) -> Color {
        match (self, in_view) {
            (Self::Dark, true) => Color::Gray,
            (Self::Dark, false) => Color::DarkGray,
            (Self::Light, true) => Color::Rgb(31, 35, 40),
            (Self::Light, false) => Color::Rgb(190, 195, 200),
        }
    }

    pub(super) fn search_background(self) -> Color {
        match self {
            Self::Dark => Color::DarkGray,
            Self::Light => Color::Rgb(255, 230, 148),
        }
    }

    /// Keep syntax categories distinct while using darker ink on light diff backgrounds.
    pub(super) fn recolor_tokens(self, spans: &mut [Span<'_>]) {
        if self == Self::Light {
            for span in spans {
                span.style.fg = span.style.fg.map(|color| match color {
                    highlight::KEYWORD => Color::Rgb(113, 34, 135),
                    highlight::STRING => Color::Rgb(24, 84, 46),
                    highlight::CONSTANT => Color::Rgb(124, 53, 14),
                    highlight::TYPE => Color::Rgb(109, 68, 15),
                    highlight::FUNCTION => Color::Rgb(20, 69, 137),
                    highlight::COMMENT => Color::Rgb(67, 80, 92),
                    highlight::OPERATOR => Color::Rgb(15, 77, 88),
                    highlight::SPECIAL => Color::Rgb(135, 28, 54),
                    _ => color,
                });
            }
        }
    }
}

/// 比べる単位の数の上限（多すぎる行は比べない）
const MAX_CELLS: usize = 250_000;
/// 変わっていない文字の割合がこれより低い行は、書き換えとみなして文字を強調しない
const MIN_SIMILARITY: f64 = 0.4;

type Ranges = Vec<Range<usize>>;

/// 変わった文字の範囲を強調した行を返す。組になる行がなければそのまま返す。
pub(super) fn emphasize_changes(
    code: Line<'static>,
    lines: &[DiffLine],
    index: usize,
    theme: DiffTheme,
) -> Line<'static> {
    let Some(pair) = paired_line(lines, index) else {
        return code;
    };
    let line = &lines[index];
    let removed = line.kind == LineKind::Removed;
    let ranges = if removed {
        changed_ranges(&line.text, &lines[pair].text).map(|(old, _)| old)
    } else {
        changed_ranges(&lines[pair].text, &line.text).map(|(_, new)| new)
    };
    match ranges {
        Some(ranges) => paint_ranges(code, &ranges, theme.change_background(removed)),
        None => code,
    }
}

/// 連続した削除行と、その直後の連続した追加行を、上から順に組にしたときの相手の行。
fn paired_line(lines: &[DiffLine], index: usize) -> Option<usize> {
    let kind = lines.get(index)?.kind;
    let run_start = |end: usize, kind: LineKind| {
        let mut start = end;
        while start > 0 && lines[start - 1].kind == kind {
            start -= 1;
        }
        start
    };
    let run_end = |start: usize, kind: LineKind| {
        let mut end = start;
        while end < lines.len() && lines[end].kind == kind {
            end += 1;
        }
        end
    };
    match kind {
        LineKind::Removed => {
            let removed_start = run_start(index, LineKind::Removed);
            let added_start = run_end(index, LineKind::Removed);
            let added_end = run_end(added_start, LineKind::Added);
            let pair = added_start + (index - removed_start);
            (pair < added_end).then_some(pair)
        }
        LineKind::Added => {
            let added_start = run_start(index, LineKind::Added);
            let removed_start = run_start(added_start, LineKind::Removed);
            let pair = removed_start + (index - added_start);
            (pair < added_start).then_some(pair)
        }
        LineKind::Header | LineKind::Context => None,
    }
}

/// 古い行と新しい行それぞれの、変わった文字の範囲（文字単位の位置）。
/// ほとんど書き換わった行や長すぎる行では None を返す。
fn changed_ranges(old: &str, new: &str) -> Option<(Ranges, Ranges)> {
    let old_chars: Vec<char> = old.chars().collect();
    let new_chars: Vec<char> = new.chars().collect();
    let old_tokens = tokens(&old_chars);
    let new_tokens = tokens(&new_chars);
    let rows = old_tokens.len() + 1;
    let columns = new_tokens.len() + 1;
    if rows * columns > MAX_CELLS {
        return None;
    }
    // common[i * columns + j]: old_tokens[i..] と new_tokens[j..] の最長共通部分列の長さ
    let mut common = vec![0u32; rows * columns];
    for i in (0..old_tokens.len()).rev() {
        for j in (0..new_tokens.len()).rev() {
            let old_token = &old_chars[old_tokens[i].clone()];
            let new_token = &new_chars[new_tokens[j].clone()];
            common[i * columns + j] = if old_token == new_token {
                common[(i + 1) * columns + j + 1] + 1
            } else {
                common[(i + 1) * columns + j].max(common[i * columns + j + 1])
            };
        }
    }
    let mut old_same = vec![false; old_tokens.len()];
    let mut new_same = vec![false; new_tokens.len()];
    let mut same_chars = 0;
    let (mut i, mut j) = (0, 0);
    while i < old_tokens.len() && j < new_tokens.len() {
        let old_token = &old_chars[old_tokens[i].clone()];
        let new_token = &new_chars[new_tokens[j].clone()];
        if old_token == new_token {
            old_same[i] = true;
            new_same[j] = true;
            same_chars += old_token.len();
            i += 1;
            j += 1;
        } else if common[(i + 1) * columns + j] >= common[i * columns + j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    let total = old_chars.len() + new_chars.len();
    if total == 0 {
        return None;
    }
    let similarity = (same_chars * 2) as f64 / total as f64;
    if similarity < MIN_SIMILARITY {
        return None;
    }
    let old_ranges = merge_changes(&old_chars, &old_tokens, &old_same);
    let new_ranges = merge_changes(&new_chars, &new_tokens, &new_same);
    Some((old_ranges, new_ranges))
}

/// 英数字のつながり、空白のつながり、それ以外の 1 文字（日本語を含む）を単位に分ける。
fn tokens(chars: &[char]) -> Vec<Range<usize>> {
    let mut tokens = Vec::new();
    let mut start = 0;
    while start < chars.len() {
        let first = chars[start];
        let mut end = start + 1;
        if is_word(first) {
            while end < chars.len() && is_word(chars[end]) {
                end += 1;
            }
        } else if first.is_whitespace() {
            while end < chars.len() && chars[end].is_whitespace() {
                end += 1;
            }
        }
        tokens.push(start..end);
        start = end;
    }
    tokens
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// 変わった単位を範囲にまとめる。間が空白だけの範囲は 1 つにつなげる。
fn merge_changes(chars: &[char], tokens: &[Range<usize>], same: &[bool]) -> Vec<Range<usize>> {
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for (token, &same) in tokens.iter().zip(same) {
        if same {
            continue;
        }
        if let Some(last) = ranges.last_mut() {
            let gap = &chars[last.end..token.start];
            if gap.iter().all(|c| c.is_whitespace()) {
                last.end = token.end;
                continue;
            }
        }
        ranges.push(token.clone());
    }
    ranges
}

/// 指定した文字の範囲に背景色を付ける。
fn paint_ranges(code: Line<'static>, ranges: &[Range<usize>], color: Color) -> Line<'static> {
    if ranges.is_empty() {
        return code;
    }
    let line_style = code.style;
    let mut spans = Vec::new();
    let mut position = 0;
    for span in code.spans {
        let mut piece = String::new();
        let mut piece_changed = false;
        for c in span.content.chars() {
            let changed = ranges.iter().any(|range| range.contains(&position));
            if changed != piece_changed && !piece.is_empty() {
                let text = std::mem::take(&mut piece);
                spans.push(styled_piece(text, span.style, piece_changed, color));
            }
            piece_changed = changed;
            piece.push(c);
            position += 1;
        }
        if !piece.is_empty() {
            spans.push(styled_piece(piece, span.style, piece_changed, color));
        }
    }
    Line::from(spans).style(line_style)
}

fn styled_piece(text: String, style: Style, changed: bool, color: Color) -> Span<'static> {
    if changed {
        Span::styled(text, style.bg(color))
    } else {
        Span::styled(text, style)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn diff_line(kind: LineKind, text: &str) -> DiffLine {
        DiffLine {
            kind,
            text: text.into(),
            old_line: None,
            new_line: None,
        }
    }

    #[test]
    fn pairs_removed_and_added_lines_in_order() {
        let lines = [
            diff_line(LineKind::Context, "a"),
            diff_line(LineKind::Removed, "b"),
            diff_line(LineKind::Removed, "c"),
            diff_line(LineKind::Added, "B"),
            diff_line(LineKind::Context, "d"),
            diff_line(LineKind::Added, "e"),
        ];
        assert_eq!(paired_line(&lines, 0), None);
        assert_eq!(paired_line(&lines, 1), Some(3));
        assert_eq!(paired_line(&lines, 2), None);
        assert_eq!(paired_line(&lines, 3), Some(1));
        assert_eq!(paired_line(&lines, 5), None);
    }

    #[test]
    fn finds_changed_words_and_japanese_characters() {
        let (old, new) =
            changed_ranges("let count = old_value;", "let count = new_value;").unwrap();
        assert_eq!(old, vec![12..21]);
        assert_eq!(new, vec![12..21]);

        let (old, new) = changed_ranges("巻1 を表示する", "巻2 を表示する").unwrap();
        assert_eq!(old, vec![1..2]);
        assert_eq!(new, vec![1..2]);
    }

    #[test]
    fn joins_changes_separated_only_by_spaces() {
        let (old, new) = changed_ranges("call(a, b) done", "call(x y, b) done").unwrap();
        assert_eq!(old, vec![5..6]);
        assert_eq!(new, vec![5..8]);
    }

    #[test]
    fn skips_lines_that_were_mostly_rewritten() {
        assert!(changed_ranges("fn alpha() {}", "struct Beta;").is_none());
    }

    #[test]
    fn paints_only_changed_characters_across_spans() {
        let code = Line::from(vec![Span::raw("ab"), Span::raw("cd")]);
        let changed = [1..2, 2..3];
        let painted = paint_ranges(code, &changed, ADDED_CHANGE);
        let mut pieces = Vec::new();
        for span in &painted.spans {
            pieces.push((span.content.to_string(), span.style.bg));
        }
        assert_eq!(
            pieces,
            [
                ("a".to_string(), None),
                ("b".to_string(), Some(ADDED_CHANGE)),
                ("c".to_string(), Some(ADDED_CHANGE)),
                ("d".to_string(), None),
            ]
        );
    }
}
