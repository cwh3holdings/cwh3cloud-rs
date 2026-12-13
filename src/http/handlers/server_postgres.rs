use laravel::inertia::{self, Page, props};

use crate::support::postgres;

/// Postgres' version, uptime and connections, and every database on the Shared Server.
pub async fn show() -> laravel::Result<Page> {
    Ok(inertia::render(
        "server/Postgres",
        props! {
            postgres => postgres::status().await,
        },
    ))
}
