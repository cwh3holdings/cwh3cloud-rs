//! Reads a PHP Site's log files, which `cwh3-site-logs` lists and hands over from
//! `shared/storage/logs`: Laravel's own (`laravel-2026-12-22.log`) and PHP's (`php-fpm.log`).

use laravel::prelude::*;
use laravel::process::Process;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::models::Site;
use crate::support::site_logs::{self, Entry};

const SCRIPT: &str = "/opt/cwh3/bin/cwh3-site-logs";

/// The most bytes read from the end of a log file, as `cwh3-site-logs` allows.
pub const MAX_BYTES: u64 = 4_194_304;

/// How many bytes from the end of a log file are read first.
pub const FIRST_BYTES: u64 = 262_144;

/// Laravel's levels and the journal's, most serious first.
const LEVELS: [&str; 9] = [
    "emergency",
    "alert",
    "critical",
    "error",
    "warning",
    "notice",
    "info",
    "debug",
    "trace",
];

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LogFile {
    pub name: String,
    pub size: u64,
    pub modified_at: Option<Timestamp>,
}

/// The Site's log files, the one written to last first, or `None` when the Shared Server couldn't
/// list them.
pub async fn list(site: &Site) -> laravel::Result<Option<Vec<LogFile>>> {
    let result = Process::new(["sudo", "-n", SCRIPT, &site.name, "files"])
        .timeout(30.seconds())
        .run()
        .await?;

    Ok(result.successful().then(|| files(&result.output())))
}

/// The entries in the last `bytes` bytes of one of the Site's log files, newest first, or `None`
/// when the Shared Server couldn't read it.
pub async fn read(site: &Site, file: &LogFile, bytes: u64) -> laravel::Result<Option<Vec<Entry>>> {
    let result = Process::new(["sudo", "-n", SCRIPT, &site.name, "file", &file.name, &bytes.to_string()])
        .timeout(30.seconds())
        .run()
        .await?;

    Ok(result
        .successful()
        .then(|| entries(&result.output(), file.size <= bytes)))
}

/// The lines `cwh3-site-logs NAME files` prints: size, time and name, split by tabs.
fn files(output: &str) -> Vec<LogFile> {
    output
        .lines()
        .filter_map(|line| {
            let mut fields = line.splitn(3, '\t');
            let size = fields.next()?.parse().ok()?;
            let modified: i64 = fields.next()?.parse().ok()?;
            Some(LogFile {
                name: fields.next()?.to_owned(),
                size,
                modified_at: Timestamp::from_second(modified).ok(),
            })
        })
        .collect()
}

/// The entries in a log file's text, newest first. An entry starts at a line with a `[time]` in
/// front, and everything up to the next one, such as a stack trace, belongs to it. When the text is
/// only the end of the file, what comes before its first entry is left out: the rest of that entry
/// is further up the file.
pub fn entries(text: &str, is_whole_file: bool) -> Vec<Entry> {
    let mut entries: Vec<Entry> = Vec::new();

    for line in text.lines() {
        if let Some((time, level, message)) = start(line) {
            entries.push(Entry::new(
                time.map(|time| time.to_string()),
                level,
                site_logs::summarize(message),
                line.to_owned(),
            ));
        } else if let Some(entry) = entries.last_mut() {
            entry.text.push('\n');
            entry.text.push_str(line);
        } else if is_whole_file && !line.trim().is_empty() {
            entries.push(Entry::new(None, None, site_logs::summarize(line), line.to_owned()));
        }
    }

    for entry in &mut entries {
        entry.text.truncate(entry.text.trim_end().len());
    }
    entries.reverse();
    entries
}

/// Whether an entry of this level is at least as serious as `least`. One whose level isn't known
/// always counts, so nothing unexpected is hidden.
pub fn is_at_least(level: Option<&str>, least: &str) -> bool {
    let rank = |level: &str| LEVELS.iter().position(|known| *known == level);

    match (level.and_then(rank), rank(least)) {
        (Some(level), Some(least)) => level <= least,
        _ => true,
    }
}

/// The time, level and message of a line that starts an entry, as Laravel writes them
/// (`[2026-12-22 19:51:04] production.ERROR: Payment failed {"order":42}`) or PHP does
/// (`[22-Dec-2026 19:51:04 UTC] PHP Fatal error:  Allowed memory size …`).
fn start(line: &str) -> Option<(Option<Timestamp>, Option<&'static str>, &str)> {
    let (stamp, rest) = line.strip_prefix('[')?.split_once("] ")?;

    if is_laravel_stamp(stamp) {
        let (channel, message) = rest.split_once(':')?;
        let (environment, level) = channel.rsplit_once('.')?;
        if environment.is_empty() || environment.contains(' ') {
            return None;
        }
        let level = level.to_ascii_lowercase();
        let level = LEVELS.into_iter().find(|known| *known == level)?;
        // The context after the message, such as an exception with its stack trace, starts here.
        let message = message.split_once(" {\"").map_or(message, |(message, _)| message);
        return Some((laravel_time(stamp), Some(level), message.trim()));
    }

    let time = php_time(stamp)?;
    Some((time, php_level(rest), rest.trim()))
}

fn is_laravel_stamp(stamp: &str) -> bool {
    let pattern = b"0000-00-00 00:00:00";
    stamp.len() >= pattern.len()
        && stamp.bytes().zip(pattern).all(|(byte, expected)| match expected {
            b'0' => byte.is_ascii_digit(),
            b' ' => byte == b' ' || byte == b'T',
            _ => byte == *expected,
        })
}

/// A time without a zone is in the Site's own, which is UTC unless its app says otherwise.
fn laravel_time(stamp: &str) -> Option<Timestamp> {
    stamp.parse().ok().or_else(|| format!("{stamp}Z").parse().ok())
}

/// PHP's `22-Dec-2026 19:51:04 UTC`: `None` when it isn't one, `Some(None)` when its zone isn't UTC.
fn php_time(stamp: &str) -> Option<Option<Timestamp>> {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let mut parts = stamp.splitn(3, ' ');
    let mut date = parts.next()?.split('-');
    let (day, month, year) = (date.next()?, date.next()?, date.next()?);
    let month = MONTHS.iter().position(|name| *name == month)? + 1;
    let time = parts.next()?;

    Some(match parts.next() {
        None | Some("UTC") => format!("{year}-{month:02}-{day}T{time}Z").parse().ok(),
        Some(_) => None,
    })
}

fn php_level(message: &str) -> Option<&'static str> {
    let kind = message.strip_prefix("PHP ")?.trim_start();
    Some(
        if ["Fatal error", "Parse error", "Recoverable fatal error"]
            .iter()
            .any(|fatal| kind.starts_with(fatal))
        {
            "critical"
        } else if ["Warning", "Deprecated", "Notice"]
            .iter()
            .any(|mild| kind.starts_with(mild))
        {
            "warning"
        } else {
            "error"
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const LARAVEL: &str = r#"#12 {main}
"}
[2026-12-22 19:51:04] production.ERROR: Payment failed {"order":42} 
[2026-12-22 19:51:05] production.WARNING: Slow query  
[2026-12-22T19:51:06.123456+02:00] local.CRITICAL: Boom happened {"exception":"[object] (RuntimeException(code: 0): Boom at x.php:2)
[stacktrace]
#0 /home/demo/vendor/laravel/framework/x.php(36): {closure}()
"}
"#;

    #[test]
    fn a_stack_trace_belongs_to_its_entry() {
        let entries = entries(LARAVEL, false);

        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].level, Some("critical"));
        assert_eq!(entries[0].summary, "Boom happened");
        assert!(entries[0].text.ends_with("{closure}()\n\"}"));
        assert_eq!(entries[0].time.as_deref(), Some("2026-12-22T17:51:06.123456Z"));
        assert_eq!(entries[1].level, Some("warning"));
        assert_eq!(entries[1].summary, "Slow query");
        assert_eq!(entries[2].summary, "Payment failed");
        assert_eq!(entries[2].time.as_deref(), Some("2026-12-22T19:51:04Z"));
        assert!(entries[2].text.contains("\"order\":42"));
    }

    #[test]
    fn a_whole_file_keeps_what_comes_before_its_first_entry() {
        let entries = entries(LARAVEL, true);

        assert_eq!(entries.len(), 4);
        assert_eq!(entries[3].summary, "#12 {main}");
        assert_eq!(entries[3].level, None);
        assert_eq!(entries[3].text, "#12 {main}\n\"}");
    }

    #[test]
    fn reads_phps_own_errors() {
        let entries = entries(
            "[22-Dec-2026 19:51:04 UTC] PHP Fatal error:  Allowed memory size exhausted in x.php on line 2\n\
             [22-Dec-2026 19:52:04 America/New_York] PHP Warning:  Undefined variable $a\n\
             [23-Dec-2026 01:02:03] Something else\n",
            true,
        );

        assert_eq!(entries[2].level, Some("critical"));
        assert_eq!(entries[2].time.as_deref(), Some("2026-12-22T19:51:04Z"));
        assert_eq!(
            entries[2].summary,
            "PHP Fatal error:  Allowed memory size exhausted in x.php on line 2"
        );
        assert_eq!(entries[1].level, Some("warning"));
        assert_eq!(entries[1].time, None);
        assert_eq!(entries[0].level, None);
        assert_eq!(entries[0].time.as_deref(), Some("2026-12-23T01:02:03Z"));
    }

    #[test]
    fn a_line_in_brackets_that_isnt_a_time_starts_nothing() {
        for line in [
            "[stacktrace]",
            "[object] (RuntimeException)",
            "[previous exception] [object] x: y",
            "[]",
        ] {
            assert_eq!(start(line), None, "{line}");
        }
    }

    #[test]
    fn reads_the_list_of_files() {
        let files = files("15707\t1797969064\tlaravel-2026-12-22.log\nx\ty\tz\n285\t1797969000\tphp-fpm.log\n");

        assert_eq!(files.len(), 2);
        assert_eq!(files[0].name, "laravel-2026-12-22.log");
        assert_eq!(files[0].size, 15707);
        assert_eq!(
            files[0].modified_at.map(|time| time.to_string()).as_deref(),
            Some("2026-12-22T19:51:04Z")
        );
    }

    #[test]
    fn levels_are_ranked_and_an_unknown_one_always_counts() {
        assert!(is_at_least(Some("critical"), "error"));
        assert!(is_at_least(Some("warning"), "warning"));
        assert!(!is_at_least(Some("notice"), "warning"));
        assert!(is_at_least(None, "error"));
    }
}
