//! What changing a Site's main Domain means for its `.env`: `APP_URL` moves from the old main
//! Domain to the new one, and any other line that still names the old one is pointed out, never
//! changed, since only the person knows what it is for.

use crate::support::site_environment;

/// `APP_URL` as the Site reads it, without a trailing slash, or `None` when the `.env` has none
/// or can't be read.
pub fn app_url(contents: &str) -> Option<String> {
    site_environment::parse(contents)
        .ok()?
        .into_iter()
        .rev()
        .find(|(key, _)| key == "APP_URL")
        .map(|(_, value)| value.trim_end_matches('/').to_owned())
}

/// How many lines other than `APP_URL` name `domain` itself, not a longer domain that ends with
/// it. Only counted, so a line's value (maybe a secret) is never shown.
pub fn other_lines_naming(contents: &str, domain: &str) -> usize {
    contents
        .lines()
        .filter(|line| !line.trim_start().starts_with("APP_URL"))
        .filter(|line| names(line, domain))
        .count()
}

fn names(line: &str, domain: &str) -> bool {
    let in_domain = |character: char| character.is_ascii_alphanumeric() || character == '-' || character == '.';
    line.match_indices(domain).any(|(at, _)| {
        let before = line[..at].chars().next_back();
        let rest = &line[at + domain.len()..];
        // A dot only continues the domain when more of it follows, as in example.com.au.
        let continues = match rest.strip_prefix('.') {
            Some(after_dot) => after_dot.starts_with(|character: char| character.is_ascii_alphanumeric()),
            None => rest.starts_with(|character: char| character.is_ascii_alphanumeric() || character == '-'),
        };
        !before.is_some_and(in_domain) && !continues
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_app_url_without_its_trailing_slash() {
        assert_eq!(
            app_url("APP_NAME=demo\nAPP_URL=\"https://old.example.com/\"\n").as_deref(),
            Some("https://old.example.com")
        );
        assert_eq!(app_url("APP_NAME=demo\n"), None);
    }

    #[test]
    fn counts_other_lines_that_name_the_domain_itself() {
        let env = "APP_URL=https://old.example.com\n\
                   SESSION_DOMAIN=old.example.com\n\
                   SANCTUM_STATEFUL_DOMAINS=api.old.example.com\n\
                   CORS=https://old.example.com.au\n\
                   OTHER=https://old.example.com/path\n";
        assert_eq!(other_lines_naming(env, "old.example.com"), 2);
    }
}
