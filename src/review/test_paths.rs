//! Naming conventions used by the symbol search and file-reference UI.
const DIRECTORIES: &[&str] = &[
    "test",
    "tests",
    "__test__",
    "__tests__",
    "spec",
    "specs",
    "e2e",
    "testdata",
];
const MARKERS: &[&str] = &[".test.", ".spec.", "_test.", "_spec.", "-test.", "-spec."];
const PREFIXES: &[&str] = &["test_", "test.", "tests.", "spec.", "specs."];

pub(super) fn is_test_path(path: &str) -> bool {
    let mut parts = path.rsplit('/');
    let file = parts.next().unwrap_or_default().to_ascii_lowercase();
    parts.any(|part| DIRECTORIES.iter().any(|dir| part.eq_ignore_ascii_case(dir)))
        || MARKERS.iter().any(|marker| file.contains(marker))
        || PREFIXES.iter().any(|prefix| file.starts_with(prefix))
}

// Filter in Git before its output reaches grep_bounded's byte and hit limits.
pub(super) fn exclude_pathspecs() -> impl Iterator<Item = String> {
    DIRECTORIES
        .iter()
        .map(|dir| format!(":(exclude,glob,icase)**/{dir}/**"))
        .chain(
            MARKERS
                .iter()
                .map(|marker| format!(":(exclude,glob,icase)**/*{marker}*")),
        )
        .chain(
            PREFIXES
                .iter()
                .map(|prefix| format!(":(exclude,glob,icase)**/{prefix}*")),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_test_directories_and_common_filename_patterns() {
        for path in [
            "tests/main.rs",
            "src/__tests__/cart.ts",
            "src/Cart.Spec.TSX",
            "src/foo_test.go",
            "src/test_cart.py",
            "e2e/smoke.ts",
        ] {
            assert!(is_test_path(path), "{path}");
        }
        for path in [
            "src/contest.rs",
            "src/testing/runner.ts",
            "src/Latest.ts",
            "src/cart.ts",
        ] {
            assert!(!is_test_path(path), "{path}");
        }
    }
}
