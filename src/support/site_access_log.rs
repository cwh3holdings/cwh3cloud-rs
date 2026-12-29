//! Reads the end of a Site's Caddy access log, which Caddy writes as one JSON object per request to
//! `/var/log/caddy/<site>.log` (`cwh3-site-inspect NAME access-log BYTES` prints it). The MCP server
//! counts each Domain's responses by status class and finds the failing and the slowest paths, and
//! the Logs page shows each request as an entry.

use std::collections::{BTreeMap, HashMap};

use laravel::time::Timestamp;
use serde::Serialize;
use serde_json::Value;

use crate::support::site_logs::{Entry, RequestTarget};

/// The most bytes read from the end of the log, as `cwh3-site-inspect` allows.
pub const MAX_BYTES: u64 = 4_194_304;

/// How many bytes from the end of the log the Logs page reads first.
pub const FIRST_BYTES: u64 = 262_144;

/// What `cwh3-site-inspect NAME access-log BYTES` printed: the whole log's size, when it last
/// changed, and its last bytes.
#[derive(Debug, PartialEq)]
pub struct AccessLog {
    pub size: u64,
    pub modified_at: Option<Timestamp>,
    pub text: String,
}

/// One request Caddy answered.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub time: Timestamp,
    pub method: String,
    pub host: String,
    pub path: String,
    pub status: u16,
    pub milliseconds: u64,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Summary {
    pub requests: usize,
    pub oldest_read: Option<Timestamp>,
    pub domains: Vec<DomainCounts>,
    pub slowest: Vec<SlowPath>,
    pub errors: Vec<FailingPath>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct DomainCounts {
    pub domain: String,
    pub requests: u64,
    pub status_2xx: u64,
    pub status_3xx: u64,
    pub status_4xx: u64,
    pub status_5xx: u64,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct SlowPath {
    pub method: String,
    pub domain: String,
    pub path: String,
    pub requests: u64,
    pub slowest_ms: u64,
    pub average_ms: u64,
    pub statuses: BTreeMap<u16, u64>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct FailingPath {
    pub status: u16,
    pub method: String,
    pub domain: String,
    pub path: String,
    pub requests: u64,
    pub last_at: Timestamp,
}

/// The script's output, or `None` when it doesn't start with the size line.
pub fn parse(output: &str) -> Option<AccessLog> {
    let (first, text) = output.split_once('\n').unwrap_or((output, ""));
    let (size, modified) = first.trim().split_once(' ')?;
    let size = size.strip_prefix("size=")?.parse().ok()?;
    let modified: i64 = modified.strip_prefix("modified=")?.parse().ok()?;

    Some(AccessLog {
        size,
        modified_at: (modified > 0).then(|| Timestamp::from_second(modified).ok()).flatten(),
        text: text.to_owned(),
    })
}

/// Every request in the text, oldest first. When the text is only the end of the file, its cut
/// first line doesn't read as a request and is left out.
pub fn requests(text: &str) -> Vec<Request> {
    text.lines().filter_map(request).collect()
}

/// The requests as Logs page entries, newest first. 5xx responses are errors and 4xx warnings, so
/// the page's level filter picks out failed requests.
pub fn entries(text: &str) -> Vec<Entry> {
    let mut entries: Vec<Entry> = text
        .lines()
        .filter_map(|line| {
            let request = request(line)?;
            let pretty = serde_json::from_str::<Value>(line.trim())
                .ok()
                .and_then(|value| serde_json::to_string_pretty(&value).ok())
                .unwrap_or_else(|| line.trim().to_owned());

            let mut entry = Entry::new(
                Some(request.time.to_string()),
                Some(level(request.status)),
                format!(
                    "{} {} {}{} · {} ms",
                    request.status, request.method, request.host, request.path, request.milliseconds
                ),
                pretty,
            );
            entry.request = Some(RequestTarget {
                method: request.method,
                host: request.host,
                path: request.path,
            });
            Some(entry)
        })
        .collect();
    entries.reverse();
    entries
}

/// The level a request gets on the Logs page.
pub fn level(status: u16) -> &'static str {
    match status {
        500.. => "error",
        400..=499 => "warning",
        _ => "info",
    }
}

/// Each Domain's responses by status class, the failing paths and the slowest paths, for the
/// requests since `since`. Paths leave out the query string, which can carry tokens.
pub fn summary(requests: &[Request], since: Timestamp, slowest: usize) -> Summary {
    let recent: Vec<&Request> = requests.iter().filter(|request| request.time >= since).collect();

    let mut domains: Vec<DomainCounts> = Vec::new();
    let mut paths: Vec<(SlowPath, u64)> = Vec::new();
    let mut path_index: HashMap<String, usize> = HashMap::new();
    let mut errors: Vec<FailingPath> = Vec::new();
    let mut error_index: HashMap<String, usize> = HashMap::new();

    for request in &recent {
        let counts = match domains.iter().position(|counts| counts.domain == request.host) {
            Some(index) => &mut domains[index],
            None => {
                domains.push(DomainCounts {
                    domain: request.host.clone(),
                    requests: 0,
                    status_2xx: 0,
                    status_3xx: 0,
                    status_4xx: 0,
                    status_5xx: 0,
                });
                domains.last_mut().expect("just pushed")
            }
        };
        counts.requests += 1;
        match request.status / 100 {
            2 => counts.status_2xx += 1,
            3 => counts.status_3xx += 1,
            4 => counts.status_4xx += 1,
            5 => counts.status_5xx += 1,
            _ => {}
        }

        let key = format!("{} {}{}", request.method, request.host, request.path);
        let index = *path_index.entry(key.clone()).or_insert_with(|| {
            paths.push((
                SlowPath {
                    method: request.method.clone(),
                    domain: request.host.clone(),
                    path: request.path.clone(),
                    requests: 0,
                    slowest_ms: 0,
                    average_ms: 0,
                    statuses: BTreeMap::new(),
                },
                0,
            ));
            paths.len() - 1
        });
        let (path, total_ms) = &mut paths[index];
        path.requests += 1;
        path.slowest_ms = path.slowest_ms.max(request.milliseconds);
        *total_ms += request.milliseconds;
        *path.statuses.entry(request.status).or_default() += 1;

        if request.status >= 400 {
            let index = *error_index
                .entry(format!("{} {key}", request.status))
                .or_insert_with(|| {
                    errors.push(FailingPath {
                        status: request.status,
                        method: request.method.clone(),
                        domain: request.host.clone(),
                        path: request.path.clone(),
                        requests: 0,
                        last_at: request.time,
                    });
                    errors.len() - 1
                });
            errors[index].requests += 1;
            errors[index].last_at = request.time;
        }
    }

    paths.sort_by_key(|(path, _)| std::cmp::Reverse(path.slowest_ms));
    errors.sort_by_key(|a| std::cmp::Reverse((a.status >= 500, a.requests)));
    errors.truncate(20);

    Summary {
        requests: recent.len(),
        oldest_read: requests.first().map(|request| request.time),
        domains,
        slowest: paths
            .into_iter()
            .take(slowest)
            .map(|(mut path, total_ms)| {
                path.average_ms = total_ms / path.requests;
                path
            })
            .collect(),
        errors,
    }
}

/// One request from a line of the log, or `None` when the line isn't one.
fn request(line: &str) -> Option<Request> {
    let line = line.trim();
    if !line.starts_with('{') {
        return None;
    }
    let entry: Value = serde_json::from_str(line).ok()?;
    let seconds = entry.get("ts")?.as_f64()?;
    let status = u16::try_from(entry.get("status")?.as_u64()?).ok()?;
    let request = entry.get("request")?.as_object()?;
    let text = |key: &str| request.get(key).and_then(Value::as_str);
    let uri = text("uri").unwrap_or("/");
    let path = uri.split('?').next().filter(|path| !path.is_empty()).unwrap_or("/");

    Some(Request {
        time: Timestamp::from_microsecond((seconds * 1_000_000.0) as i64).ok()?,
        method: text("method").unwrap_or("?").to_owned(),
        host: text("host").unwrap_or("?").to_lowercase(),
        path: path.to_owned(),
        status,
        milliseconds: entry
            .get("duration")
            .and_then(Value::as_f64)
            .map_or(0, |seconds| (seconds * 1000.0).round() as u64),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(ts: f64, method: &str, host: &str, uri: &str, status: u16, duration: f64) -> String {
        serde_json::json!({
            "level": "info",
            "ts": ts,
            "logger": "http.log.access.log0",
            "msg": "handled request",
            "request": { "remote_ip": "203.0.113.9", "method": method, "host": host, "uri": uri, "headers": { "User-Agent": ["test"] } },
            "duration": duration,
            "status": status,
        })
        .to_string()
    }

    #[test]
    fn entries_are_newest_first_with_a_level_by_status() {
        let text = format!(
            "{}\n{}\n{}\n",
            line(1000.0, "GET", "demo.example.com", "/", 200, 0.004),
            line(1001.0, "POST", "demo.example.com", "/login?token=secret", 419, 0.002),
            line(1002.0, "GET", "demo.example.com", "/orders", 500, 1.25),
        );
        let entries = entries(&text);

        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].summary, "500 GET demo.example.com/orders · 1250 ms");
        assert_eq!(entries[0].level, Some("error"));
        assert_eq!(entries[1].summary, "419 POST demo.example.com/login · 2 ms");
        assert_eq!(entries[1].level, Some("warning"));
        assert_eq!(entries[2].level, Some("info"));
        assert!(entries[2].text.contains("\n  \"status\": 200"));
    }

    #[test]
    fn parse_reads_the_size_line_and_keeps_the_text() {
        let log = parse("size=1200 modified=1765800000\n{\"ts\":1}\n").unwrap();
        assert_eq!(log.size, 1200);
        assert_eq!(log.modified_at.unwrap().as_second(), 1_765_800_000);
        assert_eq!(log.text, "{\"ts\":1}\n");

        let empty = parse("size=0 modified=0\n").unwrap();
        assert_eq!(empty.size, 0);
        assert_eq!(empty.modified_at, None);
        assert_eq!(parse("sudo: a password is required"), None);
    }

    #[test]
    fn requests_skip_lines_that_arent_requests_and_drop_the_query() {
        let text = format!(
            "ated\",\"status\":200}}\n{}\nnot json\n{}\n",
            line(1000.0, "GET", "Demo.Example.com", "/login?token=secret", 200, 0.0123),
            line(1001.5, "POST", "demo.example.com", "", 419, 0.002),
        );
        let requests = requests(&text);

        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].host, "demo.example.com");
        assert_eq!(requests[0].path, "/login");
        assert_eq!(requests[0].milliseconds, 12);
        assert_eq!(requests[1].path, "/");
        assert_eq!(requests[1].status, 419);
    }

    #[test]
    fn summary_counts_the_period_and_puts_server_errors_first() {
        let text = [
            line(100.0, "GET", "demo.example.com", "/old", 500, 9.0),
            line(1000.0, "GET", "demo.example.com", "/", 200, 0.010),
            line(1001.0, "GET", "demo.example.com", "/", 200, 0.030),
            line(1002.0, "GET", "demo.example.com", "/missing", 404, 0.001),
            line(1003.0, "GET", "demo.example.com", "/missing", 404, 0.001),
            line(1004.0, "POST", "api.example.com", "/orders", 500, 0.900),
            line(1005.0, "GET", "demo.example.com", "/home", 301, 0.001),
        ]
        .join("\n");
        let summary = summary(&requests(&text), Timestamp::from_second(1000).unwrap(), 2);

        assert_eq!(summary.requests, 6);
        assert_eq!(summary.oldest_read.unwrap().as_second(), 100);
        assert_eq!(summary.domains[0].domain, "demo.example.com");
        assert_eq!(summary.domains[0].requests, 5);
        assert_eq!(summary.domains[0].status_2xx, 2);
        assert_eq!(summary.domains[0].status_3xx, 1);
        assert_eq!(summary.domains[0].status_4xx, 2);
        assert_eq!(summary.domains[1].status_5xx, 1);

        assert_eq!(summary.slowest.len(), 2);
        assert_eq!(summary.slowest[0].path, "/orders");
        assert_eq!(summary.slowest[0].slowest_ms, 900);
        assert_eq!(summary.slowest[1].path, "/");
        assert_eq!(summary.slowest[1].requests, 2);
        assert_eq!(summary.slowest[1].average_ms, 20);
        assert_eq!(summary.slowest[1].statuses, BTreeMap::from([(200, 2)]));

        assert_eq!(summary.errors.len(), 2);
        assert_eq!(summary.errors[0].status, 500);
        assert_eq!(summary.errors[1].status, 404);
        assert_eq!(summary.errors[1].requests, 2);
        assert_eq!(summary.errors[1].last_at.as_second(), 1003);
    }
}
