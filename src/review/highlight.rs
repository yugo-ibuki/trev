//! 文法による色付け。暗い背景向けの落ち着いた色（One Dark に近い配色）を使い、通常の文字色と行の地色は上書きしない。
use std::collections::BTreeMap;
use std::sync::OnceLock;

use ratatui::style::{Color, Style};
use ratatui::text::Span;
use two_face::re_exports::syntect::{
    easy::HighlightLines,
    highlighting::{Color as SyntaxColor, StyleModifier, Theme, ThemeItem, ThemeSettings},
    parsing::SyntaxSet,
    util::LinesWithEndings,
};

use super::git::{FileDiff, LineKind, Repository};

pub(super) type Spans = Vec<Span<'static>>;

const MAX_SOURCE: usize = 1_000_000;
const MAX_LINE: usize = 16_384;

fn extension(path: &str) -> Option<&'static str> {
    let filename = path.rsplit('/').next()?;
    match filename.to_ascii_lowercase().as_str() {
        ".bashrc"
        | ".bash_aliases"
        | ".bash_completions"
        | ".bash_functions"
        | ".bash_login"
        | ".bash_logout"
        | ".bash_profile"
        | ".bash_variables"
        | ".profile"
        | ".zlogin"
        | ".zlogout"
        | ".zprofile"
        | ".zshenv"
        | ".zshrc" => return Some("sh"),
        _ => {}
    }
    let (_, extension) = filename.rsplit_once('.')?;
    match extension.to_ascii_lowercase().as_str() {
        "ts" | "mts" | "cts" => Some("ts"),
        // 同梱の JSX 対応文法は TSX として登録されている。
        "tsx" | "jsx" => Some("tsx"),
        "js" | "mjs" | "cjs" => Some("js"),
        "html" | "htm" => Some("html"),
        "css" => Some("css"),
        "dart" => Some("dart"),
        "rs" => Some("rs"),
        "py" | "pyw" | "pyi" => Some("py"),
        "go" => Some("go"),
        "sh" | "bash" | "zsh" | "zsh-theme" => Some("sh"),
        "fish" => Some("fish"),
        "json" => Some("json"),
        "graphql" | "graphqls" | "gql" => Some("graphql"),
        "md" | "markdown" => Some("md"),
        _ => None,
    }
}

/// UI スレッドでも呼べる軽い判定。文法集はここでは読み込まない。
pub(super) fn supports(path: &str) -> bool {
    extension(path).is_some()
}

fn syntaxes() -> &'static SyntaxSet {
    static SYNTAXES: OnceLock<SyntaxSet> = OnceLock::new();
    // Desktop の code_highlight と同じ文法集・拡張子別名を使う。
    // egui の LayoutJob は端末に描けないため、出力は ratatui の Span で作る。
    SYNTAXES.get_or_init(two_face::syntax::extra_newlines)
}

// Syntect 内でだけ使う分類 ID。実際に描く色は terminal_style で決める。
fn marker(id: u8) -> SyntaxColor {
    SyntaxColor {
        r: id,
        g: 0,
        b: 0,
        a: 255,
    }
}

fn theme() -> &'static Theme {
    static THEME: OnceLock<Theme> = OnceLock::new();
    THEME.get_or_init(|| Theme {
        settings: ThemeSettings {
            foreground: Some(marker(0)),
            ..Default::default()
        },
        // 同じ文字に複数の分類が当たるときは、より詳しい分類が優先される。
        scopes: [
            ("keyword, storage, storage.type.keyword", 1),
            ("string", 2),
            (
                "constant.numeric, constant.language, constant.other, entity.name.constant, variable.other.constant",
                3,
            ),
            (
                "entity.name.type, support.type, support.class, entity.name.class, entity.name.struct, entity.name.enum, entity.name.trait, storage.type.go",
                4,
            ),
            (
                "entity.name.function, support.function, variable.function, meta.function-call.identifier",
                5,
            ),
            ("comment", 6),
            ("keyword.operator, constant.character.escape", 7),
            (
                "variable.language, support.macro, entity.name.macro, meta.annotation, meta.attribute, entity.other.attribute-name, storage.type.annotation",
                8,
            ),
            // HTML / JSX のタグ名、CSS のセレクターとプロパティ名
            ("entity.name.tag", 5),
            ("entity.other.attribute-name.class.css, entity.other.attribute-name.id.css", 5),
            ("support.type.property-name.css, meta.property-name.css", 4),
            // JSON: 値の文字列と見分けられるよう、キーは別の色にする
            ("meta.mapping.key string", 8),
            // GraphQL: フィールドや引数の型の参照も、定義と同じ型の色にする
            ("variable.type.graphql", 4),
            // Shell (sh / bash / zsh / fish): 展開される変数とコマンドのオプションを見分ける
            (
                "punctuation.definition.variable.shell, source.shell punctuation.section.expansion.parameter, variable.other.readwrite.shell, punctuation.definition.variable.fish, variable.other.fish",
                8,
            ),
            ("variable.parameter.option.shell, variable.parameter.fish", 3),
            // Markdown
            ("markup.heading", 5),
            ("markup.bold", 3),
            ("markup.italic", 1),
            ("markup.raw.inline", 2),
            ("punctuation.definition.raw, markup.quote", 6),
            ("meta.link.inline.description, meta.link.reference.description", 7),
            ("markup.underline.link", 6),
            ("punctuation.definition.list_item, markup.list.numbered.bullet", 8),
        ]
        .into_iter()
        .map(|(scope, id)| ThemeItem {
            scope: scope.parse().expect("固定の構文セレクタ"),
            style: StyleModifier {
                foreground: Some(marker(id)),
                ..Default::default()
            },
        })
        .collect(),
        ..Default::default()
    })
}

/// キーワード（紫）
pub(super) const KEYWORD: Color = Color::Rgb(198, 120, 221);
/// 文字列（緑）
pub(super) const STRING: Color = Color::Rgb(152, 195, 121);
/// 数値・定数（橙）
pub(super) const CONSTANT: Color = Color::Rgb(209, 154, 102);
/// 型（黄）
pub(super) const TYPE: Color = Color::Rgb(229, 192, 123);
/// 関数（青）
pub(super) const FUNCTION: Color = Color::Rgb(97, 175, 239);
/// コメント（灰）
pub(super) const COMMENT: Color = Color::Rgb(127, 132, 142);
/// 演算子・エスケープ（水色）
pub(super) const OPERATOR: Color = Color::Rgb(86, 182, 194);
/// self やマクロ、属性（赤）
pub(super) const SPECIAL: Color = Color::Rgb(224, 108, 117);

fn terminal_style(color: SyntaxColor) -> Style {
    let color = match color.r {
        1 => KEYWORD,
        2 => STRING,
        3 => CONSTANT,
        4 => TYPE,
        5 => FUNCTION,
        6 => COMMENT,
        7 => OPERATOR,
        8 => SPECIAL,
        _ => return Style::default(),
    };
    Style::default().fg(color)
}

/// 全文を先頭から解析し、必要な行だけ渡す。途中で失敗したら以後は無色で残す。
fn visit(path: &str, text: &str, mut emit: impl FnMut(usize, Option<Spans>)) -> Option<()> {
    if text.len() > MAX_SOURCE || text.lines().any(|line| line.len() > MAX_LINE) {
        return None;
    }
    let syntax = syntaxes().find_syntax_by_extension(extension(path)?)?;
    let mut highlighter = HighlightLines::new(syntax, theme());
    let mut failed = false;
    for (index, line) in LinesWithEndings::from(text).enumerate() {
        let visible = line.strip_suffix('\n').unwrap_or(line);
        let visible = if line.ends_with('\n') {
            visible.strip_suffix('\r').unwrap_or(visible)
        } else {
            visible
        };
        let spans = if failed {
            None
        } else {
            match highlighter.highlight_line(line, syntaxes()) {
                Ok(parts) => {
                    let mut offset = 0;
                    Some(
                        parts
                            .into_iter()
                            .filter_map(|(style, part)| {
                                let start = offset;
                                offset += part.len();
                                let end = offset.min(visible.len());
                                (start < end).then(|| {
                                    Span::styled(
                                        line[start..end].to_owned(),
                                        terminal_style(style.foreground),
                                    )
                                })
                            })
                            .collect(),
                    )
                }
                Err(_) => {
                    failed = true;
                    None
                }
            }
        };
        emit(index, spans);
    }
    Some(())
}

pub(super) fn source(path: &str, text: &str) -> Option<Vec<Spans>> {
    if !supports(path) {
        return None;
    }
    let lines: Vec<_> = text.lines().collect();
    let mut output = Vec::with_capacity(lines.len());
    visit(path, text, |index, spans| {
        output.push(spans.unwrap_or_else(|| vec![Span::raw(lines[index].to_owned())]));
    })?;
    Some(output)
}

pub(super) fn diff(
    repository: &Repository,
    merge_base: &str,
    head_commit: &str,
    file: &FileDiff,
) -> Vec<Option<Spans>> {
    let mut output = vec![None; file.lines.len()];
    for (removed, commit, path) in [
        (true, merge_base, file.old_path.as_str()),
        (false, head_commit, file.new_path.as_str()),
    ] {
        if !supports(path) {
            continue;
        }
        let mut needed: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (index, line) in file.lines.iter().enumerate() {
            let number = match (removed, line.kind) {
                (true, LineKind::Removed) => line.old_line,
                (false, LineKind::Added | LineKind::Context) => line.new_line,
                _ => None,
            };
            if let Some(number) = number.and_then(|n| n.checked_sub(1)) {
                needed.entry(number as usize).or_default().push(index);
            }
        }
        if needed.is_empty() {
            continue;
        }
        let Ok(text) = repository.file_text(commit, path) else {
            continue;
        };
        let _ = visit(path, &text, |number, spans| {
            if let Some(indices) = needed.get(&number) {
                for &index in indices {
                    // 色を付ける文字が差分本文と一致する場合だけ採用する。
                    if let Some(spans) = &spans {
                        let body: String = spans.iter().map(|span| span.content.as_ref()).collect();
                        if body == file.lines[index].text {
                            output[index] = Some(spans.clone());
                        }
                    }
                }
            }
        });
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(spans: &Spans) -> String {
        spans.iter().map(|span| span.content.as_ref()).collect()
    }

    #[test]
    fn real_grammars_color_keywords_strings_and_comments() {
        for (path, text) in [
            ("a.ts", "const name: string = \"猫\"; // comment"),
            ("a.js", "const name = \"猫\"; // comment"),
            ("a.MJS", "export const name = \"猫\"; // comment"),
            ("a.CJS", "const name = require(\"pkg\"); // comment"),
            ("a.JSX", "const node = <div title=\"猫\" />; // comment"),
            ("a.dart", "final name = \"猫\"; // comment"),
            ("a.rs", "let name = \"猫\"; // comment"),
            ("a.py", "return \"猫\" # comment"),
        ] {
            let result = source(path, text).unwrap_or_else(|| panic!("no grammar for {path}"));
            assert_eq!(body(&result[0]), text);
            for color in [KEYWORD, STRING, COMMENT] {
                assert!(
                    result[0].iter().any(|span| span.style.fg == Some(color)),
                    "{path}: {color:?} {result:?}"
                );
            }
            assert!(result[0].iter().all(|span| span.style.bg.is_none()));
        }
    }

    #[test]
    fn html_and_css_color_markup_and_stylesheet_tokens() {
        let html = "<article title=\"猫\">Hi</article><!-- note -->";
        for path in ["index.html", "index.HTM"] {
            let spans = &source(path, html).unwrap()[0];
            assert_eq!(body(spans), html);
            for (token, color) in [
                ("article", FUNCTION),
                ("title", SPECIAL),
                ("猫", STRING),
                ("note", COMMENT),
            ] {
                assert!(
                    spans
                        .iter()
                        .any(|span| span.content.contains(token) && span.style.fg == Some(color)),
                    "{path}: {token} {spans:?}"
                );
            }
        }
        let jsx = source("card.jsx", "const node = <article title=\"x\" />;").unwrap();
        assert!(jsx[0]
            .iter()
            .any(|span| span.content == "article" && span.style.fg == Some(FUNCTION)));

        let css = ".card { color: red; margin: 12px; } /* note */";
        let spans = &source("site.CSS", css).unwrap()[0];
        assert_eq!(body(spans), css);
        for (token, color) in [
            ("card", FUNCTION),
            ("color", TYPE),
            ("12", CONSTANT),
            ("note", COMMENT),
        ] {
            assert!(
                spans
                    .iter()
                    .any(|span| span.content.contains(token) && span.style.fg == Some(color)),
                "css: {token} {spans:?}"
            );
        }
    }

    #[test]
    fn json_markdown_and_go_get_their_own_colors() {
        let json = source("a.json", "{\"name\": \"猫\", \"count\": 12}").unwrap();
        let mut json_colors = Vec::new();
        for span in &json[0] {
            json_colors.push((span.content.to_string(), span.style.fg));
        }
        assert!(json_colors.contains(&("name".into(), Some(SPECIAL))));
        assert!(json_colors.contains(&("猫".into(), Some(STRING))));
        assert!(json_colors.contains(&("12".into(), Some(CONSTANT))));

        let markdown = source("a.md", "# 見出し\n- **太字** と `code`\n").unwrap();
        assert!(markdown[0].iter().all(|span| span.style.fg == Some(FUNCTION)));
        assert!(markdown[1]
            .iter()
            .any(|span| span.content == "太字" && span.style.fg == Some(CONSTANT)));
        assert!(markdown[1]
            .iter()
            .any(|span| span.content == "code" && span.style.fg == Some(STRING)));

        let go = source("a.go", "func (i *Item) Show() error {").unwrap();
        let mut go_colors = Vec::new();
        for span in &go[0] {
            go_colors.push((span.content.to_string(), span.style.fg));
        }
        assert!(go_colors.contains(&("func".into(), Some(KEYWORD))));
        assert!(go_colors.contains(&("Item".into(), Some(TYPE))));
        assert!(go_colors.contains(&("Show".into(), Some(FUNCTION))));
        assert!(go_colors.contains(&("error".into(), Some(TYPE))));
    }

    #[test]
    fn graphql_schemas_and_queries_get_colors() {
        let text = "type Query {\n  user(id: ID!): User @deprecated(reason: \"old\")\n}\n# note\nenum Role { ADMIN }\n";
        for path in ["schema.graphql", "schema.graphqls", "query.GQL"] {
            let lines = source(path, text).unwrap();
            let mut colors = Vec::new();
            for line in &lines {
                for span in line {
                    colors.push((span.content.to_string(), span.style.fg));
                }
            }
            assert!(colors.contains(&("type".into(), Some(KEYWORD))), "{path}");
            assert!(colors.contains(&("Query".into(), Some(TYPE))));
            assert!(colors.contains(&("ID".into(), Some(TYPE))));
            assert!(colors.contains(&("User".into(), Some(TYPE))));
            assert!(colors.contains(&("deprecated".into(), Some(FUNCTION))));
            assert!(colors.contains(&("old".into(), Some(STRING))));
            assert!(colors.contains(&(" note".into(), Some(COMMENT))));
            assert!(colors.contains(&("ADMIN".into(), Some(CONSTANT))));
        }
    }

    #[test]
    fn shell_scripts_for_bash_zsh_and_fish_get_colors() {
        let posix_and_zsh = "export FOO=\"${BAR:-default}\" # note\nif [[ -f \"$HOME/.zshrc\" ]]; then\n  echo -n \"$FOO\" | tr a-z A-Z\nfi\n";
        for path in [
            "build.sh",
            "build.SH",
            "deploy.bash",
            "prompt.zsh",
            "robbyrussell.zsh-theme",
            "home/.zshrc",
            "home/.zshenv",
            "home/.zprofile",
            "home/.bashrc",
            "home/.bash_profile",
            "home/.profile",
        ] {
            let lines = source(path, posix_and_zsh).unwrap_or_else(|| panic!("no grammar for {path}"));
            let mut colors = Vec::new();
            for line in &lines {
                for span in line {
                    colors.push((span.content.to_string(), span.style.fg));
                }
            }
            assert!(colors.contains(&("export".into(), Some(KEYWORD))), "{path}");
            assert!(colors.contains(&("BAR".into(), Some(SPECIAL))), "{path}");
            assert!(colors.contains(&("default".into(), Some(STRING))), "{path}");
            assert!(colors.contains(&(" note".into(), Some(COMMENT))), "{path}");
            assert!(colors.contains(&("if".into(), Some(KEYWORD))), "{path}");
            assert!(colors.contains(&("HOME".into(), Some(SPECIAL))), "{path}");
            assert!(colors.contains(&("echo".into(), Some(FUNCTION))), "{path}");
            assert!(colors.contains(&("n".into(), Some(CONSTANT))), "{path}");
            assert!(colors.contains(&("|".into(), Some(OPERATOR))), "{path}");
        }

        let fish = "function greet --argument-names name # note\n  if test -n \"$name\"\n    set -gx COUNT 42\n    echo \"hi $name\" | string upper\n  end\nend\n";
        for path in ["config.fish", "functions/greet.FISH"] {
            let lines = source(path, fish).unwrap_or_else(|| panic!("no grammar for {path}"));
            let mut colors = Vec::new();
            for line in &lines {
                for span in line {
                    colors.push((span.content.to_string(), span.style.fg));
                }
            }
            assert!(colors.contains(&("function".into(), Some(KEYWORD))), "{path}");
            assert!(colors.contains(&("greet".into(), Some(FUNCTION))), "{path}");
            assert!(colors.contains(&("argument-names".into(), Some(CONSTANT))), "{path}");
            assert!(colors.contains(&(" note".into(), Some(COMMENT))), "{path}");
            assert!(colors.contains(&("name".into(), Some(SPECIAL))), "{path}");
            assert!(colors.contains(&("42".into(), Some(CONSTANT))), "{path}");
            assert!(colors.contains(&("hi ".into(), Some(STRING))), "{path}");
            assert!(colors.contains(&("|".into(), Some(OPERATOR))), "{path}");
            assert!(colors.contains(&("end".into(), Some(KEYWORD))), "{path}");
        }

        assert!(!supports("cpu.profile"));
    }

    #[test]
    fn aliases_and_case_preserve_typescript_and_python_grammars() {
        for path in [
            "a.MTS", "a.CTS", "a.TS", "a.TSX", "a.DART", "a.RS", "a.PYW", "a.PYI",
        ] {
            assert!(supports(path));
            assert!(source(path, "name = 1").is_some(), "{path}");
        }
        for path in ["a.txt", "folder.rs/file", "a"] {
            assert!(!supports(path));
        }
    }

    #[test]
    fn multiline_state_and_raw_utf8_control_text_are_preserved() {
        let text = "/* start\r\n猫\t\u{1b}[31m\r\n*/\nlet x = 1;\n";
        let result = source("a.rs", text).unwrap();
        assert_eq!(result.len(), text.lines().count());
        for (spans, line) in result.iter().zip(text.lines()) {
            assert_eq!(body(spans), line);
        }
        assert!(result[1].iter().all(|span| span.style.fg == Some(COMMENT)));
        assert!(result[3].iter().any(|span| span.style.fg == Some(KEYWORD)));
        assert_eq!(source("a.txt", text), None);
        assert_eq!(source("a.rs", &"x".repeat(MAX_LINE + 1)), None);
        assert_eq!(source("a.rs", &"x\n".repeat(MAX_SOURCE)), None);
    }

    #[test]
    fn diff_reads_both_snapshots_before_hunks_and_uses_each_filename() {
        use super::super::git::DiffLine;
        use std::{fs, process::Command};
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("cli-highlight-{}-{stamp}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        let git = |args: &[&str]| {
            let output = Command::new("git")
                .arg("-C")
                .arg(&root)
                .args([
                    "-c",
                    "user.name=Test",
                    "-c",
                    "user.email=test@example.invalid",
                    "-c",
                    "commit.gpgsign=false",
                ])
                .args(args)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8(output.stdout).unwrap().trim().to_owned()
        };
        git(&["init", "-b", "main"]);
        fs::write(
            root.join("old.rs"),
            "/* outside hunk\n2\n3\n4\n5\ninside old\nshared context\n*/\n",
        )
        .unwrap();
        git(&["add", "."]);
        git(&["commit", "-m", "old"]);
        let old = git(&["rev-parse", "HEAD"]);
        fs::remove_file(root.join("old.rs")).unwrap();
        fs::write(
            root.join("new.py"),
            "value = \"\"\"outside hunk\n2\n3\n4\n5\ninside new\nshared context\n\"\"\"\nreturn \"猫\"\n",
        )
        .unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-m", "new"]);
        let head = git(&["rev-parse", "HEAD"]);
        let repo = Repository::discover(&root).unwrap();
        let line = |kind, text: &str, old_line, new_line| DiffLine {
            kind,
            text: text.into(),
            old_line,
            new_line,
        };
        let mut file = FileDiff::new(
            "old.rs".into(),
            "new.py".into(),
            'R',
            String::new(),
            vec![
                line(LineKind::Header, "@@ -6,2 +6,3 @@", None, None),
                line(LineKind::Removed, "inside old", Some(6), None),
                line(LineKind::Added, "inside new", None, Some(6)),
                line(LineKind::Context, "shared context", Some(7), Some(7)),
                line(LineKind::Added, "return \"猫\"", None, Some(9)),
            ],
        );
        let result = diff(&repo, &old, &head, &file);
        assert!(result[0].is_none());
        assert!(result[1]
            .as_ref()
            .unwrap()
            .iter()
            .all(|span| span.style.fg == Some(COMMENT)));
        assert!(result[2]
            .as_ref()
            .unwrap()
            .iter()
            .all(|span| span.style.fg == Some(STRING)));
        assert!(result[3]
            .as_ref()
            .unwrap()
            .iter()
            .all(|span| span.style.fg == Some(STRING)));
        assert!(result[4]
            .as_ref()
            .unwrap()
            .iter()
            .any(|span| span.style.fg == Some(KEYWORD)));
        for (spans, line) in result.iter().zip(&file.lines) {
            if let Some(spans) = spans {
                assert_eq!(body(spans), line.text);
            }
        }
        // 削除後のパスは取得不能でも、削除行は比較元から色を付ける。
        file.status = 'D';
        file.new_path = "missing.rs".into();
        let result = diff(&repo, &old, &head, &file);
        assert!(result[1].is_some());
        assert!(result[2..].iter().all(Option::is_none));
        file.old_path = "missing.rs".into();
        assert!(diff(&repo, &old, &head, &file).iter().all(Option::is_none));
    }
}
