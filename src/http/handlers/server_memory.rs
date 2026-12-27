use std::path::Path;

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::time::Timestamp;

use crate::support::memory_history::{self, HISTORY_PATH};
use crate::support::{history as ranges, server_memory, shared_server};

#[laravel::query]
pub struct ShowMemory {
    range: Option<String>,
}

/// What is using the Shared Server's memory and swap right now, and how much was in use
/// over the chosen range.
pub async fn show(Query(query): Query<ShowMemory>) -> laravel::Result<Page> {
    let meminfo = tokio::fs::read_to_string("/proc/meminfo").await.unwrap_or_default();
    let (range, seconds) = ranges::range(query.range.as_deref());
    let history = tokio::fs::read_to_string(HISTORY_PATH).await;
    let now = Timestamp::now().as_second();
    let recording = shared_server::memory_recording(history.as_deref(), now).await;
    let history = history.unwrap_or_default();

    Ok(inertia::render(
        "server/Memory",
        props! {
            overview => server_memory::overview(&meminfo),
            services => server_memory::services(Path::new("/sys/fs/cgroup")).await,
            range,
            recording,
            slices => memory_history::slices(&history, now, seconds, ranges::SLICES),
        },
    ))
}
