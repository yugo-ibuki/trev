//! ファイル一覧で、ファイルの種類（コード・テスト・ドキュメント）をパスから見分けて色を付ける。
//! 色はシンタックスハイライトの配色にそろえる。
use ratatui::style::Style;

use crate::review::{highlight, test_paths};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileKind {
    Code,
    Test,
    Document,
    Other,
}

const CODE_EXTENSIONS: &[&str] = &[
    "rs", "ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs", "dart", "py", "pyi", "go",
    "java", "kt", "kts", "swift", "rb", "c", "h", "cc", "cpp", "hpp", "cs", "php", "scala",
    "vue", "svelte", "sh", "bash", "zsh", "zsh-theme", "fish", "lua", "sql", "ex", "exs", "elm",
    "hs", "m", "mm", "graphql", "graphqls", "gql",
];

const DOCUMENT_EXTENSIONS: &[&str] = &["md", "mdx", "markdown", "rst", "adoc", "txt"];

/// 拡張子がなくてもドキュメントとみなすファイル名
const DOCUMENT_NAMES: &[&str] = &["readme", "changelog", "license", "contributing", "authors"];

fn kind(path: &str) -> FileKind {
    let lower = path.to_lowercase();
    let name = lower.rsplit('/').next().unwrap_or_default();
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) => (stem, extension),
        None => (name, ""),
    };
    if DOCUMENT_EXTENSIONS.contains(&extension) {
        return FileKind::Document;
    }
    let first_folder = lower.split('/').next().unwrap_or_default();
    if first_folder == "docs" || first_folder == "doc" {
        return FileKind::Document;
    }
    let base_name = stem.split('.').next().unwrap_or_default();
    if DOCUMENT_NAMES.contains(&base_name) {
        return FileKind::Document;
    }
    if !CODE_EXTENSIONS.contains(&extension) {
        return FileKind::Other;
    }
    if test_paths::is_test_path(path) {
        FileKind::Test
    } else {
        FileKind::Code
    }
}

/// ファイル名に付ける色。コードは青、テストは緑、ドキュメントは黄。それ以外は付けない。
pub(super) fn file_name_style(path: &str) -> Style {
    let color = match kind(path) {
        FileKind::Code => highlight::FUNCTION,
        FileKind::Test => highlight::STRING,
        FileKind::Document => highlight::TYPE,
        FileKind::Other => return Style::default(),
    };
    Style::default().fg(color)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_code_tests_and_documents_apart() {
        let cases = [
            ("src/review/tui.rs", FileKind::Code),
            ("apps/app/lib/main.dart", FileKind::Code),
            ("cmd/server/main.go", FileKind::Code),
            ("scripts/deploy.sh", FileKind::Code),
            ("functions/prompt.fish", FileKind::Code),
            ("tests/cli.rs", FileKind::Test),
            ("src/__tests__/button.tsx", FileKind::Test),
            ("app/test/widget_test.dart", FileKind::Test),
            ("pkg/server_test.go", FileKind::Test),
            ("src/button.test.ts", FileKind::Test),
            ("src/button.spec.tsx", FileKind::Test),
            ("scripts/test_build.py", FileKind::Test),
            ("src/main/java/FooTest.java", FileKind::Test),
            ("src/latest.rs", FileKind::Code),
            ("README.md", FileKind::Document),
            ("docs/setup.html", FileKind::Document),
            ("LICENSE", FileKind::Document),
            ("CHANGELOG", FileKind::Document),
            ("notes.txt", FileKind::Document),
            ("Cargo.toml", FileKind::Other),
            ("package.json", FileKind::Other),
            (".gitignore", FileKind::Other),
        ];
        for (path, expected) in cases {
            assert_eq!(kind(path), expected, "{path}");
        }
    }
}
