use app::models::{Site, SiteKind, User};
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

const ACCESS_LOG: &str = concat!(
    "size=900000 modified=1797181300\n",
    r#"{"ts":1797181200.5,"status":200,"duration":0.004,"request":{"method":"GET","host":"demo.example.com","uri":"/"}}"#,
    "\n",
    r#"{"ts":1797181201.5,"status":500,"duration":1.25,"request":{"method":"GET","host":"demo.example.com","uri":"/orders?token=secret"}}"#,
    "\n",
);

#[laravel::test]
async fn the_web_requests_show_the_newest_first(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    demo_site().await?;
    let _processes = process::fake().with(
        "sudo -n /opt/cwh3/bin/cwh3-site-inspect demo access-log 262144",
        ACCESS_LOG,
    );

    app.get("/sites/demo/logs?log=requests")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("sites/Logs")
        .equals("log", "requests")
        .equals("entries.0.level", "error")
        .equals("entries.0.summary", "500 GET demo.example.com/orders · 1250 ms")
        .equals("entries.0.request.method", "GET")
        .equals("entries.0.request.host", "demo.example.com")
        .equals("entries.0.request.path", "/orders")
        .equals("entries.1.level", "info")
        .equals("is_whole", false)
        .equals("bytes", 262144)
        .equals("log_size", 900000);

    Ok(())
}

#[laravel::test]
async fn showing_earlier_requests_reads_more_of_the_access_log_up_to_a_limit(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    demo_site().await?;
    let processes = process::fake().with("sudo -n /opt/cwh3/bin/cwh3-site-inspect demo access-log *", ACCESS_LOG);

    app.get("/sites/demo/logs?log=requests&bytes=99999999")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("bytes", 4194304)
        .equals("is_whole", true);

    processes.assert_ran("sudo -n /opt/cwh3/bin/cwh3-site-inspect demo access-log 4194304");

    Ok(())
}

#[laravel::test]
async fn an_access_log_the_server_wont_hand_over_shows_as_unreadable(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    demo_site().await?;
    let _processes = process::fake().with(
        "sudo *",
        process::result()
            .error_output("sudo: a password is required\n")
            .exit_code(1),
    );

    app.get("/sites/demo/logs?log=requests")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("entries", serde_json::Value::Null)
        .equals("log_size", serde_json::Value::Null);

    Ok(())
}

const FILES: &str = "900000\t1797181300\tlaravel-2026-12-13.log\n285\t1797181200\tphp-fpm.log\n";

const LARAVEL_LOG: &str = concat!(
    "[2026-12-13 17:00:00] production.WARNING: Slow query  \n",
    "[2026-12-13 17:00:01] production.ERROR: Payment failed {\"order\":42} \n",
);

async fn php_site() -> laravel::Result<Site> {
    create!(Site {
        name: "shop",
        kind: SiteKind::Php,
        repository: "example/shop",
        domain: "shop.example.com",
        port: 8102
    })
    .await
}

#[laravel::test]
async fn a_php_sites_logs_open_on_the_file_written_to_last(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    php_site().await?;
    let processes = process::fake()
        .with("sudo -n /opt/cwh3/bin/cwh3-site-logs shop files", FILES)
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-logs shop file laravel-2026-12-13.log *",
            LARAVEL_LOG,
        )
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-logs shop file php-fpm.log 262144",
            "[13-Dec-2026 17:00:00 UTC] PHP Fatal error:  Out of memory\n",
        );

    app.get("/sites/shop/logs")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("sites/Logs")
        .equals("log", "file")
        .equals("file.name", "laravel-2026-12-13.log")
        .equals("files.1.name", "php-fpm.log")
        .equals("entries.0.level", "error")
        .equals("entries.0.summary", "Payment failed")
        .equals("entries.0.time", "2026-12-13T17:00:01Z")
        .equals("is_whole", false);

    app.get("/sites/shop/logs?file=php-fpm.log")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("file.name", "php-fpm.log")
        .equals("entries.0.level", "critical")
        .equals("is_whole", true);

    // A file the server didn't list never reaches it.
    app.get("/sites/shop/logs?file=../../.env&bytes=99999999")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("file.name", "laravel-2026-12-13.log")
        .equals("bytes", 4194304);
    assert!(!processes.ran().iter().any(|process| process.command().contains(".env")));

    Ok(())
}

#[laravel::test]
async fn a_php_sites_journal_is_one_of_its_logs(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    php_site().await?;
    let _processes = process::fake()
        .with("sudo -n /opt/cwh3/bin/cwh3-site-logs shop files", FILES)
        .with("sudo -n /opt/cwh3/bin/cwh3-site-logs shop 1000", JOURNAL);

    app.get("/sites/shop/logs?log=journal")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("log", "journal")
        .equals("files.0.name", "laravel-2026-12-13.log")
        .equals("entries.0.summary", "app: Payment failed");

    Ok(())
}

#[laravel::test]
async fn a_php_site_without_log_files_shows_its_journal(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    php_site().await?;
    let _processes = process::fake()
        .with("sudo -n /opt/cwh3/bin/cwh3-site-logs shop files", "")
        .with("sudo -n /opt/cwh3/bin/cwh3-site-logs shop 1000", JOURNAL);

    app.get("/sites/shop/logs")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("log", "journal")
        .equals("files", serde_json::json!([]))
        .equals("entries.0.level", "error");

    Ok(())
}

#[laravel::test]
async fn log_files_the_server_cannot_list_are_not_shown_as_none(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    php_site().await?;
    let _processes = process::fake()
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-logs shop files",
            process::result().error_output("find: Permission denied").exit_code(1),
        )
        .with("sudo -n /opt/cwh3/bin/cwh3-site-logs shop 1000", JOURNAL);

    app.get("/sites/shop/logs")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("log", "journal")
        .equals("files", serde_json::Value::Null)
        .equals("entries.0.level", "error");

    Ok(())
}
