use std::path::Path;

use laravel::inertia::{self, Page, props};

use crate::support::server_memory;

/// What is using the Shared Server's memory and swap right now.
pub async fn show() -> laravel::Result<Page> {
    let meminfo = tokio::fs::read_to_string("/proc/meminfo").await.unwrap_or_default();

    Ok(inertia::render(
        "server/Memory",
        props! {
            overview => server_memory::overview(&meminfo),
            services => server_memory::services(Path::new("/sys/fs/cgroup")).await,
        },
    ))
}
