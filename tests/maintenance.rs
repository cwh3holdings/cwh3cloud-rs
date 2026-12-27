use app::models::{Site, SiteKind, User};
use app::support::alerts;
use laravel::http::client;
use laravel::model::create;
use laravel::process;
use laravel::testing::prelude::*;

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";
const ON: &str = "sudo -n /opt/cwh3/bin/cwh3-site-maintenance demo on";
const OFF: &str = "sudo -n /opt/cwh3/bin/cwh3-site-maintenance demo off";
const STATUS: &str = "sudo -n /opt/cwh3/bin/cwh3-site-maintenance demo status";

async fn site(name: &str, port: i32, kind: SiteKind, in_maintenance: bool) -> laravel::Result<Site> {
    create!(Site {
        name: name,
        kind: kind,
        repository: format!("example/{name}"),
        domain: format!("{name}.example.com"),
        port: port,
        live_release: Some("20261227T000000Z-abc".to_owned()),
        maintenance_at: in_maintenance.then(laravel::now),
    })
    .await
}

async fn is_in_maintenance() -> laravel::Result<bool> {
    Ok(Site::query().first_or_fail().await?.is_in_maintenance())
}

#[laravel::test]
async fn a_site_goes_into_maintenance_mode_and_back(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site("demo", 8101, SiteKind::Rust, false).await?;
    let processes = process::fake()
        .with(ON, "demo is in maintenance mode.\n")
        .with(OFF, "demo is out of maintenance mode.\n");

    app.post("/sites/demo/maintenance")
        .acting_as(&user)
        .form([("action", "on")])
        .await
        .assert_redirect_to("/sites/demo");
    processes.assert_ran(ON);
    assert!(is_in_maintenance().await?);

    app.post("/sites/demo/maintenance")
        .acting_as(&user)
        .form([("action", "off")])
        .await
        .assert_redirect_to("/sites/demo");
    processes.assert_ran(OFF);
    assert!(!is_in_maintenance().await?);

    Ok(())
}

#[laravel::test]
async fn a_failed_switch_records_what_the_server_says(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site("demo", 8101, SiteKind::Php, true).await?;
    let _processes = process::fake()
        .with(OFF, process::result().error_output("artisan up failed.\n").exit_code(1))
        .with(STATUS, "maintenance=yes\n");

    app.post("/sites/demo/maintenance")
        .acting_as(&user)
        .form([("action", "off")])
        .await
        .assert_redirect_to("/sites/demo");

    assert!(is_in_maintenance().await?);

    Ok(())
}

#[laravel::test]
async fn the_console_and_offline_sites_have_no_maintenance_mode(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site(Site::CONSOLE, 8001, SiteKind::Rust, false).await?;
    create!(Site {
        name: "shop",
        repository: "example/shop",
        domain: "shop.example.com",
        port: 8102,
        offline_at: Some(laravel::now()),
    })
    .await?;
    let processes = process::fake();

    app.post("/sites/console/maintenance")
        .acting_as(&user)
        .form([("action", "on")])
        .await
        .assert_not_found();
    app.post("/sites/shop/maintenance")
        .acting_as(&user)
        .from("/sites/shop")
        .form([("action", "on")])
        .await
        .assert_redirect_to("/sites/shop");

    assert!(processes.ran().is_empty());

    Ok(())
}

#[laravel::test]
async fn artisan_down_on_the_commands_page_counts_too(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site("demo", 8101, SiteKind::Php, false).await?;
    let _processes = process::fake()
        .with("sudo -n /opt/cwh3/bin/cwh3-site-command demo -", "Down.\n")
        .with(STATUS, "maintenance=yes\n");

    app.post("/sites/demo/commands")
        .acting_as(&user)
        .form([("command", "down --with-secret")])
        .await
        .assert_redirect_to("/sites/demo/commands");

    assert!(is_in_maintenance().await?);

    Ok(())
}

/// The alerts keep their state in a file of this test's own.
fn app_with_alerts() -> Application {
    let state = std::env::temp_dir().join(format!("cwh3-maintenance-test-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&state);
    app::testing::configure()
        .with_envs([("ALERTS_STATE_PATH", state.to_str().unwrap())])
        .create()
}

#[laravel::test(app = app_with_alerts)]
async fn a_503_in_maintenance_mode_isnt_reported_as_down(_app: Application) -> laravel::Result<()> {
    let _http = client::fake().with("http://127.0.0.1:*", client::response().status(503));
    let _processes = process::fake();
    site("demo", 8101, SiteKind::Php, true).await?;
    site("shop", 8102, SiteKind::Php, false).await?;

    alerts::run().await?;

    let state = alerts::state().await;
    assert!(state.alerts.contains_key("site:shop"));
    assert!(!state.alerts.contains_key("site:demo"));

    Ok(())
}
