use app::models::{Site, User};
use laravel::db::Json;
use laravel::http::client;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";

#[laravel::test]
async fn the_dashboard_lists_sites_and_the_shared_server(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let _http = client::fake().with("*", 200);
    Site::factory().create().await?;
    Site::factory().create().await?;

    app.get("/")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Dashboard")
        .has_count("sites", 2)
        .has_count("site_names", 2)
        .has("sites.0.domains")
        .has("server.services")
        .has("server.restart_required")
        .has("server.nightly_backup.state")
        .has("login_command");

    Ok(())
}

#[laravel::test]
async fn each_domain_is_checked_over_https(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    create!(Site {
        name: "demo",
        repository: "example/demo",
        domain: "demo.example.com",
        aliases: Json(vec![
            "www.demo.example.com".to_owned(),
            "old.demo.example.com".to_owned()
        ]),
        redirect_domains: Json(vec!["demo.example.net".to_owned()]),
        port: 8101
    })
    .await?;
    let http = client::fake()
        .with("https://demo.example.com/up", 200)
        .with("https://www.demo.example.com/up", 503)
        .with("https://old.demo.example.com/up", client::failed_connection());

    app.get("/")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("sites.0.domains", 3)
        .equals("sites.0.domains.0.domain", json!("demo.example.com"))
        .equals("sites.0.domains.0.up", json!(true))
        .equals("sites.0.domains.0.status", json!(200))
        .equals("sites.0.domains.1.up", json!(false))
        .equals("sites.0.domains.1.status", json!(503))
        .equals("sites.0.domains.2.up", json!(false))
        .equals("sites.0.domains.2.status", json!(null));

    // A Domain that only redirects isn't asked.
    assert!(
        !http
            .sent()
            .iter()
            .any(|request| request.url().contains("demo.example.net"))
    );

    Ok(())
}

#[laravel::test]
async fn a_redirect_is_not_counted_as_up(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    create!(Site {
        name: "demo",
        repository: "example/demo",
        domain: "demo.example.com",
        port: 8101
    })
    .await?;
    let _http = client::fake().with(
        "https://demo.example.com/up",
        client::response()
            .status(301)
            .header("location", "https://elsewhere.example.com/"),
    );

    app.get("/sites/demo")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("domain_statuses.0.up", json!(false))
        .equals("domain_statuses.0.status", json!(301));

    Ok(())
}

#[laravel::test]
async fn the_appearance_settings_page_opens(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;

    app.get("/settings/appearance")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("settings/Appearance");

    Ok(())
}

fn app_with_server_login() -> Application {
    app::testing::configure()
        .with_envs([("SHARED_SERVER_IP", "192.0.2.10"), ("SHARED_SERVER_SSH_USER", "admin")])
        .create()
}

#[laravel::test(app = app_with_server_login)]
async fn the_dashboard_shows_how_to_log_into_the_shared_server(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;

    app.get("/")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("login_command", "ssh -i ~/.ssh/cwh3cloud.pem admin@192.0.2.10");

    Ok(())
}
