//! The jobs waiting for the Console's queue worker, and the ones that failed.

use laravel::db;
use laravel::time::Timestamp;
use serde::Serialize;
use serde_json::Value;

/// How much of a failed job's error the page shows.
const ERROR_CHARS: usize = 300;

/// A job in the jobs table: one that is waiting, delayed, or running now.
#[derive(Debug, PartialEq, Serialize)]
pub struct QueuedJob {
    pub id: i64,
    pub job: String,
    pub state: &'static str,
    pub queued_at: Timestamp,
    pub started_at: Option<Timestamp>,
    pub available_at: Timestamp,
    pub attempts: i32,
}

/// A job that failed for good, with the first line of its error.
#[derive(Debug, PartialEq, Serialize)]
pub struct FailedJob {
    pub id: i64,
    pub job: String,
    pub failed_at: Timestamp,
    pub error: String,
}

#[derive(db::FromRow)]
struct JobRow {
    id: i64,
    payload: String,
    attempts: i32,
    reserved_at: Option<Timestamp>,
    available_at: Timestamp,
    created_at: Timestamp,
}

#[derive(db::FromRow)]
struct FailedRow {
    id: i64,
    payload: String,
    error: String,
    failed_at: Timestamp,
}

/// Every job in the queue, oldest first.
pub async fn jobs() -> laravel::Result<Vec<QueuedJob>> {
    let rows = db::query!("SELECT id, payload, attempts, reserved_at, available_at, created_at FROM jobs ORDER BY id")
        .select_as::<JobRow>()
        .await?;
    let now = Timestamp::now();

    Ok(rows
        .into_iter()
        .map(|row| QueuedJob {
            id: row.id,
            job: name(&row.payload),
            state: if row.reserved_at.is_some() {
                "running"
            } else if row.available_at > now {
                "delayed"
            } else {
                "waiting"
            },
            queued_at: row.created_at,
            started_at: row.reserved_at,
            available_at: row.available_at,
            attempts: row.attempts,
        })
        .collect())
}

/// Whether a job of this type, named as in [`QueuedJob::job`], is waiting, delayed or running.
pub async fn has_job(job: &str) -> laravel::Result<bool> {
    Ok(jobs().await?.iter().any(|queued| queued.job == job))
}

/// The newest failed jobs, newest first.
pub async fn failed(limit: i64) -> laravel::Result<Vec<FailedJob>> {
    let rows = db::query!("SELECT id, payload, error, failed_at FROM failed_jobs ORDER BY id DESC LIMIT {limit}")
        .select_as::<FailedRow>()
        .await?;

    Ok(rows
        .into_iter()
        .map(|row| FailedJob {
            id: row.id,
            job: name(&row.payload),
            failed_at: row.failed_at,
            error: first_line(&row.error),
        })
        .collect())
}

/// Takes one failed job off the list, or every one when `id` is `None`.
pub async fn dismiss(id: Option<i64>) -> laravel::Result<()> {
    match id {
        Some(id) => db::query!("DELETE FROM failed_jobs WHERE id = {id}").delete().await?,
        None => db::query!("DELETE FROM failed_jobs").delete().await?,
    };

    Ok(())
}

/// A plain name for the job a payload holds, like "Deployment".
fn name(payload: &str) -> String {
    let payload: Option<Value> = serde_json::from_str(payload).ok();
    let field = |key: &str| payload.as_ref()?.get(key)?.as_str().map(str::to_owned);
    let Some(job) = field("display_name").or_else(|| field("job")) else {
        return "Unreadable job".to_owned();
    };

    match job.rsplit("::").next().unwrap_or(&job) {
        "RunDeployment" => "Deployment".to_owned(),
        "RunSiteCommand" => "Site command".to_owned(),
        "SetUpSite" => "Site setup".to_owned(),
        other => other.to_owned(),
    }
}

fn first_line(error: &str) -> String {
    let line = error.trim().lines().next().unwrap_or_default();
    if line.chars().count() <= ERROR_CHARS {
        return line.to_owned();
    }

    format!("{}…", line.chars().take(ERROR_CHARS).collect::<String>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jobs_get_plain_names() {
        assert_eq!(
            name(r#"{"job":"app::jobs::run_deployment::RunDeployment"}"#),
            "Deployment"
        );
        assert_eq!(
            name(r#"{"job":"app::jobs::RunSiteCommand","display_name":null}"#),
            "Site command"
        );
        assert_eq!(name(r#"{"job":"x","display_name":"Nightly report"}"#), "Nightly report");
        assert_eq!(name("not json"), "Unreadable job");
    }

    #[test]
    fn errors_are_cut_to_their_first_line() {
        assert_eq!(
            first_line("\nCouldn't reach GitHub\nat line 3"),
            "Couldn't reach GitHub"
        );
        assert_eq!(first_line(&"x".repeat(400)).chars().count(), ERROR_CHARS + 1);
    }
}
