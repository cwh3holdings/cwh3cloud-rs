//! A Site's .env as its Environment page edits it: checking that it parses the way the Site will
//! read it, and spotting changes to the settings the Console wrote itself. The file only ever
//! lives on the server; `cwh3-site-env` reads and writes it.

use sha2::{Digest, Sha256};

/// The settings `cwh3-site-create` writes, with why changing one by hand needs care.
pub const MANAGED_KEYS: [(&str, &str); 11] = [
    (
        "APP_KEY",
        "Encrypts the Site's sessions and data. A new key signs everyone out and makes anything already encrypted unreadable.",
    ),
    (
        "DB_CONNECTION",
        "Set when the Site was created. The Site's database only accepts these settings.",
    ),
    (
        "DATABASE_URL",
        "Set when the Site was created. The Site's database only accepts these settings.",
    ),
    // A PHP Site's.
    (
        "DB_HOST",
        "Set when the Site was created. The Site's database only accepts these settings.",
    ),
    (
        "DB_PORT",
        "Set when the Site was created. The Site's database only accepts these settings.",
    ),
    (
        "DB_DATABASE",
        "Set when the Site was created. The Site's database only accepts these settings.",
    ),
    (
        "DB_USERNAME",
        "Set when the Site was created. The Site's database only accepts these settings.",
    ),
    (
        "DB_PASSWORD",
        "Set when the Site was created. The Site's database only accepts these settings.",
    ),
    (
        "CONSOLE_NAME",
        "Marks what this Console made in AWS as its own. Change it on the Console name page, which moves those labels too.",
    ),
    (
        "SERVER_HOST",
        "The Shared Server sends the Site's Domain to this address. Anything else and the Site stops answering.",
    ),
    (
        "SERVER_PORT",
        "The Shared Server sends the Site's Domain to this port. Anything else and the Site stops answering.",
    ),
];

/// Reads and saves a Site's .env, or the Console's own when the Site is `console`.
pub const SCRIPT: &str = "/opt/cwh3/bin/cwh3-site-env";

/// `cwh3-site-env` exits with this when the .env changed after the Console read it.
pub const CHANGED_SINCE_READ: i32 = 75;

/// The largest .env `cwh3-site-env` accepts.
pub const MAX_BYTES: usize = 65_536;

/// The settings in a .env, in order, the way the Site reads them.
pub fn parse(contents: &str) -> Result<Vec<(String, String)>, String> {
    // dotenvy skips a byte order mark only when it loads a file, not when it iterates.
    let contents = contents.strip_prefix('\u{feff}').unwrap_or(contents);
    dotenvy::from_read_iter(contents.as_bytes())
        .collect::<Result<_, _>>()
        .map_err(|error| match error {
            // Names the line by number, never by its text, which may hold a secret.
            dotenvy::Error::LineParse(text, _) => match contents.find(&text) {
                Some(at) => format!("line {} is invalid.", contents[..at].matches('\n').count() + 1),
                None => "a line is invalid.".to_owned(),
            },
            error => error.to_string(),
        })
}

/// Why a .env can't be saved, or `None` when it can.
pub fn problem_with(contents: &str) -> Option<String> {
    if contents.len() > MAX_BYTES {
        return Some(format!("The .env can be at most {} KB.", MAX_BYTES / 1024));
    }
    if contents.contains('\0') {
        return Some("The .env must be plain text.".to_owned());
    }
    parse(contents)
        .err()
        .map(|problem| format!("The Site couldn't read this: {problem}"))
}

/// The Console's settings that the change adds, removes or alters.
pub fn changed_managed_keys(before: &str, after: &str) -> Vec<&'static str> {
    let (Ok(old), Ok(new)) = (parse(before), parse(after)) else {
        return Vec::new();
    };
    let value = |settings: &[(String, String)], key: &str| {
        settings
            .iter()
            .rev()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.clone())
    };
    MANAGED_KEYS
        .iter()
        .map(|(key, _)| *key)
        .filter(|key| value(&old, key) != value(&new, key))
        .collect()
}

/// Why changing a setting the Console wrote needs care, or `None` for any other setting.
pub fn managed_reason(key: &str) -> Option<&'static str> {
    MANAGED_KEYS
        .iter()
        .find(|(name, _)| *name == key)
        .map(|(_, reason)| *reason)
}

/// Line endings the way the server keeps them, whatever the browser sent.
pub fn normalize(contents: &str) -> String {
    let mut contents = contents.replace("\r\n", "\n").replace('\r', "\n");
    if !contents.is_empty() && !contents.ends_with('\n') {
        contents.push('\n');
    }
    contents
}

/// `contents` with `key` set to `value`: the last line that sets `key` is replaced, and any
/// earlier ones removed, or the line is added at the end. `value` is written as it is, so it must
/// not need quoting.
pub fn set_value(contents: &str, key: &str, value: &str) -> String {
    let sets_key = |line: &str| {
        let line = line.trim_start();
        let line = line.strip_prefix("export ").map_or(line, str::trim_start);
        line.strip_prefix(key)
            .is_some_and(|rest| rest.trim_start().starts_with('='))
    };
    let lines: Vec<&str> = contents.lines().collect();
    let last = lines.iter().rposition(|line| sets_key(line));
    let mut result = String::new();
    for (index, line) in lines.iter().enumerate() {
        if Some(index) == last {
            result.push_str(&format!("{key}={value}\n"));
        } else if !sets_key(line) {
            result.push_str(line);
            result.push('\n');
        }
    }
    if last.is_none() {
        result.push_str(&format!("{key}={value}\n"));
    }
    result
}

pub fn sha256(contents: &str) -> String {
    Sha256::digest(contents.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sets_a_value_in_place_or_at_the_end() {
        let contents = "APP_NAME=Console\nGITHUB_APP_CLIENT_ID=\n# note\nGITHUB_APP_CLIENT_ID=old\nAPP_URL=https://console.example.com\n";
        assert_eq!(
            set_value(contents, "GITHUB_APP_CLIENT_ID", "Iv1.new"),
            "APP_NAME=Console\n# note\nGITHUB_APP_CLIENT_ID=Iv1.new\nAPP_URL=https://console.example.com\n"
        );
        assert_eq!(
            set_value("APP_NAME=Console", "GITHUB_WEBHOOK_SECRET", "abc"),
            "APP_NAME=Console\nGITHUB_WEBHOOK_SECRET=abc\n"
        );
        assert_eq!(
            set_value("GITHUB_APP_CLIENT_ID_OLD=x\n", "GITHUB_APP_CLIENT_ID", "y"),
            "GITHUB_APP_CLIENT_ID_OLD=x\nGITHUB_APP_CLIENT_ID=y\n"
        );
    }

    #[test]
    fn reads_settings_the_way_the_site_does() {
        let settings = parse("APP_NAME=demo\n# a comment\nGREETING=\"hello world\"\n").unwrap();
        assert_eq!(
            settings,
            [
                ("APP_NAME".to_owned(), "demo".to_owned()),
                ("GREETING".to_owned(), "hello world".to_owned())
            ]
        );
        assert_eq!(
            problem_with("APP_NAME=demo\nNOT A SETTING\n").as_deref(),
            Some("The Site couldn't read this: line 2 is invalid.")
        );
        assert_eq!(problem_with("A=\0\n").as_deref(), Some("The .env must be plain text."));
        assert!(problem_with(&"A=b\n".repeat(20_000)).is_some());
    }

    #[test]
    fn spots_changes_to_the_consoles_own_settings() {
        let before = "APP_KEY=one\nSERVER_PORT=8101\nMAIL_MAILER=log\n";
        assert_eq!(
            changed_managed_keys(before, "APP_KEY=two\nSERVER_PORT=8101\n"),
            ["APP_KEY"]
        );
        assert_eq!(
            changed_managed_keys(before, "APP_KEY=one\nMAIL_MAILER=smtp\n"),
            ["SERVER_PORT"]
        );
        assert!(changed_managed_keys(before, before).is_empty());
        // A PHP Site's database settings.
        assert_eq!(
            changed_managed_keys("DB_HOST=/var/run/postgresql\nDB_PASSWORD=\n", "DB_HOST=127.0.0.1\n"),
            ["DB_HOST", "DB_PASSWORD"]
        );
    }

    #[test]
    fn keeps_line_endings_the_servers_way() {
        assert_eq!(normalize("A=1\r\nB=2"), "A=1\nB=2\n");
        assert_eq!(normalize(""), "");
        assert_eq!(
            sha256(""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }
}
