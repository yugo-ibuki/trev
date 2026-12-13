//! Group related shortcuts and keep keys visually separate from explanations.
use super::*;

const SECTIONS: &[(&str, &[(&str, &str)])] = &[
    (
        "レビューとファイル一覧",
        &[
            (
                "Tab / Esc",
                "左右の操作先を切替 / 左ペインへ戻る（差分では 1 回目で検索や選択を解除し、2 回続けて押すと戻る）",
            ),
            ("j / k, ↑ / ↓", "ファイルを移動。↑ / ↓ はフォルダ行も選択"),
            ("Enter（左ペイン）", "フォルダの開閉、またはファイルをタブで開く"),
            (
                "h / l, ← / →（左ペイン）",
                "フォルダを閉じるか親へ / フォルダを開くか最初の項目へ",
            ),
            (
                "f / p",
                "差分のみ・全ファイルを切替 / パス絞り込み（入力中の Ctrl+U でクリア）",
            ),
            (
                "t",
                "左ペインで変更ファイルの表示をツリー / フルパスの一覧で切替",
            ),
            (
                "Space / u",
                "確認済みを切替（即時保存） / 未確認の変更だけ表示",
            ),
            ("D", "1ファイル / 全差分を縦に表示。全差分では / と n/N でファイルをまたいで検索"),
            ("a", "差分のみ / 差分の印つきでファイル全体を表示"),
            ("A", "比較先のファイル全体を差分の印なしで表示。もう一度押すと戻る"),
            ("P", "Markdown ファイルを、見出し・リスト・表などに整えて表示。Mermaid は図にする。h / l で横、Esc / P で閉じる"),
            (
                "e, ze / zE, zj / zJ",
                "ze / zE: カーソル直上の区間を20行 / 全行開く。zj / zJ はカーソル直下の区間を下向きに開く。全開なら閉じる。左の e は画面内の先頭が対象",
            ),
            (
                "b / C",
                "左ペインでは b、コードでは C で比較対象を選択。Enter で base、続けて head を選ぶと適用（今のままなら先頭の [現在]）。Ctrl+T でブランチと比較先のブランチのコミットを切替（一覧の末尾で ↓ を押すと 100 件まで読み足す）",
            ),
            (
                "w",
                "左ペインで HEAD からの未コミットの変更だけを表示。もう一度押すと元の比較に戻る",
            ),
            (
                "za / zc / zo",
                "コードでカーソル行を含むブロック（関数など）の折りたたみを切替 / 閉じる / 開く。案内の行のクリックでも開く",
            ),
            (
                "zM / zR",
                "コードでブロックの折りたたみをすべて閉じる / すべて開く",
            ),
            (
                "ミニマップ",
                "差分の右端に追加（緑）・削除（赤）の位置と表示範囲を表示。クリックでその位置へ移動",
            ),
            (
                "Alt+← / Alt+→",
                "ファイル一覧の幅を調整。境界をドラッグしても調整できる",
            ),
        ],
    ),
    (
        "検索・定義・参照",
        &[
            (
                "/ / n / N",
                "差分または開いたソースの文字列検索 / 次・前の一致。空欄で Enter を押すと解除",
            ),
            (
                "Ctrl+P",
                "ファイル検索（初回は中身）。Tab でタブ切替、Enter で確定・検索、j / k で移動、/ で編集",
            ),
            (
                "gd / gr",
                "カーソル位置の定義 / 使用箇所。通常クリックはカーソル移動のみ、Shift+クリックで使用箇所を検索",
            ),
            (
                "Cmd+B",
                "JetBrains と同じく定義へ移る。定義の上では使用箇所を出す。結果が 1 件ならそのまま開く",
            ),
            ("d / R", "名前を入力して定義 / 使用箇所を検索"),
            (
                "E / [位置]",
                "開いているファイルを左ペインのツリーで展開して選択（検索・定義・参照一覧やソースからは全ファイルツリーで開く）",
            ),
            (
                "n / N（結果のソースで）",
                "定義・使用箇所の検索結果から開いたソースで、次 / 前の結果へ移動。別のファイルの結果ならそのファイルを開く",
            ),
            (
                "s",
                "コード内の名前を選ぶ。j/k・↑↓ で行、h/l・←→ で名前、Enter で定義、R で使用箇所",
            ),
            ("r", "参照元 / 参照先。Tab で方向切替、Enter でソースを開く"),
            ("Ctrl+T（結果一覧）", "定義・使用箇所・参照一覧で、テストのパスやファイルを除外 / 含める"),
            ("t（使用箇所）", "テスト除外がオフのとき、処理 / テストのグループを切替"),
            ("gb", "カーソル行の末尾に出る履歴を表示 / 非表示（既定でオン）"),
            (
                "j / k, /, Tab",
                "名前検索では結果移動 / 検索語の編集 / 定義と使用箇所の切替",
            ),
            (
                "Enter / Esc",
                "検索結果を開く / 前の画面へ。ファイル検索から開いたソースでは q で検索結果へ戻る",
            ),
        ],
    ),
    (
        "コードの移動",
        &[
            ("h / j / k / l", "文字・行を移動。数字を添えると繰り返し"),
            ("↑↓ / ←→", "上下 / 左右にスクロール"),
            (
                "w / b / e, W / B",
                "次の単語 / 前の単語 / 単語の末尾。大文字は空白区切り",
            ),
            ("0 / ^ / $", "行頭 / 最初の文字 / 行末"),
            ("Ctrl+H / Ctrl+L", "行頭の空白を除いた最初の文字 / 行末に移動"),
            (
                "gg / G, Home / End",
                "先頭 / 末尾。数字 + gg / G で表示中のソース行番号へ",
            ),
            ("Ctrl+J / Ctrl+K", "20行ずつ下 / 上に移動"),
            ("Ctrl+D / Ctrl+U", "半画面ずつ下 / 上に移動"),
            (
                "Ctrl+F / Ctrl+B",
                "1画面ずつ下 / 上に移動。PageDown / PageUp でもスクロール",
            ),
            ("H / M / L", "画面内の上 / 中央 / 下へ移動"),
            (
                "f / F, t / T",
                "行内で指定文字へ / その手前へ。; と , で同方向 / 逆方向に反復",
            ),
        ],
    ),
    (
        "選択とコピー",
        &[
            ("v / V", "文字 / 行を選択。移動で選択範囲を伸縮、Esc で解除"),
            ("ドラッグ", "コード上をドラッグして文字を選択（v と同じ）。続けて y / ⌘C でコピー"),
            (
                "iw / aw, iW / aW",
                "単語を選択。a は周囲の空白も含め、大文字は空白区切り",
            ),
            ("y / ⌘C", "選択範囲をコピー。成功時は選択の先頭へ"),
            (
                "yy, yiw / yaw",
                "行 / 単語をコピー。yiW / yaW は空白区切りの単語",
            ),
            ("yp / 左ペインで y", "表示中のファイル / 左ペインで選んでいるファイルやフォルダのパスをコピー"),
        ],
    ),
    (
        "起動オプション",
        &[
            ("trev", "現在のディレクトリのリポジトリを開く"),
            ("--repo <PATH>", "開くリポジトリの場所。省略時は現在のディレクトリ"),
            (
                "--base <REF>",
                "比較元のブランチ・コミット。省略時は origin/HEAD、origin/main、main、master の順で HEAD と異なるものを探し、なければ HEAD^",
            ),
            ("--head <REF>", "レビュー対象のブランチ・コミット。省略時は HEAD"),
            ("-h / --help", "ターミナルに起動オプションを表示"),
            ("-V / --version", "バージョンを表示"),
            ("使用例", "trev --repo ~/src/app --base main --head HEAD"),
        ],
    ),
    (
        "ファイルタブ",
        &[
            ("Enter（ファイル一覧）", "選んだファイルを開き、画面上部のタブに残す"),
            ("Ctrl+T / h l・← → / Enter", "タブ選択を開始 / タブを選択 / 開く。クリックでも開ける"),
            ("x（タブ選択中） / :tabclose", "選択中のタブ / 表示中のタブを閉じる。:tabc でも可"),
            ("o（タブ選択中） / :tabonly", "表示中のタブだけを残して、他をすべて閉じる。:tabo でも可"),
        ],
    ),
    (
        "設定",
        &[(
            "S",
            "設定画面を開く。配色（自動 / ダーク / ライト）を選ぶと、差分の背景とシンタックスハイライトがすぐに切り替わり、次回の起動にも使う",
        )],
    ),
    (
        "閉じる",
        &[(
            ":q / Ctrl+C",
            "Vim と同じく :q と Enter でレビューを終了。Ctrl+C はどの画面からでも終了。誤操作を防ぐため q だけでは終了しない",
        )],
    ),
];

fn wrap_help(text: &str, width: u16) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut used = 0;
    let mut buf = [0; 4];
    for character in text.chars() {
        let encoded = character.encode_utf8(&mut buf);
        let cells = Span::raw(&*encoded).width();
        if used + cells > usize::from(width) && !line.is_empty() {
            lines.push(Line::raw(std::mem::take(&mut line)));
            used = 0;
        }
        if cells <= usize::from(width) {
            line.push(character);
            used += cells;
        }
    }
    lines.push(Line::raw(line));
    lines
}

/// 見出し・キー・説明のどれかに検索語を含む項目。見出しが一致したら、その節をすべて残す。
/// 大文字と小文字は区別しない。
fn matching_sections(query: &str) -> Vec<(&'static str, Vec<(&'static str, &'static str)>)> {
    let query = query.trim().to_lowercase();
    let mut sections = Vec::new();
    for (title, rows) in SECTIONS {
        let title_matches = title.to_lowercase().contains(&query);
        let mut matched = Vec::new();
        for &(keys, description) in *rows {
            let row_matches = keys.to_lowercase().contains(&query)
                || description.to_lowercase().contains(&query);
            if title_matches || row_matches {
                matched.push((keys, description));
            }
        }
        if !matched.is_empty() {
            sections.push((*title, matched));
        }
    }
    sections
}

fn help_lines(width: u16, query: &str) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    let key_style = Style::default()
        .fg(Color::Cyan)
        .add_modifier(Modifier::BOLD);
    let heading = Style::default()
        .fg(Color::LightYellow)
        .add_modifier(Modifier::BOLD);
    // Stack keys above their explanations rather than squeezing two columns at narrow widths.
    let columns = width >= 48;
    let description_column = 24;
    let sections = matching_sections(query);
    if sections.is_empty() {
        lines.push(Line::raw("一致する操作はありません"));
        return lines;
    }
    for (title, rows) in sections {
        if !lines.is_empty() {
            lines.push(Line::default());
        }
        lines.extend(
            wrap_help(title, width)
                .into_iter()
                .map(|line| line.style(heading)),
        );
        lines.push(Line::default());
        for (keys, description) in rows {
            let key_width = Span::raw(keys).width();
            if columns && key_width + 2 <= usize::from(description_column) {
                let descriptions = wrap_help(description, width - description_column);
                for (i, line) in descriptions.into_iter().enumerate() {
                    let mut spans = Vec::new();
                    if i == 0 {
                        spans.push(Span::styled(keys, key_style));
                    }
                    let used = if i == 0 { key_width } else { 0 };
                    spans.push(Span::raw(
                        " ".repeat(usize::from(description_column) - used),
                    ));
                    spans.extend(line.spans);
                    lines.push(Line::from(spans));
                }
            } else {
                lines.extend(
                    wrap_help(keys, width)
                        .into_iter()
                        .map(|line| line.style(key_style)),
                );
                let indent = if width >= 6 { 2 } else { 0 };
                lines.extend(
                    wrap_help(description, width.saturating_sub(indent))
                        .into_iter()
                        .map(|mut line| {
                            line.spans
                                .insert(0, Span::raw(" ".repeat(usize::from(indent))));
                            line
                        }),
                );
            }
        }
    }
    lines
}

impl App {
    pub(super) fn draw_help(&mut self, frame: &mut Frame, offset: u16) {
        let area = popup(frame.area(), 92, 90);
        frame.render_widget(Clear, area);
        let block = panel("操作ヘルプ", true);
        let inner = block.inner(area);
        // Keep the title and footer off the borders without crowding short terminals.
        let horizontal = if inner.width >= 12 { 2 } else { 0 };
        let vertical = u16::from(inner.height >= 8);
        let padded = inner.inner(Margin::new(horizontal, vertical));
        let searching = self.help_editing || !self.help_query.is_empty();
        let [search, body, _, footer] = Layout::vertical([
            Constraint::Length(if searching { 2 } else { 0 }),
            Constraint::Min(1),
            Constraint::Length(vertical),
            Constraint::Length(1),
        ])
        .areas(padded);
        if searching {
            let field = Rect::new(search.x, search.y, search.width, 1);
            let caret = self.help_editing.then_some(self.help_caret);
            let hint = if self.help_editing {
                "  Enter:確定 Esc:解除"
            } else {
                "  /:編集 Esc:解除"
            };
            draw_search_input(
                frame,
                field,
                "/ ",
                &self.help_query,
                caret,
                hint,
                Style::default().fg(Color::Cyan),
            );
        }
        let lines = help_lines(body.width, &self.help_query);
        self.help_page = body.height.max(1);
        self.help_max = lines
            .len()
            .saturating_sub(usize::from(body.height))
            .min(u16::MAX as usize) as u16;
        frame.render_widget(block, area);
        frame.render_widget(
            Paragraph::new(lines).scroll((offset.min(self.help_max), 0)),
            body,
        );
        self.draw_click_buttons(frame, footer, &[("閉じる", MouseAction::CloseHelp)]);
        if footer.width >= 36 {
            let controls = Rect::new(footer.x + 10, footer.y, footer.width - 10, footer.height);
            frame.render_widget(
                Paragraph::new("j/k・↑↓:移動  /:検索  Esc:閉じる")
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
    fn help_lists_every_explicit_cli_option() {
        use clap::CommandFactory;

        let (_, options) = SECTIONS
            .iter()
            .find(|(title, _)| *title == "起動オプション")
            .unwrap();
        let cli = crate::Cli::command();
        for flag in cli.get_arguments().filter_map(|arg| arg.get_long()) {
            let label = format!("--{flag} ");
            assert!(
                options.iter().any(|(keys, _)| keys.starts_with(&label)),
                "{flag}"
            );
        }
    }

    #[test]
    fn help_leaves_blank_rows_inside_the_top_and_bottom_borders() {
        use ratatui::backend::TestBackend;

        let (_fixture, mut app) = super::super::tests::app();
        app.overlay = Overlay::Help(0);
        let mut terminal = Terminal::new(TestBackend::new(100, 28)).unwrap();
        let buffer = terminal.draw(|frame| app.draw(frame)).unwrap().buffer;
        let area = popup(buffer.area, 92, 90);
        let blank = |y| (area.x + 1..area.right() - 1).all(|x| buffer[(x, y)].symbol() == " ");

        assert!(blank(area.y + 1));
        assert!(!blank(area.y + 2));
        assert!(blank(area.bottom() - 4));
        assert!(!blank(area.bottom() - 3));
        assert!(blank(area.bottom() - 2));
    }

    #[test]
    fn help_search_keeps_only_matching_rows_and_whole_matching_sections() {
        let lines = help_lines(80, "折りたたみ");
        let text: Vec<String> = lines.iter().map(|line| line.to_string()).collect();
        assert!(text.iter().any(|line| line.starts_with("za / zc / zo")));
        assert!(!text.iter().any(|line| line.starts_with("Tab / Esc")));

        let sections = matching_sections("起動オプション");
        assert_eq!(sections.len(), 1);
        let all_options = SECTIONS
            .iter()
            .find(|(title, _)| *title == "起動オプション")
            .unwrap()
            .1;
        assert_eq!(sections[0].1.len(), all_options.len());

        assert_eq!(matching_sections("CTRL+P").len(), matching_sections("ctrl+p").len());
        let none = help_lines(80, "存在しない語");
        assert_eq!(none[0].to_string(), "一致する操作はありません");
    }

    #[test]
    fn help_searches_after_slash_and_esc_clears_before_closing() {
        let (_fixture, mut app) = super::super::tests::app();
        let press = super::super::tests::press;
        press(&mut app, KeyCode::Char('?'));
        press(&mut app, KeyCode::Char('/'));
        for c in "ミニマップ".chars() {
            press(&mut app, KeyCode::Char(c));
        }
        // 入力中の j や q は検索語になり、ヘルプは閉じない
        press(&mut app, KeyCode::Char('q'));
        assert_eq!(app.help_query, "ミニマップq");
        press(&mut app, KeyCode::Backspace);
        press(&mut app, KeyCode::Enter);
        assert!(!app.help_editing);
        assert!(matches!(app.overlay, Overlay::Help(_)));
        // 1 回目の Esc は検索の解除、2 回目で閉じる
        press(&mut app, KeyCode::Esc);
        assert!(app.help_query.is_empty());
        assert!(matches!(app.overlay, Overlay::Help(_)));
        press(&mut app, KeyCode::Esc);
        assert!(matches!(app.overlay, Overlay::None));
    }

    #[test]
    fn help_separates_sections_and_aligns_descriptions_without_clipping() {
        let lines = help_lines(80, "");
        assert_eq!(lines[0].spans[0].content, "レビューとファイル一覧");
        assert_eq!(lines[1].width(), 0);
        assert_eq!(lines[2].spans[0].content, "Tab / Esc");
        assert_eq!(lines[2].spans[0].style.fg, Some(Color::Cyan));
        assert!(lines[2].spans[2].content.starts_with("左右の操作先"));
        let search = lines
            .iter()
            .position(|line| line.to_string() == "検索・定義・参照")
            .unwrap();
        assert_eq!(lines[search - 1].width(), 0);
        assert_eq!(lines[search + 1].width(), 0);
        for width in [18, 48, 80] {
            assert!(help_lines(width, "")
                .iter()
                .all(|line| line.width() <= usize::from(width)));
        }
    }
}
