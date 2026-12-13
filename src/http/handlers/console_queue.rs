use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde::Deserialize;

use crate::models::{Deployment, Site};
use crate::support::{console_queue, shared_server};

/// How many failed jobs and finished Deployments the page lists.
const LISTED: i64 = 20;
const FINISHED: u64 = 10;

/// The Console's queue worker: whether it runs, the jobs it has waiting, the
/// ones that failed, and the Deployments and Reverts it finished last.
pub async fn show() -> laravel::Result<Page> {
    let finished = Deployment::query()
        .filter(Deployment::finished_at.is_not_null())
        .order_by(Deployment::finished_at.desc())
        .limit(FINISHED)
        .get()
        .await?;
    let sites = Site::query().get().await?;
    let finished: Vec<_> = finished
        .into_iter()
        .map(|deployment| {
            let site = sites
                .iter()
                .find(|site| site.id == deployment.site_id)
                .map(|site| site.name.clone());
            serde_json::json!({
                "id": deployment.id,
                "site": site,
                "kind": deployment.kind,
                "status": deployment.status,
                "started_at": deployment.started_at.unwrap_or(deployment.created_at),
                "finished_at": deployment.finished_at,
            })
        })
        .collect();

    Ok(inertia::render(
        "server/QueueWorker",
        props! {
            worker => shared_server::unit_status("cwh3-console-worker.service").await,
            jobs => console_queue::jobs().await?,
            failed => console_queue::failed(LISTED).await?,
            finished,
        },
    ))
}

#[derive(Deserialize)]
pub struct FailedParams {
    job: i64,
}

/// Takes a failed job off the list once it has been looked at.
pub async fn dismiss(Params(params): Params<FailedParams>) -> laravel::Result<Redirect> {
    console_queue::dismiss(Some(params.job)).await?;

    Ok(redirect!(show))
}

/// Takes every failed job off the list.
pub async fn dismiss_all() -> laravel::Result<Redirect> {
    console_queue::dismiss(None).await?;

    Ok(redirect!(show))
}
