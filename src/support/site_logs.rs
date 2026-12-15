//! Reads the journal entries `cwh3-site-logs` prints into log entries for the Logs page.

use laravel::time::Timestamp;
use serde::Serialize;
use serde_json::Value;

/// How many journal lines the Logs page reads first.
pub const FIRST_LINES: u32 = 1000;

/// The most journal lines the Logs page reads, after "Show earlier entries".
pub const MAX_LINES: u32 = 16000;

/// The most characters of a message shown before the entry is opened.
const SUMMARY_CHARS: usize = 300;

const LEVELS: [(&str, &str); 5] = [
    ("ERROR", "error"),
    ("WARN", "warning"),
    ("INFO", "info"),
    ("DEBUG", "debug"),
    ("TRACE", "trace"),
];

#[derive(Debug, PartialEq, Serialize)]
pub struct Entry {
    /// When the journal received it, in UTC.
    pub time: Option<String>,
    pub level: Option<&'static str>,
    /// Who wrote it, when it wasn't the app's web process: `systemd` or `worker`.
    pub source: Option<&'static str>,
    pub summary: String,
    pub text: String,
    #[serde(skip)]
    pid: Option<String>,
}

impl Entry {
    /// An entry that didn't come from the journal, such as a request in a Site's access log.
    pub fn new(time: Option<String>, level: Option<&'static str>, summary: String, text: String) -> Self {
        Self {
            time,
            level,
            source: None,
            summary,
            text,
            pid: None,
        }
    }
}

/// The entries in `cwh3-site-logs` output, newest first, with the lines a
/// message carried on to (a panic's backtrace, say) joined to it.
pub fn entries(output: &str) -> Vec<Entry> {
    let mut entries: Vec<Entry> = Vec::new();

    for line in output.lines() {
        let Ok(record) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let Some(message) = message(&record) else {
            continue;
        };
        let message = strip_ansi(&message);
        let pid = field(&record, "_PID");
        let source = source(&record);
        let parsed = parse(&message);

        if parsed.is_none()
            && source != Some("systemd")
            && let Some(previous) = entries.last_mut()
            && previous.pid.is_some()
            && previous.pid == pid
            && previous.source == source
        {
            previous.text.push('\n');
            previous.text.push_str(&message);
            continue;
        }

        let (level, summary) = match parsed {
            Some((level, summary)) => (Some(level), summary),
            None => (priority_level(&record, &message), message.trim().to_owned()),
        };
        entries.push(Entry {
            time: time(&record),
            level,
            source,
            summary: summarize(&summary),
            text: message,
            pid,
        });
    }

    entries.reverse();
    entries
}

/// How many journal entries there are in `cwh3-site-logs` output.
pub fn count(output: &str) -> usize {
    output.lines().filter(|line| line.starts_with('{')).count()
}

fn field(record: &Value, name: &str) -> Option<String> {
    record.get(name)?.as_str().map(str::to_owned)
}

/// The journal gives a message that isn't UTF-8 as an array of bytes.
fn message(record: &Value) -> Option<String> {
    match record.get("MESSAGE")? {
        Value::String(text) => Some(text.clone()),
        Value::Array(bytes) => {
            let bytes: Vec<u8> = bytes
                .iter()
                .filter_map(|byte| byte.as_u64().and_then(|byte| u8::try_from(byte).ok()))
                .collect();
            Some(String::from_utf8_lossy(&bytes).into_owned())
        }
        _ => None,
    }
}

fn source(record: &Value) -> Option<&'static str> {
    if field(record, "SYSLOG_IDENTIFIER").as_deref() == Some("systemd") {
        Some("systemd")
    } else if field(record, "_SYSTEMD_UNIT").is_some_and(|unit| unit.ends_with("-worker.service")) {
        Some("worker")
    } else if field(record, "_SYSTEMD_UNIT").is_some_and(|unit| unit.ends_with("-schedule.service")) {
        Some("scheduler")
    } else {
        None
    }
}

fn time(record: &Value) -> Option<String> {
    let microseconds: i64 = field(record, "__REALTIME_TIMESTAMP")?.parse().ok()?;

    Timestamp::from_microsecond(microseconds)
        .ok()
        .map(|time| time.to_string())
}

/// The level and message of a line Laravel wrote, in the text or the JSON format.
fn parse(message: &str) -> Option<(&'static str, String)> {
    if message.starts_with('{')
        && let Ok(Value::Object(json)) = serde_json::from_str::<Value>(message)
    {
        let level = json.get("level")?.as_str()?.to_ascii_uppercase();
        let level = LEVELS
            .iter()
            .find(|(name, _)| level.starts_with(name))
            .map(|(_, level)| *level)?;
        let text = json.get("message").and_then(Value::as_str).unwrap_or_default();
        return Some((level, text.to_owned()));
    }

    let mut rest = message.trim_start();
    // The text format starts with the time, such as 2026-12-13T17:00:00.123456Z.
    if let Some((first, after)) = rest.split_once(char::is_whitespace)
        && first.len() >= 20
        && first.as_bytes()[0].is_ascii_digit()
        && first.ends_with('Z')
    {
        rest = after.trim_start();
    }
    let (word, after) = rest.split_once(' ').unwrap_or((rest, ""));
    LEVELS
        .iter()
        .find(|(name, _)| *name == word)
        .map(|(_, level)| (*level, after.trim_start().to_owned()))
}

/// A line with no level of its own: a panic is an error, otherwise the journal's priority says.
fn priority_level(record: &Value, message: &str) -> Option<&'static str> {
    if message.contains("panicked at") {
        return Some("error");
    }

    match field(record, "PRIORITY")?.parse::<u8>().ok()? {
        0..=3 => Some("error"),
        4 => Some("warning"),
        5 | 6 => Some("info"),
        _ => Some("debug"),
    }
}

fn summarize(message: &str) -> String {
    let first = message.lines().next().unwrap_or_default().trim();
    if first.chars().count() <= SUMMARY_CHARS {
        return first.to_owned();
    }

    let mut summary: String = first.chars().take(SUMMARY_CHARS).collect();
    summary.push('…');
    summary
}

/// Removes terminal colours, in case a Site writes them anyway.
fn strip_ansi(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(char) = chars.next() {
        if char == '\u{1b}' && chars.peek() == Some(&'[') {
            chars.next();
            for next in chars.by_ref() {
                if next.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            plain.push(char);
        }
    }
    plain
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(message: &str, pid: &str, extra: &str) -> String {
        format!(
            r#"{{"__REALTIME_TIMESTAMP":"1797181200000000","MESSAGE":{},"PRIORITY":"6","_PID":"{pid}"{extra}}}"#,
            serde_json::to_string(message).unwrap()
        )
    }

    #[test]
    fn reads_the_text_format_newest_first() {
        let output = [
            line(
                "2026-12-13T17:00:00.000001Z  INFO app::orders: Order shipped order.id=42",
                "7",
                "",
            ),
            line(
                "2026-12-13T17:00:01.000001Z  WARN app::mail: The welcome email bounced",
                "7",
                "",
            ),
        ]
        .join("\n");

        let entries = entries(&output);

        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].level, Some("warning"));
        assert_eq!(entries[0].summary, "app::mail: The welcome email bounced");
        assert_eq!(entries[1].level, Some("info"));
        assert_eq!(entries[1].time.as_deref(), Some("2026-12-13T17:00:00Z"));
    }

    #[test]
    fn reads_the_json_format() {
        let output = line(
            r#"{"time":"x","level":"error","message":"Payment failed","target":"app"}"#,
            "7",
            "",
        );

        let entries = entries(&output);

        assert_eq!(entries[0].level, Some("error"));
        assert_eq!(entries[0].summary, "Payment failed");
    }

    #[test]
    fn joins_a_panics_backtrace_to_the_panic() {
        let output = [
            line("thread 'main' panicked at src/main.rs:4:5:", "9", ""),
            line("index out of bounds", "9", ""),
            line("note: run with `RUST_BACKTRACE=1`", "9", ""),
            line(
                "Main process exited, code=exited, status=101/n/a",
                "1",
                r#","SYSLOG_IDENTIFIER":"systemd","PRIORITY":"4""#,
            ),
        ]
        .join("\n");

        let entries = entries(&output);

        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].source, Some("systemd"));
        assert_eq!(entries[0].level, Some("warning"));
        assert_eq!(entries[1].level, Some("error"));
        assert_eq!(
            entries[1].text,
            "thread 'main' panicked at src/main.rs:4:5:\nindex out of bounds\nnote: run with `RUST_BACKTRACE=1`"
        );
    }

    #[test]
    fn reads_messages_that_arent_utf8_and_strips_colours() {
        let output = format!(
            "{}\n{}",
            r#"{"MESSAGE":[104,105,255],"_PID":"3"}"#,
            line("\u{1b}[31mERROR\u{1b}[0m app: red", "4", "")
        );

        let entries = entries(&output);

        assert_eq!(entries[0].level, Some("error"));
        assert_eq!(entries[0].summary, "app: red");
        assert_eq!(entries[1].text, "hi\u{fffd}");
    }

    #[test]
    fn shortens_long_summaries_but_keeps_the_whole_text() {
        let long = format!("ERROR {}", "x".repeat(400));

        let entries = entries(&line(&long, "5", ""));

        assert_eq!(entries[0].summary.chars().count(), SUMMARY_CHARS + 1);
        assert_eq!(entries[0].text, long);
    }
}
