use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::process::Process;

use crate::models::Site;
use crate::support::site_access_log::{self, FIRST_BYTES};
use crate::support::site_logs::{self, FIRST_LINES, MAX_LINES};

const SCRIPT: &str = "/opt/cwh3/bin/cwh3-site-logs";
const INSPECT: &str = "/opt/cwh3/bin/cwh3-site-inspect";

#[laravel::query]
pub struct ShowLogs {
    lines: Option<u32>,
    log: Option<String>,
    bytes: Option<u64>,
}

/// The newest entries the Site's service wrote to the journal, or, with `log=requests`, the newest
/// requests its web server (Caddy) answered. "Show earlier entries" reads more, up to a limit.
pub async fn show(site: Site, Query(query): Query<ShowLogs>) -> laravel::Result<Page> {
    if query.log.as_deref() == Some("requests") {
        return requests(site, query.bytes).await;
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
            entries => output.as_deref().map(site_logs::entries),
            is_whole => output.as_deref().is_some_and(|output| site_logs::count(output) < lines as usize),
            lines,
            max_lines => MAX_LINES,
            site,
        },
    ))
}

/// The end of the Site's Caddy access log, each request as an entry.
async fn requests(site: Site, bytes: Option<u64>) -> laravel::Result<Page> {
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
            entries => log.as_ref().map(|log| site_access_log::entries(&log.text)),
            is_whole => log.as_ref().is_some_and(|log| log.size <= bytes),
            bytes,
            max_bytes => site_access_log::MAX_BYTES,
            log_size => log.as_ref().map(|log| log.size),
            site,
        },
    ))
}
