//! Inertia merges a page's props over the props every page shares, so a page prop named like a
//! shared one hides it. The layout shows the shared `status` as the flash message, so a page that
//! also sends an object as `status` breaks in the browser. This test keeps the names apart.

use std::fs;
use std::path::{Path, PathBuf};

/// The top-level keys of every `props! { .. }` in a Rust source file.
fn prop_keys(source: &str) -> Vec<String> {
    let mut keys = Vec::new();
    let mut rest = source;
    while let Some(start) = rest.find("props! {") {
        let body = &rest[start + "props! {".len()..];
        let mut depth = 0;
        let mut entry = String::new();
        let mut end = body.len();
        for (index, character) in body.char_indices() {
            match character {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' => depth -= 1,
                '}' if depth == 0 => {
                    end = index;
                    break;
                }
                '}' => depth -= 1,
                ',' if depth == 0 => {
                    keys.extend(key(&entry));
                    entry.clear();
                    continue;
                }
                _ => {}
            }
            entry.push(character);
        }
        keys.extend(key(&entry));
        rest = &body[end..];
    }

    keys
}

/// The key of one `props!` entry: `name`, `name => value` or `"name" => value`.
fn key(entry: &str) -> Option<String> {
    let name = entry.trim().split("=>").next()?.trim().trim_matches('"');
    (!name.is_empty()).then(|| name.to_owned())
}

fn rust_files(directory: &Path, files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, files);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            files.push(path);
        }
    }
}

#[test]
fn no_page_prop_hides_a_shared_prop() {
    let shared = prop_keys(&fs::read_to_string("src/http/middleware/handle_inertia_requests.rs").unwrap());
    assert!(shared.contains(&"status".to_owned()), "{shared:?}");

    let mut files = Vec::new();
    rust_files(Path::new("src/http/handlers"), &mut files);
    let mut clashes = Vec::new();
    for file in files {
        for key in prop_keys(&fs::read_to_string(&file).unwrap()) {
            if shared.contains(&key) {
                clashes.push(format!("{}: {key}", file.display()));
            }
        }
    }

    assert!(clashes.is_empty(), "These page props hide a shared prop: {clashes:?}");
}

#[test]
fn prop_keys_reads_each_top_level_key() {
    let source = r#"props! { site, "label" => x, rows => vec![a, b], info => json!({ "a": 1, "b": 2 }) }"#;
    assert_eq!(prop_keys(source), ["site", "label", "rows", "info"]);
}
