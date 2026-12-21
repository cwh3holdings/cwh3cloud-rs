use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::time::Timestamp;

use crate::support::cpu_history::{self, HISTORY_PATH};
use crate::support::shared_server;

/// How many slices each chart is split into. At 6 hours one slice is one
/// sample; over longer ranges each slice keeps its highest values.
const SLICES: usize = 360;

/// The ranges the page offers, as (key, seconds). The server keeps 7 days.
const RANGES: [(&str, i64); 4] = [
    ("6h", 6 * 3600),
    ("24h", 24 * 3600),
    ("3d", 3 * 86_400),
    ("7d", 7 * 86_400),
];

#[laravel::query]
pub struct ShowCpu {
    range: Option<String>,
}

/// How busy the CPUs are now and over the chosen range.
pub async fn show(Query(query): Query<ShowCpu>) -> laravel::Result<Page> {
    let (range, seconds) = RANGES
        .into_iter()
        .find(|(key, _)| query.range.as_deref() == Some(*key))
        .unwrap_or(RANGES[1]);
    let history = tokio::fs::read_to_string(HISTORY_PATH).await;
    let now = Timestamp::now().as_second();
    let recording = shared_server::cpu_recording(history.as_deref(), now).await;
    let history = history.unwrap_or_default();

    Ok(inertia::render(
        "server/Cpu",
        props! {
            range,
            cpus => std::thread::available_parallelism().map(usize::from).unwrap_or(1),
            recording,
            latest => cpu_history::latest(&history, now),
            slices => cpu_history::slices(&history, now, seconds, SLICES),
        },
    ))
}
