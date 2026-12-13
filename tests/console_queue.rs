use app::models::User;
use laravel::db;
use laravel::process;
use laravel::testing::prelude::*;

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";

async fn fail_job(job_id: &str) -> laravel::Result<()> {
    let payload = r#"{"job":"app::jobs::RunDeployment"}"#;
    let error = "Couldn't download the Build\nmore detail";
    db::query!(
        "INSERT INTO failed_jobs (job_id, connection, queue, payload, error, failed_at)
         VALUES ({job_id}, 'database', 'default', {payload}, {error}, now())"
    )
    .insert()
    .await?;

    Ok(())
}

#[laravel::test]
async fn the_queue_worker_page_shows_waiting_and_failed_jobs(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let payload = r#"{"job":"app::jobs::RunSiteCommand"}"#;
    db::query!(
        "INSERT INTO jobs (queue, payload, attempts, available_at, created_at)
         VALUES ('default', {payload}, 0, now(), now())"
    )
    .insert()
    .await?;
    fail_job("00000000-0000-0000-0000-000000000001").await?;
    let _processes = process::fake().with(
        "systemctl show cwh3-console-worker.service *",
        "LoadState=loaded\nActiveState=active\nActiveEnterTimestamp=@1797186942\n",
    );

    app.get("/server/queue-worker")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("server/QueueWorker")
        .equals("worker.state", "active")
        .equals("jobs.0.job", "Site command")
        .equals("jobs.0.state", "waiting")
        .equals("failed.0.job", "Deployment")
        .equals("failed.0.error", "Couldn't download the Build");

    Ok(())
}

#[laravel::test]
async fn failed_jobs_can_be_dismissed_one_at_a_time_or_all_together(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    fail_job("00000000-0000-0000-0000-000000000001").await?;
    fail_job("00000000-0000-0000-0000-000000000002").await?;
    fail_job("00000000-0000-0000-0000-000000000003").await?;
    let first: i64 = db::query!("SELECT min(id) FROM failed_jobs").scalar().await?.unwrap();
    let count = || async { db::query!("SELECT count(*) FROM failed_jobs").scalar::<i64>().await };

    app.delete(format!("/server/queue-worker/failed/{first}"))
        .acting_as(&user)
        .await
        .assert_redirect_to("/server/queue-worker");
    assert_eq!(count().await?, Some(2));

    app.delete("/server/queue-worker/failed")
        .acting_as(&user)
        .await
        .assert_redirect_to("/server/queue-worker");
    assert_eq!(count().await?, Some(0));

    Ok(())
}
