use app::models::{Site, User};
use laravel::model::create;
use laravel::process;
use laravel::testing::prelude::*;

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";

const JOURNAL: &str = concat!(
    r#"{"__REALTIME_TIMESTAMP":"1797181200000000","MESSAGE":"2026-12-13T17:00:00.000001Z  INFO app: Order shipped","PRIORITY":"6","_PID":"7"}"#,
    "\n",
    r#"{"__REALTIME_TIMESTAMP":"1797181201000000","MESSAGE":"2026-12-13T17:00:01.000001Z ERROR app: Payment failed","PRIORITY":"6","_PID":"7"}"#,
    "\n",
);

async fn demo_site() -> laravel::Result<Site> {
    create!(Site {
        name: "demo",
        repository: "example/demo",
        domain: "demo.example.com",
        port: 8101
    })
    .await
}

#[laravel::test]
async fn the_logs_show_the_newest_entries_first(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    demo_site().await?;
    let _processes = process::fake().with("sudo -n /opt/cwh3/bin/cwh3-site-logs demo 1000", JOURNAL);

    app.get("/sites/demo/logs")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("sites/Logs")
        .equals("entries.0.level", "error")
        .equals("entries.0.summary", "app: Payment failed")
        .equals("entries.1.level", "info")
        .equals("is_whole", true)
        .equals("lines", 1000);

    Ok(())
}

#[laravel::test]
async fn showing_earlier_entries_reads_more_of_the_journal_up_to_a_limit(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    demo_site().await?;
    let processes = process::fake().with("sudo -n /opt/cwh3/bin/cwh3-site-logs demo *", JOURNAL);

    app.get("/sites/demo/logs?lines=2000")
        .acting_as(&user)
        .await
        .assert_ok();
    app.get("/sites/demo/logs?lines=999999")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("lines", 16000);

    processes.assert_ran("sudo -n /opt/cwh3/bin/cwh3-site-logs demo 2000");
    processes.assert_ran("sudo -n /opt/cwh3/bin/cwh3-site-logs demo 16000");

    Ok(())
}

#[laravel::test]
async fn a_journal_the_server_wont_hand_over_shows_as_unreadable(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    demo_site().await?;
    let _processes = process::fake().with(
        "sudo *",
        process::result()
            .error_output("sudo: a password is required\n")
            .exit_code(1),
    );

    app.get("/sites/demo/logs")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("entries", serde_json::Value::Null)
        .equals("is_whole", false);

    Ok(())
}

#[laravel::test]
async fn only_signed_in_users_read_the_logs(app: Application) -> laravel::Result<()> {
    demo_site().await?;
    let processes = process::fake();

    app.get("/sites/demo/logs").await.assert_redirect_to("/login");

    assert!(processes.ran().is_empty());

    Ok(())
}
