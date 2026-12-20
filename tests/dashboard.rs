use app::jobs::RunDeployment;
use app::models::{Deployment, DeploymentKind, DeploymentStatus, Site, User};
use laravel::db::Json;
use laravel::http::client;
use laravel::model::create;
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::{Dates, Timestamp};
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
        .has_count("sidebar_sites", 2)
        .has("sidebar_sites.0.domain")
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

async fn console_on(release: &str) -> laravel::Result<Site> {
    let mut console = create!(Site {
        name: Site::CONSOLE,
        repository: "example/console",
        domain: "console.example.com",
        port: 8001
    })
    .await?;
    laravel::model::update!(console {
        live_release: Some(release.to_owned())
    })
    .await?;
    Ok(console)
}

/// The Console's releases on GitHub, published an hour apart in the order given.
fn console_releases(tags: &[&str]) -> serde_json::Value {
    tags.iter()
        .enumerate()
        .map(|(hour, tag)| {
            json!({
                "tag_name": tag,
                "published_at": format!("2026-12-15T{:02}:00:00Z", 9 + hour),
                "assets": [
                    { "name": "console-build.tar.gz", "url": "https://api.github.com/repos/example/console/releases/assets/1" },
                    { "name": "console-build.tar.gz.sha256", "url": "https://api.github.com/repos/example/console/releases/assets/2" },
                ],
            })
        })
        .collect()
}

#[laravel::test]
async fn a_newer_console_build_is_offered(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    console_on("build-aaaaaaaaaaaa").await?;
    let http = client::fake()
        .with(
            "api.github.com/repos/example/console/releases*",
            console_releases(&["build-aaaaaaaaaaaa", "build-bbbbbbbbbbbb"]),
        )
        .with("*", 200);

    for _ in 0..2 {
        app.get("/").acting_as(&user).await.assert_ok().assert_inertia().equals(
            "console_update",
            json!({ "build": "build-bbbbbbbbbbbb", "auto_deploy": false, "branch": "main" }),
        );
    }

    // Asked GitHub once, with no sign-in, and reused the answer for the second page load.
    let asked: Vec<_> = http
        .sent()
        .into_iter()
        .filter(|request| request.url().contains("/repos/example/console/releases"))
        .collect();
    assert_eq!(asked.len(), 1);
    assert!(asked[0].header("authorization").is_none());

    Ok(())
}

#[laravel::test]
async fn nothing_is_offered_when_the_console_is_current(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    console_on("build-bbbbbbbbbbbb").await?;
    let _http = client::fake()
        .with(
            "api.github.com/repos/example/console/releases*",
            console_releases(&["build-aaaaaaaaaaaa", "build-bbbbbbbbbbbb"]),
        )
        .with("*", 200);

    app.get("/")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("console_update", json!(null));

    Ok(())
}

#[laravel::test]
async fn the_offer_says_when_the_console_deploys_by_itself(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let mut console = console_on("build-aaaaaaaaaaaa").await?;
    laravel::model::update!(console { auto_deploy: true }).await?;
    let _http = client::fake()
        .with(
            "api.github.com/repos/example/console/releases*",
            console_releases(&["build-aaaaaaaaaaaa", "build-bbbbbbbbbbbb"]),
        )
        .with("*", 200);

    app.get("/")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("console_update.auto_deploy", true);

    Ok(())
}

#[laravel::test]
async fn an_older_build_is_never_offered(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    // A newer Build went live after GitHub's list was read, so the live one isn't in it.
    console_on("build-cccccccccccc").await?;
    let _http = client::fake()
        .with(
            "api.github.com/repos/example/console/releases*",
            console_releases(&["build-aaaaaaaaaaaa", "build-bbbbbbbbbbbb"]),
        )
        .with("*", 200);

    app.get("/")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("console_update", json!(null));

    Ok(())
}

#[laravel::test]
async fn nothing_is_offered_when_github_cant_be_asked(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    console_on("build-aaaaaaaaaaaa").await?;
    let _http = client::fake()
        .with(
            "api.github.com/repos/example/console/releases*",
            client::response().status(403),
        )
        .with("*", 200);

    app.get("/")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("console_update", json!(null));
    assert!(!laravel::cache::has(app::support::console_update::CACHE_KEY).await?);

    Ok(())
}

#[laravel::test]
async fn the_minutely_refresh_doesnt_ask_github(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    console_on("build-aaaaaaaaaaaa").await?;
    let http = client::fake()
        .with(
            "api.github.com/repos/example/console/releases*",
            console_releases(&["build-aaaaaaaaaaaa", "build-bbbbbbbbbbbb"]),
        )
        .with("*", 200);

    app.get("/")
        .acting_as(&user)
        .await
        .assert_inertia()
        .reload_only(&["sites", "server"])
        .await
        .missing("console_update");

    // Only the first page load asked.
    let asked = http
        .sent()
        .iter()
        .filter(|request| request.url().contains("/releases"))
        .count();
    assert_eq!(asked, 1);

    Ok(())
}

#[laravel::test]
async fn update_now_starts_the_update_and_stays_on_the_dashboard(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let console = console_on("build-aaaaaaaaaaaa").await?;
    let queue = queue::fake();
    let _http = client::fake().with("*", 200);

    app.post("/console/update")
        .acting_as(&user)
        .await
        .assert_redirect_to("/");

    queue.assert_pushed_times::<RunDeployment>(1);
    let deployment = Deployment::query().first_or_fail().await?;
    assert_eq!(deployment.site_id, console.id);
    assert_eq!(deployment.kind, DeploymentKind::Deploy);

    app.get("/")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("console_progress.status", "queued");
    app.get("/console/update")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_json(json!({ "status": "queued" }));

    Ok(())
}

#[laravel::test]
async fn a_finished_update_shows_on_the_dashboard_for_a_few_minutes(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let console = console_on("build-bbbbbbbbbbbb").await?;
    let _http = client::fake().with("*", 200);
    let mut finished = create!(Deployment {
        site_id: console.id,
        kind: DeploymentKind::Deploy,
        status: DeploymentStatus::Succeeded,
        build_tag: Some("build-bbbbbbbbbbbb".to_owned()),
        finished_at: Some(Timestamp::now().minus(2.minutes()))
    })
    .await?;

    app.get("/")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("console_progress.status", "succeeded")
        .equals("console_progress.build", "build-bbbbbbbbbbbb");

    laravel::model::update!(finished {
        finished_at: Some(Timestamp::now().minus(11.minutes()))
    })
    .await?;
    app.get("/")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("console_progress", json!(null));
    app.get("/console/update")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_json(json!({ "status": null }));

    Ok(())
}

#[laravel::test]
async fn update_now_does_nothing_when_the_console_runs_the_newest_build(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    console_on("build-bbbbbbbbbbbb").await?;
    let queue = queue::fake();
    let _http = client::fake().with(
        "api.github.com/repos/example/console/releases*",
        console_releases(&["build-aaaaaaaaaaaa", "build-bbbbbbbbbbbb"]),
    );

    app.post("/console/update")
        .acting_as(&user)
        .await
        .assert_redirect_to("/")
        .assert_session_has("status", "The Console already runs the newest Build.");

    queue.assert_not_pushed::<RunDeployment>();
    assert!(Deployment::query().first().await?.is_none());

    Ok(())
}
