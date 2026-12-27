use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::time::Timestamp;

use crate::support::cpu_history::{self, HISTORY_PATH};
use crate::support::{history as ranges, shared_server};

#[laravel::query]
pub struct ShowCpu {
    range: Option<String>,
}

/// How busy the CPUs are now and over the chosen range.
pub async fn show(Query(query): Query<ShowCpu>) -> laravel::Result<Page> {
    let (range, seconds) = ranges::range(query.range.as_deref());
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
            slices => cpu_history::slices(&history, now, seconds, ranges::SLICES),
        },
    ))
}
