use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::process::Process;

use crate::models::Site;
use crate::support::site_access_log::{self, FIRST_BYTES};
use crate::support::site_log_files::{self, LogFile};
use crate::support::site_logs::{self, FIRST_LINES, MAX_LINES};

const SCRIPT: &str = "/opt/cwh3/bin/cwh3-site-logs";
const INSPECT: &str = "/opt/cwh3/bin/cwh3-site-inspect";

#[laravel::query]
pub struct ShowLogs {
    lines: Option<u32>,
    log: Option<String>,
    file: Option<String>,
    bytes: Option<u64>,
}

/// The newest entries the Site's service wrote to the journal, or, with `log=requests`, the newest
/// requests its web server (Caddy) answered. A PHP Site's app logs to files instead, so its page
/// opens on the one written to last, and its journal is at `log=journal`. `files` is null when the
/// Shared Server couldn't list them. "Show earlier entries" reads more, up to a limit.
pub async fn show(site: Site, Query(query): Query<ShowLogs>) -> laravel::Result<Page> {
    let files = if site.is_php() {
        site_log_files::list(&site).await?
    } else {
        Some(Vec::new())
    };
    if query.log.as_deref() == Some("requests") {
        return requests(site, files, query.bytes).await;
    }
    if query.log.is_none() {
        // Only ever a file the server listed. The one asked for may be gone since.
        let listed = files.as_deref().unwrap_or_default();
        let shown = listed
            .iter()
            .find(|file| query.file.as_ref() == Some(&file.name))
            .or_else(|| listed.first())
            .cloned();
        if let Some(shown) = shown {
            return file(site, files, shown, query.bytes).await;
        }
    }

    let lines = query.lines.unwrap_or(FIRST_LINES).clamp(FIRST_LINES, MAX_LINES);
    let result = Process::new(["sudo", "-n", SCRIPT, &site.name, &lines.to_string()])
        .timeout(30.seconds())
        .run()
        .await?;
    let output = result.successful().then(|| result.output().into_owned());

    Ok(inertia::render(
        "sites/Logs",
        props! {
            log => "journal",
            files,
            entries => output.as_deref().map(site_logs::entries),
            is_whole => output.as_deref().is_some_and(|output| site_logs::count(output) < lines as usize),
            lines,
            max_lines => MAX_LINES,
            site,
        },
    ))
}

/// The end of one of a PHP Site's log files.
async fn file(site: Site, files: Option<Vec<LogFile>>, shown: LogFile, bytes: Option<u64>) -> laravel::Result<Page> {
    let bytes = bytes
        .unwrap_or(site_log_files::FIRST_BYTES)
        .clamp(site_log_files::FIRST_BYTES, site_log_files::MAX_BYTES);

    Ok(inertia::render(
        "sites/Logs",
        props! {
            log => "file",
            files,
            entries => site_log_files::read(&site, &shown, bytes).await?,
            is_whole => shown.size <= bytes,
            bytes,
            max_bytes => site_log_files::MAX_BYTES,
            file => shown,
            site,
        },
    ))
}

/// The end of the Site's Caddy access log, each request as an entry.
async fn requests(site: Site, files: Option<Vec<LogFile>>, bytes: Option<u64>) -> laravel::Result<Page> {
    let bytes = bytes
        .unwrap_or(FIRST_BYTES)
        .clamp(FIRST_BYTES, site_access_log::MAX_BYTES);
    let result = Process::new(["sudo", "-n", INSPECT, &site.name, "access-log", &bytes.to_string()])
        .timeout(30.seconds())
        .run()
        .await?;
    let log = result
        .successful()
        .then(|| site_access_log::parse(&result.output()))
        .flatten();

    Ok(inertia::render(
        "sites/Logs",
        props! {
            log => "requests",
            files,
            entries => log.as_ref().map(|log| site_access_log::entries(&log.text)),
            is_whole => log.as_ref().is_some_and(|log| log.size <= bytes),
            bytes,
            max_bytes => site_access_log::MAX_BYTES,
            log_size => log.as_ref().map(|log| log.size),
            site,
        },
    ))
}
