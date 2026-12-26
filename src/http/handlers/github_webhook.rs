//! Receives the GitHub App's webhook deliveries, and deploys Sites that have auto-deploy on when
//! their branch is pushed to. Each Deployment waits for GitHub Actions to publish the pushed
//! commit's Build, then installs it.
//!
//! GitHub signs each delivery with the App's webhook secret (`X-Hub-Signature-256`), which stands
//! in for a login and a CSRF token.

use laravel::model::create;
use laravel::prelude::*;
use serde::Deserialize;
use serde_json::json;

use crate::jobs::RunDeployment;
use crate::models::{Deployment, DeploymentKind, DeploymentStatus, DeploymentTrigger, Site};
use crate::support::aws::{hex, hmac};
use crate::support::github;

#[derive(Deserialize)]
struct Push {
    #[serde(rename = "ref", default)]
    reference: String,
    #[serde(default)]
    after: String,
    #[serde(default)]
    deleted: bool,
    repository: PushRepository,
    head_commit: Option<HeadCommit>,
}

#[derive(Deserialize)]
struct PushRepository {
    full_name: String,
}

#[derive(Deserialize)]
struct HeadCommit {
    message: Option<String>,
}

pub async fn handle(request: Request) -> laravel::Result<Response> {
    let payload = request.content().cloned().unwrap_or_default();
    let signature = request.header("x-hub-signature-256").unwrap_or_default();
    let Some(secret) = github::webhook_secret() else {
        return Err(laravel::abort(403));
    };
    if !same(
        &format!("sha256={}", hex(&hmac(secret.as_bytes(), &payload))),
        signature,
    ) {
        return Err(laravel::abort(403));
    }

    if request.header("x-github-event") != Some("push") {
        return Ok(Json(json!({ "message": "Ignored." })).into_response());
    }
    let push: Push = serde_json::from_slice(&payload).map_err(|_| laravel::abort(400))?;
    let is_commit = push.after.len() == 40 && push.after.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
    if push.deleted || !is_commit {
        return Ok(Json(json!({ "message": "Nothing to deploy." })).into_response());
    }

    let repository = push.repository.full_name.to_lowercase();
    let sites: Vec<Site> = Site::query()
        .filter(Site::auto_deploy.eq(true))
        .filter(Site::offline_at.is_null())
        .get()
        .await?
        .into_iter()
        .filter(|site| site.repository.to_lowercase() == repository)
        .filter(|site| push.reference == format!("refs/heads/{}", site.branch))
        .collect();

    let message = push.head_commit.and_then(|commit| commit.message);
    let mut deploying = Vec::new();
    for site in sites {
        let deployment = create!(Deployment {
            site_id: site.id,
            kind: DeploymentKind::Deploy,
            trigger: DeploymentTrigger::Push,
            status: DeploymentStatus::Queued,
            commit: Some(push.after[..12].to_owned()),
            commit_message: message.clone(),
        })
        .await?;
        RunDeployment { deployment }.dispatch().await?;
        deploying.push(site.name);
    }

    Ok((StatusCode::ACCEPTED, Json(json!({ "deploying": deploying }))).into_response())
}

/// Compares two strings in time that doesn't depend on where they differ.
fn same(expected: &str, given: &str) -> bool {
    expected.len() == given.len()
        && expected
            .bytes()
            .zip(given.bytes())
            .fold(0u8, |difference, (a, b)| difference | (a ^ b))
            == 0
}
