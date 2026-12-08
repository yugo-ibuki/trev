//! Markdown を、記号を消して見出し・リスト・表などの形に整えて表示する（`P`）。
//! Mermaid などのコードブロックは図にせず、コードのまま表示する。
use pulldown_cmark::{
    Alignment, BlockQuoteKind, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd,
};

use super::*;

const MARKDOWN_EXTENSIONS: &[&str] = &["md", "markdown", "mdx"];
const BULLETS: [&str; 3] = ["• ", "◦ ", "▪ "];
const QUOTE_BAR: &str = "│ ";
const CODE_INDENT: &str = "  ";
/// 行頭に来ないよう、直前の文字と一緒に折り返す句読点や閉じかっこ
const CLOSING: &str = "、。，．）」』】〕！？：；・ー";

pub(super) fn is_markdown(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or_default();
    let Some((_, extension)) = name.rsplit_once('.') else {
        return false;
    };
    let extension = extension.to_ascii_lowercase();
    MARKDOWN_EXTENSIONS.contains(&extension.as_str())
}

pub(super) struct MarkdownView {
    path: String,
    text: String,
    offset: usize,
    /// 幅からはみ出した図を見るための横スクロール
    horizontal: usize,
    /// 描画時に決まる、1 画面の行数とスクロールできる最大位置
    page: usize,
    max_offset: usize,
    max_horizontal: usize,
    /// 整形結果は幅ごとに変わるので、最後に描いた幅と組で持つ
    rendered: Option<(usize, Vec<Line<'static>>)>,
    /// ソース表示から開いたときの戻り先
    origin: Option<Box<Source>>,
}

impl MarkdownView {
    fn new(path: String, text: String, origin: Option<Box<Source>>) -> Self {
        Self {
            path,
            text,
            offset: 0,
            horizontal: 0,
            page: 1,
            max_offset: usize::MAX,
            max_horizontal: usize::MAX,
            rendered: None,
            origin,
        }
    }

    fn scroll(&mut self, rows: isize) {
        let offset = self.offset.saturating_add_signed(rows);
        self.offset = offset.min(self.max_offset);
    }

    fn scroll_sideways(&mut self, columns: isize) {
        let horizontal = self.horizontal.saturating_add_signed(columns);
        self.horizontal = horizontal.min(self.max_horizontal);
    }
}

impl App {
    /// 差分で選んでいる Markdown ファイルを、比較先の内容で整形表示する。
    pub(super) fn open_markdown_preview(&mut self) {
        let Some(index) = self.current() else { return };
        let file = &self.comparison.files[index];
        if !is_markdown(file.path()) {
            self.error = Some("整形表示できるのは Markdown ファイルだけです".into());
            return;
        }
        if file.status == 'D' {
            self.error = Some("比較先にはこのファイルがありません（削除済み）".into());
            return;
        }
        let path = file.new_path.clone();
        match self.repository.file_text(&self.comparison.head_commit, &path) {
            Ok(text) => {
                let view = MarkdownView::new(path, text, None);
                self.overlay = Overlay::Markdown(Box::new(view));
            }
            Err(error) => self.error = Some(format!("ファイルを開けません: {error:#}")),
        }
    }

    /// 開いているソースを整形表示する。閉じるとソースに戻る。
    pub(super) fn open_source_markdown_preview(&mut self, source: Source) {
        let text = source.lines.join("\n");
        let path = source.path.clone();
        let view = MarkdownView::new(path, text, Some(Box::new(source)));
        self.overlay = Overlay::Markdown(Box::new(view));
    }

    pub(super) fn markdown_key(&mut self, key: KeyEvent, mut view: Box<MarkdownView>) {
        let page = view.page.max(1) as isize;
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc | KeyCode::Char('q' | 'P') => {
                if let Some(source) = view.origin.take() {
                    self.overlay = Overlay::Source(*source);
                }
                return;
            }
            KeyCode::Char('d') if control => view.scroll(page / 2),
            KeyCode::Char('u') if control => view.scroll(-(page / 2)),
            KeyCode::Char('f') if control => view.scroll(page),
            KeyCode::Char('b') if control => view.scroll(-page),
            KeyCode::Left | KeyCode::Char('h') => view.scroll_sideways(-4),
            KeyCode::Right | KeyCode::Char('l') => view.scroll_sideways(4),
            KeyCode::Down | KeyCode::Char('j') => view.scroll(1),
            KeyCode::Up | KeyCode::Char('k') => view.scroll(-1),
            KeyCode::PageDown | KeyCode::Char(' ') => view.scroll(page),
            KeyCode::PageUp => view.scroll(-page),
            KeyCode::Home | KeyCode::Char('g') => view.offset = 0,
            KeyCode::End | KeyCode::Char('G') => view.offset = view.max_offset,
            _ => {}
        }
        self.overlay = Overlay::Markdown(view);
    }

    pub(super) fn draw_markdown(&mut self, frame: &mut Frame) {
        let area = popup(frame.area(), 92, 94);
        let Overlay::Markdown(view) = &mut self.overlay else {
            return;
        };
        frame.render_widget(Clear, area);
        let block = panel(&format!("整形表示 {}", view.path), true);
        let inner = block.inner(area);
        frame.render_widget(block, area);
        let [body, footer] = Layout::vertical([Constraint::Min(1), Constraint::Length(1)])
            .areas(inner.inner(Margin::new(1, 0)));
        let width = usize::from(body.width);
        let stale = view
            .rendered
            .as_ref()
            .is_none_or(|(rendered_width, _)| *rendered_width != width);
        if stale {
            let lines = render(&view.text, width);
            view.rendered = Some((width, lines));
        }
        let Some((_, lines)) = &view.rendered else {
            return;
        };
        let height = usize::from(body.height);
        view.page = height;
        view.max_offset = lines.len().saturating_sub(height);
        view.offset = view.offset.min(view.max_offset);
        let mut widest = 0;
        for line in lines {
            widest = widest.max(line.width());
        }
        view.max_horizontal = widest.saturating_sub(width);
        view.horizontal = view.horizontal.min(view.max_horizontal);
        let visible: Vec<Line> = lines.iter().skip(view.offset).take(height).cloned().collect();
        let horizontal = u16::try_from(view.horizontal).unwrap_or(u16::MAX);
        frame.render_widget(Paragraph::new(visible).scroll((0, horizontal)), body);
        self.draw_click_buttons(frame, footer, &[("閉じる", MouseAction::Key(KeyCode::Esc))]);
        if footer.width >= 36 {
            let controls = Rect::new(footer.x + 10, footer.y, footer.width - 10, footer.height);
            frame.render_widget(
                Paragraph::new("j/k・↑↓:移動  h/l:横  Space:次のページ  g/G:先頭/末尾  Esc・P:閉じる")
                    .style(Style::default().fg(Color::Gray)),
                controls,
            );
        }
    }
}

fn dim() -> Style {
    Style::default().add_modifier(Modifier::DIM)
}

fn code_style() -> Style {
    Style::default().fg(highlight::STRING)
}

fn text_width(text: &str) -> usize {
    Span::raw(text).width()
}

enum Container {
    Quote,
    /// marker は最初の行にだけ出し、続きの行は同じ幅の空白で字下げする
    Item { marker: String, first: bool },
}

struct Table {
    alignments: Vec<Alignment>,
    rows: Vec<Vec<String>>,
    head_rows: usize,
    cell: String,
}

struct CodeBlock {
    label: String,
    text: String,
}

struct Renderer {
    width: usize,
    lines: Vec<Line<'static>>,
    spans: Vec<Span<'static>>,
    used: usize,
    /// 今の行に字下げなどの前置きを書いたか
    open: bool,
    /// 今の行に本文を書いたか
    content: bool,
    /// 直前に書いた文字が全角か（改行を空白に置き換えるかを決める）
    last_wide: bool,
    /// 引用やリスト項目が始まったばかりで、まだ本文がないか
    fresh: bool,
    containers: Vec<Container>,
    styles: Vec<Style>,
    lists: Vec<Option<u64>>,
    links: Vec<(String, String)>,
    code: Option<CodeBlock>,
    table: Option<Table>,
    in_html: bool,
}

/// width 列に収まるように整形した行を返す。
fn render(text: &str, width: usize) -> Vec<Line<'static>> {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
        | Options::ENABLE_GFM;
    let mut renderer = Renderer {
        width: width.max(1),
        lines: Vec::new(),
        spans: Vec::new(),
        used: 0,
        open: false,
        content: false,
        last_wide: false,
        fresh: false,
        containers: Vec::new(),
        styles: Vec::new(),
        lists: Vec::new(),
        links: Vec::new(),
        code: None,
        table: None,
        in_html: false,
    };
    for event in Parser::new_ext(text, options) {
        renderer.event(event);
    }
    renderer.end_line();
    renderer.lines
}

impl Renderer {
    fn event(&mut self, event: Event) {
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(text) => {
                if let Some(code) = &mut self.code {
                    code.text.push_str(&text);
                } else if self.in_html {
                    self.html(&text);
                } else {
                    let style = self.style();
                    self.text(&text, style);
                }
            }
            Event::Code(text) => {
                let style = self.style().patch(code_style());
                self.text(&text, style);
            }
            Event::InlineMath(text) | Event::DisplayMath(text) => {
                let style = self.style();
                self.text(&text, style);
            }
            Event::Html(text) => self.html(&text),
            Event::InlineHtml(text) => self.text(&text, dim()),
            Event::FootnoteReference(label) => self.text(&format!("[^{label}]"), dim()),
            Event::SoftBreak => {
                if let Some(table) = &mut self.table {
                    table.cell.push(' ');
                } else if !self.last_wide {
                    let style = self.style();
                    self.words(" ", style);
                }
            }
            Event::HardBreak => {
                if let Some(table) = &mut self.table {
                    table.cell.push(' ');
                } else {
                    self.end_line();
                }
            }
            Event::Rule => {
                self.gap();
                self.begin_line();
                let rest = self.width.saturating_sub(self.used).max(1);
                self.append(&"─".repeat(rest), dim());
                self.end_line();
            }
            Event::TaskListMarker(checked) => {
                let marker = if checked { "☑ " } else { "☐ " };
                self.text(marker, Style::default());
            }
        }
    }

    fn start(&mut self, tag: Tag) {
        match tag {
            Tag::Paragraph => self.gap(),
            Tag::Heading { level, .. } => {
                self.gap();
                let style = match level {
                    HeadingLevel::H1 | HeadingLevel::H2 => Style::default().fg(Color::LightYellow),
                    HeadingLevel::H3 => Style::default().fg(Color::Cyan),
                    _ => Style::default(),
                };
                self.styles.push(style.add_modifier(Modifier::BOLD));
            }
            Tag::BlockQuote(kind) => {
                self.gap();
                self.containers.push(Container::Quote);
                self.fresh = true;
                if let Some(kind) = kind {
                    let label = match kind {
                        BlockQuoteKind::Note => "Note",
                        BlockQuoteKind::Tip => "Tip",
                        BlockQuoteKind::Important => "Important",
                        BlockQuoteKind::Warning => "Warning",
                        BlockQuoteKind::Caution => "Caution",
                    };
                    let style = Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD);
                    self.words(label, style);
                    self.end_line();
                    self.fresh = true;
                }
            }
            Tag::CodeBlock(kind) => {
                self.gap();
                let label = match kind {
                    CodeBlockKind::Fenced(language) => language.to_string(),
                    CodeBlockKind::Indented => String::new(),
                };
                self.code = Some(CodeBlock {
                    label,
                    text: String::new(),
                });
            }
            Tag::MetadataBlock(_) => {
                self.gap();
                self.code = Some(CodeBlock {
                    label: "メタデータ".into(),
                    text: String::new(),
                });
            }
            Tag::HtmlBlock => {
                self.gap();
                self.in_html = true;
            }
            Tag::List(start) => {
                if self.lists.is_empty() {
                    self.gap();
                } else {
                    self.end_line();
                }
                self.lists.push(start);
            }
            Tag::Item => {
                self.end_line();
                let depth = self.lists.len().saturating_sub(1);
                let marker = match self.lists.last_mut() {
                    Some(Some(number)) => {
                        let marker = format!("{number}. ");
                        *number += 1;
                        marker
                    }
                    _ => BULLETS[depth % BULLETS.len()].to_owned(),
                };
                self.containers.push(Container::Item {
                    marker,
                    first: true,
                });
                self.fresh = true;
            }
            Tag::FootnoteDefinition(label) => {
                self.gap();
                self.words(&format!("[^{label}]: "), dim());
            }
            Tag::Table(alignments) => {
                self.gap();
                self.table = Some(Table {
                    alignments,
                    rows: Vec::new(),
                    head_rows: 0,
                    cell: String::new(),
                });
            }
            Tag::TableHead | Tag::TableRow => {
                if let Some(table) = &mut self.table {
                    table.rows.push(Vec::new());
                }
            }
            Tag::TableCell => {
                if let Some(table) = &mut self.table {
                    table.cell.clear();
                }
            }
            Tag::Emphasis => self.styles.push(Style::default().add_modifier(Modifier::ITALIC)),
            Tag::Strong => self.styles.push(Style::default().add_modifier(Modifier::BOLD)),
            Tag::Strikethrough => {
                let style = Style::default().add_modifier(Modifier::CROSSED_OUT);
                self.styles.push(style);
            }
            Tag::Link { dest_url, .. } => {
                let style = Style::default()
                    .fg(highlight::FUNCTION)
                    .add_modifier(Modifier::UNDERLINED);
                self.styles.push(style);
                self.links.push((dest_url.to_string(), String::new()));
            }
            Tag::Image { .. } => {
                self.text("[画像: ", dim());
                self.styles.push(dim());
            }
            Tag::Superscript
            | Tag::Subscript
            | Tag::DefinitionList
            | Tag::DefinitionListTitle
            | Tag::DefinitionListDefinition => self.styles.push(Style::default()),
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph | TagEnd::FootnoteDefinition => self.end_line(),
            TagEnd::Heading(level) => {
                self.styles.pop();
                self.end_line();
                let rule = match level {
                    HeadingLevel::H1 => "━",
                    HeadingLevel::H2 => "─",
                    _ => return,
                };
                self.begin_line();
                let rest = self.width.saturating_sub(self.used).max(1);
                self.append(&rule.repeat(rest), dim());
                self.end_line();
            }
            TagEnd::BlockQuote(_) | TagEnd::Item => {
                self.end_line();
                self.containers.pop();
                self.fresh = false;
            }
            TagEnd::CodeBlock | TagEnd::MetadataBlock(_) => {
                if let Some(code) = self.code.take() {
                    self.code_block(code);
                }
            }
            TagEnd::HtmlBlock => {
                self.in_html = false;
                self.end_line();
            }
            TagEnd::List(_) => {
                self.end_line();
                self.lists.pop();
            }
            TagEnd::Table => {
                if let Some(table) = self.table.take() {
                    self.table_block(table);
                }
            }
            TagEnd::TableHead => {
                if let Some(table) = &mut self.table {
                    table.head_rows = 1;
                }
            }
            TagEnd::TableCell => {
                if let Some(table) = &mut self.table {
                    let cell = std::mem::take(&mut table.cell);
                    if let Some(row) = table.rows.last_mut() {
                        row.push(cell.trim().to_owned());
                    }
                }
            }
            TagEnd::TableRow => {}
            TagEnd::Link => {
                self.styles.pop();
                let Some((url, text)) = self.links.pop() else {
                    return;
                };
                if !url.is_empty() && !url.starts_with('#') && url != text {
                    self.text(&format!(" ({url})"), dim());
                }
            }
            TagEnd::Image => {
                self.styles.pop();
                self.text("]", dim());
            }
            TagEnd::Emphasis
            | TagEnd::Strong
            | TagEnd::Strikethrough
            | TagEnd::Superscript
            | TagEnd::Subscript
            | TagEnd::DefinitionList
            | TagEnd::DefinitionListTitle
            | TagEnd::DefinitionListDefinition => {
                self.styles.pop();
            }
        }
    }

    fn style(&self) -> Style {
        let mut style = Style::default();
        for layer in &self.styles {
            style = style.patch(*layer);
        }
        style
    }

    /// 本文の文字。表の中ならセルに、リンクの中ならリンクの文字にも足す。
    fn text(&mut self, text: &str, style: Style) {
        let text = clean(text);
        if let Some(table) = &mut self.table {
            table.cell.push_str(&text);
            return;
        }
        if let Some((_, link_text)) = self.links.last_mut() {
            link_text.push_str(&text);
        }
        self.words(&text, style);
    }

    fn html(&mut self, text: &str) {
        for line in text.lines() {
            if line.trim().is_empty() {
                continue;
            }
            self.words(&clean(line), dim());
            self.end_line();
        }
    }

    /// 単語の区切りか全角文字の前で折り返しながら書く。
    fn words(&mut self, text: &str, style: Style) {
        for token in tokens(text) {
            if token == " " {
                if !self.content {
                    continue;
                }
                if self.used + 1 > self.width {
                    self.end_line();
                    continue;
                }
                self.append(" ", style);
                continue;
            }
            let width = text_width(&token);
            if self.content && self.used + width > self.width {
                self.end_line();
            }
            self.begin_line();
            if self.used + width <= self.width {
                self.append(&token, style);
                continue;
            }
            // 1 行に収まらない長い単語（URL など）は文字の途中で折り返す
            self.hard_wrap(&token, style);
        }
    }

    fn hard_wrap(&mut self, text: &str, style: Style) {
        let mut buffer = [0; 4];
        for character in text.chars() {
            let encoded = character.encode_utf8(&mut buffer);
            if self.content && self.used + text_width(encoded) > self.width {
                self.end_line();
            }
            self.begin_line();
            self.append(encoded, style);
        }
    }

    fn append(&mut self, text: &str, style: Style) {
        self.used += text_width(text);
        self.content = true;
        self.fresh = false;
        self.last_wide = text
            .chars()
            .last()
            .is_some_and(|character| !character.is_ascii());
        self.spans.push(Span::styled(text.to_owned(), style));
    }

    /// 行の頭に、引用の縦線とリストの印（続きの行は同じ幅の空白）を書く。
    fn begin_line(&mut self) {
        if self.open {
            return;
        }
        self.open = true;
        let mut prefix = Vec::new();
        for container in &mut self.containers {
            match container {
                Container::Quote => prefix.push(Span::styled(QUOTE_BAR, dim())),
                Container::Item { marker, first } => {
                    if *first {
                        let style = Style::default().fg(Color::Cyan);
                        prefix.push(Span::styled(marker.clone(), style));
                        *first = false;
                    } else {
                        prefix.push(Span::raw(" ".repeat(text_width(marker))));
                    }
                }
            }
        }
        for span in prefix {
            self.used += span.width();
            self.spans.push(span);
        }
    }

    fn end_line(&mut self) {
        if !self.open {
            return;
        }
        let spans = std::mem::take(&mut self.spans);
        self.lines.push(Line::from(spans));
        self.open = false;
        self.content = false;
        self.last_wide = false;
        self.used = 0;
    }

    /// ブロックの間に空行を 1 行だけ入れる。引用やリスト項目の先頭には入れない。
    fn gap(&mut self) {
        self.end_line();
        if self.fresh || self.lines.is_empty() {
            return;
        }
        let last_blank = self
            .lines
            .last()
            .is_some_and(|line| line.spans.iter().all(|span| span.content.trim().is_empty()));
        if last_blank {
            return;
        }
        let mut spans = Vec::new();
        for container in &self.containers {
            if matches!(container, Container::Quote) {
                spans.push(Span::styled(QUOTE_BAR.trim_end(), dim()));
            }
        }
        self.lines.push(Line::from(spans));
    }

    fn code_block(&mut self, code: CodeBlock) {
        let language = code.label.split_whitespace().next().unwrap_or_default();
        if language.eq_ignore_ascii_case("mermaid") {
            if let Some(diagram) = mermaid_diagram(&code.text) {
                self.diagram(&diagram);
                return;
            }
            self.begin_line();
            self.append("mermaid（図にできないため、コードのまま表示）", dim());
            self.end_line();
            self.code_lines(&code.text);
            return;
        }
        if !code.label.is_empty() {
            self.begin_line();
            self.append(&clean(&code.label), dim());
            self.end_line();
        }
        self.code_lines(&code.text);
    }

    fn code_lines(&mut self, text: &str) {
        let text = text.replace('\t', "    ");
        for line in text.trim_end_matches('\n').split('\n') {
            self.begin_line();
            self.append(CODE_INDENT, Style::default());
            self.hard_wrap(&clean(line), code_style());
            self.end_line();
        }
    }

    /// 図は折り返すと崩れるので、そのまま書く。幅からはみ出た分は横スクロールで見る。
    fn diagram(&mut self, diagram: &str) {
        for line in diagram.trim_end().lines() {
            self.begin_line();
            self.append(&clean(line), Style::default().fg(Color::Cyan));
            self.end_line();
        }
    }

    fn table_block(&mut self, table: Table) {
        let columns = table.rows.iter().map(Vec::len).max().unwrap_or(0);
        if columns == 0 {
            return;
        }
        let mut widths = vec![0; columns];
        for row in &table.rows {
            for (column, cell) in row.iter().enumerate() {
                widths[column] = widths[column].max(text_width(cell));
            }
        }
        let separators = 3 * (columns - 1);
        let total: usize = widths.iter().sum::<usize>() + separators;
        self.begin_line();
        let available = self.width.saturating_sub(self.used);
        if total <= available {
            self.aligned_table(&table, &widths);
        } else {
            self.stacked_table(&table);
        }
        self.end_line();
    }

    fn aligned_table(&mut self, table: &Table, widths: &[usize]) {
        for (index, row) in table.rows.iter().enumerate() {
            let header = index < table.head_rows;
            let style = if header {
                Style::default().add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            self.begin_line();
            for (column, width) in widths.iter().enumerate() {
                if column > 0 {
                    self.append(" │ ", dim());
                }
                let cell = row.get(column).map(String::as_str).unwrap_or_default();
                let alignment = table.alignments.get(column).copied();
                let padded = pad(cell, *width, alignment.unwrap_or(Alignment::None));
                self.append(&padded, style);
            }
            self.end_line();
            if index + 1 == table.head_rows {
                self.begin_line();
                for (column, width) in widths.iter().enumerate() {
                    if column > 0 {
                        self.append("─┼─", dim());
                    }
                    self.append(&"─".repeat(*width), dim());
                }
                self.end_line();
            }
        }
    }

    /// 幅に収まらない表は、行ごとに「見出し: 値」の形で縦に並べる。
    fn stacked_table(&mut self, table: &Table) {
        let header = table.rows.first().filter(|_| table.head_rows > 0);
        for (index, row) in table.rows.iter().enumerate().skip(table.head_rows) {
            if index > table.head_rows {
                self.end_line();
                self.begin_line();
                self.append(&"─".repeat(self.width.saturating_sub(self.used).min(8)), dim());
                self.end_line();
            }
            for (column, cell) in row.iter().enumerate() {
                if self.content {
                    self.end_line();
                }
                let label = header.and_then(|header| header.get(column));
                if let Some(label) = label.filter(|label| !label.is_empty()) {
                    let style = Style::default().add_modifier(Modifier::BOLD);
                    self.words(&format!("{label}: "), style);
                }
                self.words(cell, Style::default());
            }
        }
    }
}

/// Mermaid を罫線の図にする。対応していない図や書き方の誤りでは None を返す。
fn mermaid_diagram(source: &str) -> Option<String> {
    let config = mmdflux::RenderConfig::default();
    // 外部の描画処理が想定外の入力で止まっても、レビュー画面ごと落とさない
    let rendered = std::panic::catch_unwind(|| {
        mmdflux::render_diagram(source, mmdflux::OutputFormat::Text, &config)
    });
    let diagram = rendered.ok()?.ok()?;
    if diagram.trim().is_empty() {
        return None;
    }
    Some(diagram)
}

fn pad(cell: &str, width: usize, alignment: Alignment) -> String {
    let space = width.saturating_sub(text_width(cell));
    let (left, right) = match alignment {
        Alignment::Right => (space, 0),
        Alignment::Center => (space / 2, space - space / 2),
        Alignment::None | Alignment::Left => (0, space),
    };
    format!("{}{cell}{}", " ".repeat(left), " ".repeat(right))
}

/// 折り返しの単位に分ける。空白の連続は 1 つの空白にし、全角文字は 1 文字ずつにする。
fn tokens(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut word = String::new();
    let mut buffer = [0; 4];
    for character in text.chars() {
        if character.is_whitespace() {
            if !word.is_empty() {
                tokens.push(std::mem::take(&mut word));
            }
            if tokens.last().is_none_or(|last| last != " ") {
                tokens.push(" ".into());
            }
            continue;
        }
        let encoded = character.encode_utf8(&mut buffer);
        if CLOSING.contains(character) {
            if !word.is_empty() {
                word.push(character);
                tokens.push(std::mem::take(&mut word));
                continue;
            }
            if let Some(last) = tokens.last_mut().filter(|last| *last != " ") {
                last.push(character);
                continue;
            }
        }
        if text_width(encoded) > 1 {
            if !word.is_empty() {
                tokens.push(std::mem::take(&mut word));
            }
            tokens.push(encoded.to_owned());
            continue;
        }
        word.push(character);
    }
    if !word.is_empty() {
        tokens.push(word);
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(lines: &[Line]) -> Vec<String> {
        let mut texts = Vec::new();
        for line in lines {
            let text: String = line.spans.iter().map(|span| span.content.as_ref()).collect();
            texts.push(text.trim_end().to_owned());
        }
        texts
    }

    #[test]
    fn p_previews_markdown_sources_and_closing_returns_to_the_source() {
        use ratatui::backend::TestBackend;
        let (_fixture, mut app) = super::super::tests::app();
        super::super::tests::press(&mut app, KeyCode::Char('P'));
        assert!(matches!(app.overlay, Overlay::None));
        assert!(app.error.as_deref().is_some_and(|error| error.contains("Markdown")));

        let text = "# Guide\n\n- first\n".to_owned();
        app.overlay = Overlay::Source(Source::new("headcommit".into(), "README.md".into(), 1, text));
        super::super::tests::press(&mut app, KeyCode::Char('P'));
        assert!(matches!(app.overlay, Overlay::Markdown(_)));
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let screen: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .filter(|symbol| !symbol.trim().is_empty())
            .collect();
        assert!(screen.contains("整形表示README.md"));
        assert!(screen.contains("•first"));
        assert!(screen.contains("Guide") && !screen.contains("#Guide"));
        super::super::tests::press(&mut app, KeyCode::Esc);
        assert!(matches!(&app.overlay, Overlay::Source(source) if source.path == "README.md"));
    }

    #[test]
    fn markdown_paths_are_detected_by_extension() {
        assert!(is_markdown("README.md"));
        assert!(is_markdown("docs/Guide.MARKDOWN"));
        assert!(is_markdown("pages/index.mdx"));
        assert!(!is_markdown("src/main.rs"));
        assert!(!is_markdown("md"));
    }

    #[test]
    fn headings_lists_quotes_and_code_lose_their_markup() {
        let text = "# Title\n\nSome **bold** and `code` with a [link](https://example.com).\n\n- one\n- two\n  1. nested\n\n> quoted\n\n```mermaid\ngraph TD\n  A-->B\n```\n\n---\n";
        let lines = render(text, 40);
        let texts = plain(&lines);
        assert_eq!(texts[0], "Title");
        assert!(texts[1].starts_with('━'));
        assert!(texts.contains(&"Some bold and code with a link".to_owned()));
        assert!(texts.contains(&"(https://example.com).".to_owned()));
        assert!(texts.contains(&"• one".to_owned()));
        assert!(texts.contains(&"  1. nested".to_owned()));
        assert!(texts.contains(&"│ quoted".to_owned()));
        assert!(!texts.iter().any(|text| text.contains("graph TD") || text.contains("-->")));
        assert!(texts.iter().any(|text| text.contains("│ A │")));
        assert!(texts.iter().any(|text| text.contains("│ B │")));
        assert!(texts.iter().any(|text| text.contains("▼")));
        assert!(texts.iter().all(|text| !text.contains("**") && !text.contains('`')));
        let bold = lines
            .iter()
            .flat_map(|line| &line.spans)
            .find(|span| span.content == "bold")
            .unwrap();
        assert!(bold.style.add_modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn wide_diagrams_scroll_sideways_within_their_width() {
        use ratatui::backend::TestBackend;
        let (_fixture, mut app) = super::super::tests::app();
        let text = "```mermaid\nflowchart LR\n  first --> second --> third --> fourth --> fifth\n```\n";
        let view = MarkdownView::new("a.md".into(), text.into(), None);
        app.overlay = Overlay::Markdown(Box::new(view));
        let mut terminal = Terminal::new(TestBackend::new(40, 20)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let max = match &app.overlay {
            Overlay::Markdown(view) => view.max_horizontal,
            _ => panic!(),
        };
        assert!(max > 0);
        for _ in 0..100 {
            super::super::tests::press(&mut app, KeyCode::Char('l'));
        }
        assert!(matches!(&app.overlay, Overlay::Markdown(view) if view.horizontal == max));
        super::super::tests::press(&mut app, KeyCode::Char('h'));
        assert!(matches!(&app.overlay, Overlay::Markdown(view) if view.horizontal == max - 4));
    }

    #[test]
    fn unsupported_mermaid_falls_back_to_code() {
        let texts = plain(&render("```mermaid\npie title Pets\n  \"Dogs\" : 3\n```\n", 60));
        assert!(texts[0].starts_with("mermaid（図にできない"));
        assert_eq!(texts[1], "  pie title Pets");
    }

    #[test]
    fn long_text_wraps_at_words_and_between_wide_characters() {
        let lines = render("alpha beta gamma\n\n日本語の文章を折り返す", 11);
        assert_eq!(plain(&lines), ["alpha beta", "gamma", "", "日本語の文", "章を折り返", "す"]);
        for line in &lines {
            assert!(line.width() <= 11);
        }
        let item = render("- alpha beta gamma", 10);
        assert_eq!(plain(&item), ["• alpha", "  beta", "  gamma"]);
    }

    #[test]
    fn tables_align_columns_or_stack_when_too_wide() {
        let text = "| 名前 | 値 |\n|:--|--:|\n| a | 1 |\n| long | 200 |\n";
        assert_eq!(
            plain(&render(text, 40)),
            ["名前 │  値", "─────┼────", "a    │   1", "long │ 200"]
        );
        assert_eq!(
            plain(&render(text, 8)),
            ["名前: a", "値: 1", "────────", "名前:", "long", "値: 200"]
        );
    }

    #[test]
    fn task_lists_and_japanese_soft_breaks_render_naturally() {
        let texts = plain(&render("- [x] done\n- [ ] todo\n\n一行目\n二行目\nnext\nline", 40));
        assert_eq!(texts, ["• ☑ done", "• ☐ todo", "", "一行目二行目next line"]);
    }
}
