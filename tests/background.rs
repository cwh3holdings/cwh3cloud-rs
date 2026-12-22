use app::models::{Site, User};
use laravel::model::create;
use laravel::process;
use laravel::testing::prelude::*;
use serde_json::Value;

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";

async fn demo_site(live_release: Option<&str>) -> laravel::Result<Site> {
    create!(Site {
        name: "demo",
        repository: "example/demo",
        domain: "demo.example.com",
        port: 8101,
        live_release: live_release.map(str::to_owned)
    })
    .await
}

#[laravel::test]
async fn the_queue_page_shows_the_workers_status(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    demo_site(None).await?;
    let _processes = process::fake().with(
        "sudo -n /opt/cwh3/bin/cwh3-site-queue demo status",
        "enabled=yes\nworker=active\nwatcher=active\nmemory=12582912\nconnection=database\nwaiting=2\nfailed=missing\n",
    );

    app.get("/sites/demo/queue")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("sites/Queue")
        .equals("queue.enabled", true)
        .equals("queue.worker", "active")
        .equals("queue.watched", true)
        .equals("queue.waiting", 2)
        .equals("queue.failed", Value::Null)
        // The flash message keeps its own prop: the layout shows it as text.
        .equals("status", Value::Null);

    Ok(())
}

#[laravel::test]
async fn the_queue_page_says_when_the_server_cannot_answer(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    demo_site(None).await?;
    let _processes = process::fake().with(
        "sudo -n /opt/cwh3/bin/cwh3-site-queue demo status",
        process::result()
            .error_output("sudo: a password is required\n")
            .exit_code(1),
    );

    app.get("/sites/demo/queue")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("queue", Value::Null);

    Ok(())
}

#[laravel::test]
async fn the_queue_worker_and_scheduler_turn_on_and_off(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    demo_site(None).await?;
    let processes = process::fake()
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-queue demo on",
            "Turned on demo's queue worker.\n",
        )
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-schedule demo off",
            "Turned off demo's scheduler.\n",
        );

    app.post("/sites/demo/queue")
        .acting_as(&user)
        .form([("action", "on")])
        .await
        .assert_redirect_to("/sites/demo/queue");
    app.post("/sites/demo/scheduler")
        .acting_as(&user)
        .form([("action", "off")])
        .await
        .assert_redirect_to("/sites/demo/scheduler");

    processes.assert_ran("sudo -n /opt/cwh3/bin/cwh3-site-queue demo on");
    processes.assert_ran("sudo -n /opt/cwh3/bin/cwh3-site-schedule demo off");

    Ok(())
}

#[laravel::test]
async fn only_on_and_off_reach_the_server(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    demo_site(None).await?;
    let processes = process::fake();

    for action in ["status", "on extra", ""] {
        app.post("/sites/demo/queue")
            .acting_as(&user)
            .from("/sites/demo/queue")
            .form([("action", action)])
            .await
            .assert_redirect_back_with_errors(&["action"]);
    }

    assert!(processes.ran().is_empty());

    Ok(())
}

#[laravel::test]
async fn the_scheduler_page_lists_the_live_releases_tasks(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    demo_site(Some("20261213170000-abc1234")).await?;
    let _processes = process::fake()
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-schedule demo status",
            "enabled=yes\nstate=inactive\nlast_run=1797181200\nlast_exit=0\n",
        )
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-command demo schedule:list",
            "0 * * * *  reports:send  Next due: in 12 minutes\n",
        )
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-schedule demo output",
            "2026-12-13 17:00:01 Running [reports:send] DONE\n",
        );

    app.get("/sites/demo/scheduler")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("sites/Scheduler")
        .equals("scheduler.enabled", true)
        .equals("scheduler.last_run", "2026-12-13T17:00:00Z")
        .equals("status", Value::Null)
        .equals("tasks.output", "0 * * * *  reports:send  Next due: in 12 minutes")
        .equals("tasks.failed", false)
        .equals("recent", "2026-12-13 17:00:01 Running [reports:send] DONE");

    Ok(())
}

#[laravel::test]
async fn tasks_that_cant_be_listed_say_why(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    demo_site(Some("20261213170000-abc1234")).await?;
    let _processes = process::fake()
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-schedule demo status",
            "enabled=yes\nstate=failed\nlast_run=1797181200\nlast_exit=1\n",
        )
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-command demo schedule:list",
            process::result()
                .output("\n  Class \"App\\Jobs\\Gone\" not found\n")
                .exit_code(1),
        );

    app.get("/sites/demo/scheduler")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("tasks.failed", true)
        .equals("tasks.output", "  Class \"App\\Jobs\\Gone\" not found");

    Ok(())
}

#[laravel::test]
async fn a_site_without_a_deployment_lists_no_tasks(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    demo_site(None).await?;
    let processes = process::fake().with(
        "sudo -n /opt/cwh3/bin/cwh3-site-schedule demo status",
        "enabled=no\nstate=inactive\nlast_run=\nlast_exit=\n",
    );

    app.get("/sites/demo/scheduler")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("tasks", Value::Null);

    assert!(
        !processes
            .ran()
            .iter()
            .any(|process| process.command().contains("schedule:list"))
    );

    Ok(())
}

#[laravel::test]
async fn the_console_has_no_queue_or_scheduler_pages(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    create!(Site {
        name: "console",
        repository: "example/console",
        domain: "console.example.com",
        port: 8001
    })
    .await?;
    let processes = process::fake();

    for page in ["queue", "scheduler"] {
        app.get(format!("/sites/console/{page}"))
            .acting_as(&user)
            .await
            .assert_not_found();
        app.post(format!("/sites/console/{page}"))
            .acting_as(&user)
            .form([("action", "on")])
            .await
            .assert_not_found();
    }

    assert!(processes.ran().is_empty());

    Ok(())
}
