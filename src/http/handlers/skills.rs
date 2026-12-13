//! CWH3 Cloud's Claude skills, public so that a Claude session in a Site's repo can install them
//! from a URL. The files are built into the binary, so the pages always match the live Build.

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde::Deserialize;
use serde_json::json;

/// The skills made for CWH3 Cloud: each name and its `SKILL.md`.
pub const SKILLS: &[(&str, &str)] = &[(
    "cwh3-cloud-rust-site-setup",
    include_str!("../../../templates/skills/cwh3-cloud-rust-site-setup/SKILL.md"),
)];

#[derive(Deserialize)]
pub struct SkillParams {
    skill: String,
}

fn base_url() -> String {
    laravel::config().app.url.trim_end_matches('/').to_owned()
}

fn skill_url(name: &str) -> String {
    format!("{}/skills/{name}/SKILL.md", base_url())
}

/// Reads the one-line `description` from a `SKILL.md`'s frontmatter.
pub fn description(contents: &str) -> String {
    let Some(frontmatter) = contents.strip_prefix("---\n").and_then(|rest| rest.split_once("\n---")) else {
        return String::new();
    };

    frontmatter
        .0
        .lines()
        .find_map(|line| line.strip_prefix("description:"))
        .map(|value| value.trim().trim_matches('"').to_owned())
        .unwrap_or_default()
}

pub async fn index() -> Page {
    let skills: Vec<_> = SKILLS
        .iter()
        .map(|(name, contents)| json!({ "name": name, "description": description(contents), "url": skill_url(name) }))
        .collect();

    inertia::render(
        "Skills",
        props! {
            skills,
            install_url => format!("{}/skills/install.sh", base_url()),
        },
    )
}

pub async fn show(Params(params): Params<SkillParams>) -> laravel::Result<Response> {
    let Some((_, contents)) = SKILLS.iter().find(|(name, _)| *name == params.skill) else {
        return Err(laravel::abort(404));
    };

    Ok((*contents)
        .to_owned()
        .with_header("content-type", "text/markdown; charset=utf-8")
        .with_header("x-robots-tag", "noindex"))
}

/// A shell script that installs every skill into the current repo's `.claude/skills`, or into
/// `~/.claude/skills` when run with `--user`.
pub async fn install() -> Response {
    let mut lines = vec![
        "#!/bin/sh".to_owned(),
        format!("# Installs CWH3 Cloud's Claude skills. See {}/skills", base_url()),
        "set -eu".to_owned(),
        "dir=.claude/skills".to_owned(),
        r#"if [ "${1:-}" = "--user" ]; then dir="$HOME/.claude/skills"; fi"#.to_owned(),
    ];

    for (name, _) in SKILLS {
        lines.push(format!(r#"mkdir -p "$dir/{name}""#));
        lines.push(format!(r#"curl -fsSL '{}' -o "$dir/{name}/SKILL.md""#, skill_url(name)));
        lines.push(format!(r#"echo "Installed {name} in $dir""#));
    }

    format!("{}\n", lines.join("\n"))
        .with_header("content-type", "text/plain; charset=utf-8")
        .with_header("x-robots-tag", "noindex")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_skill_has_a_description_and_a_safe_name() {
        for (name, contents) in SKILLS {
            assert!(!description(contents).is_empty(), "{name} has no description");
            assert!(
                name.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            );
            assert!(contents.contains(&format!("name: {name}\n")));
        }
    }

    #[test]
    fn reads_the_description_from_the_frontmatter() {
        assert_eq!(
            description("---\nname: a\ndescription: Does a thing.\n---\n# A"),
            "Does a thing."
        );
        assert_eq!(description("# No frontmatter"), "");
    }
}
