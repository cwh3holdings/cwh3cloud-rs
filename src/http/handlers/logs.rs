use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::process::Process;

use crate::models::Site;
use crate::support::site_logs::{self, FIRST_LINES, MAX_LINES};

const SCRIPT: &str = "/opt/cwh3/bin/cwh3-site-logs";

#[laravel::query]
pub struct ShowLogs {
    lines: Option<u32>,
}

/// The newest entries the Site's service wrote to the journal. "Show earlier
/// entries" asks for more lines, up to `MAX_LINES`.
pub async fn show(site: Site, Query(query): Query<ShowLogs>) -> laravel::Result<Page> {
    let lines = query.lines.unwrap_or(FIRST_LINES).clamp(FIRST_LINES, MAX_LINES);
    let result = Process::new(["sudo", "-n", SCRIPT, &site.name, &lines.to_string()])
        .timeout(30.seconds())
        .run()
        .await?;
    let output = result.successful().then(|| result.output().into_owned());

    Ok(inertia::render(
        "sites/Logs",
        props! {
            entries => output.as_deref().map(site_logs::entries),
            is_whole => output.as_deref().is_some_and(|output| site_logs::count(output) < lines as usize),
            lines,
            max_lines => MAX_LINES,
            site,
        },
    ))
}
