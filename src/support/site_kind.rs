//! Works out what a Site runs from the files at the top of its repository, so nobody has to say.

use crate::models::SiteKind;
use crate::support::github::Repository;

/// What a repository's files say about the Site it would become.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Detected {
    Kind(SiteKind),
    /// It holds a Laravel PHP app and a Laravel Rust app.
    Both,
    /// It holds neither, as an empty repository does.
    Neither,
}

impl Detected {
    pub fn kind(self) -> Option<SiteKind> {
        match self {
            Self::Kind(kind) => Some(kind),
            Self::Both | Self::Neither => None,
        }
    }

    /// Why the Console has to ask what the Site runs, or `None` when it needn't.
    pub fn question(self, branch: &str) -> Option<String> {
        match self {
            Self::Kind(_) => None,
            Self::Both => Some(format!(
                "{branch} has both a composer.json that requires laravel/framework and a Cargo.toml that uses \
                 laravel-rust, so the Console can't tell which one this Site runs."
            )),
            Self::Neither => Some(format!(
                "The Console can't tell what this Site runs: it found no composer.json that requires \
                 laravel/framework, and no Cargo.toml that uses laravel-rust, at the top of {branch}."
            )),
        }
    }
}

/// Reads the repository's `composer.json` and `Cargo.toml` on `branch` through the GitHub App.
pub async fn detect(repository: &str, branch: &str) -> laravel::Result<Detected> {
    let repository = Repository::connect(repository).await?;
    let composer = repository.file("composer.json", branch).await?;
    let cargo = repository.file("Cargo.toml", branch).await?;

    Ok(from_files(composer.as_deref(), cargo.as_deref()))
}

fn from_files(composer: Option<&str>, cargo: Option<&str>) -> Detected {
    match (
        composer.is_some_and(requires_laravel),
        cargo.is_some_and(uses_laravel_rust),
    ) {
        (true, false) => Detected::Kind(SiteKind::Php),
        (false, true) => Detected::Kind(SiteKind::Rust),
        (true, true) => Detected::Both,
        (false, false) => Detected::Neither,
    }
}

fn requires_laravel(composer: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(composer)
        .is_ok_and(|composer| composer["require"]["laravel/framework"].is_string())
}

/// Whether a `Cargo.toml` depends on `laravel-rust`, by that name or renamed with `package`.
fn uses_laravel_rust(cargo: &str) -> bool {
    cargo
        .lines()
        .map(|line| line.split('#').next().unwrap_or_default().replace([' ', '\t'], ""))
        .any(|line| {
            line.starts_with("laravel-rust=")
                || line.starts_with("laravel-rust.")
                || line.ends_with("dependencies.laravel-rust]")
                || line.contains("package=\"laravel-rust\"")
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMPOSER: &str = r#"{"require":{"php":"^8.3","laravel/framework":"^13.0"}}"#;
    const CARGO: &str = "[dependencies]\nlaravel-rust = { version = \"=0.3.0\" }\n";

    #[test]
    fn a_laravel_app_is_known_by_its_package_file() {
        assert_eq!(from_files(Some(COMPOSER), None), Detected::Kind(SiteKind::Php));
        assert_eq!(from_files(None, Some(CARGO)), Detected::Kind(SiteKind::Rust));
        // Another language's package file beside it changes nothing.
        assert_eq!(
            from_files(Some(COMPOSER), Some("[dependencies]\nserde = \"1\"\n")),
            Detected::Kind(SiteKind::Php)
        );
    }

    #[test]
    fn both_or_neither_leaves_it_to_the_person() {
        assert_eq!(from_files(Some(COMPOSER), Some(CARGO)), Detected::Both);
        assert_eq!(from_files(None, None), Detected::Neither);
        assert_eq!(
            from_files(
                Some(r#"{"require-dev":{"laravel/framework":"^13.0"}}"#),
                Some("# laravel-rust = \"1\"\nlaravel-rust-macros = \"1\"\n")
            ),
            Detected::Neither
        );
        assert_eq!(from_files(Some("not json"), None), Detected::Neither);
        assert!(
            Detected::Neither
                .question("main")
                .unwrap()
                .contains("at the top of main")
        );
    }

    #[test]
    fn laravel_rust_is_found_however_it_is_written() {
        for cargo in [
            "laravel-rust=\"0.3\"",
            "laravel-rust.workspace = true",
            "[dependencies.laravel-rust]\nversion = \"0.3\"",
            "laravel = { package = \"laravel-rust\", version = \"0.3\" }",
        ] {
            assert!(uses_laravel_rust(cargo), "{cargo}");
        }
    }
}
