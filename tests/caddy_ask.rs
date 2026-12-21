//! Caddy asks /api/caddy/ask before it gets a Domain a certificate, and gets a yes only for a
//! Site's Domain whose DNS points at this server.

use app::models::Site;
use laravel::model::create;
use laravel::testing::prelude::*;

const SERVER_IP: &str = "192.0.2.10";

fn app_on_server() -> Application {
    app::testing::configure()
        .with_envs([("SHARED_SERVER_IP", SERVER_IP)])
        .create()
}

#[laravel::test(app = app_on_server)]
async fn caddy_may_get_a_certificate_for_a_domain_that_points_here(app: Application) -> laravel::Result<()> {
    // An address stands in for a Domain whose DNS points at the server, since tests can't
    // rely on real DNS records.
    create!(Site {
        name: "demo",
        repository: "example/demo",
        domain: SERVER_IP,
        port: 8101
    })
    .await?;

    app.get(format!("/api/caddy/ask?domain={SERVER_IP}")).await.assert_ok();

    Ok(())
}

#[laravel::test(app = app_on_server)]
async fn a_domain_that_points_elsewhere_waits_for_its_certificate(app: Application) -> laravel::Result<()> {
    create!(Site {
        name: "demo",
        repository: "example/demo",
        domain: "demo.example.com",
        redirect_domains: laravel::db::Json(vec!["198.51.100.7".to_owned()]),
        port: 8101
    })
    .await?;

    app.get("/api/caddy/ask?domain=demo.example.com")
        .await
        .assert_status(403);
    app.get("/api/caddy/ask?domain=198.51.100.7").await.assert_status(403);

    Ok(())
}

#[laravel::test(app = app_on_server)]
async fn only_a_sites_domains_get_certificates(app: Application) -> laravel::Result<()> {
    app.get(format!("/api/caddy/ask?domain={SERVER_IP}"))
        .await
        .assert_status(403);
    app.get("/api/caddy/ask").await.assert_status(403);

    Ok(())
}

#[laravel::test(app = app_on_server)]
async fn the_question_cant_be_asked_through_the_consoles_own_domain(app: Application) -> laravel::Result<()> {
    create!(Site {
        name: "demo",
        repository: "example/demo",
        domain: SERVER_IP,
        port: 8101
    })
    .await?;

    app.get(format!("/api/caddy/ask?domain={SERVER_IP}"))
        .header("x-forwarded-for", "203.0.113.7")
        .await
        .assert_status(404);
    app.get(format!("/api/caddy/ask?domain={SERVER_IP}"))
        .with_ip([203, 0, 113, 7])
        .await
        .assert_status(404);

    Ok(())
}

/// The Console as it runs on the server: in production, where Laravel turns away a request whose
/// host it doesn't trust. The database isn't refreshed, which only `testing` allows, so these tests
/// ask without a domain, which the Console answers before it reads any Site.
fn app_in_production() -> Application {
    app::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("APP_ENV", "production"),
            ("APP_URL", "https://console.example.com"),
            ("SESSION_DRIVER", "memory"),
            ("CACHE_STORE", "memory"),
        ])
        .create()
}

#[laravel::test(app = app_in_production)]
async fn caddy_gets_past_the_host_check_in_production(app: Application) -> laravel::Result<()> {
    // Caddy asks straight at the Console's port, so the host is 127.0.0.1, not the Console's
    // domain. A 403 is the Console's own answer; 400 would be the host check turning Caddy away.
    app.get("/api/caddy/ask")
        .header("host", "127.0.0.1:8001")
        .await
        .assert_status(403);

    Ok(())
}

#[laravel::test(app = app_in_production)]
async fn other_hosts_are_still_turned_away_in_production(app: Application) -> laravel::Result<()> {
    app.get("/api/caddy/ask")
        .header("host", "console.example.com")
        .await
        .assert_status(403);
    app.get("/api/caddy/ask")
        .header("host", "www.console.example.com")
        .await
        .assert_status(403);
    app.get("/api/caddy/ask")
        .header("host", "evil.example.net")
        .await
        .assert_status(400);
    app.get("/api/caddy/ask")
        .header("host", "203.0.113.7:8001")
        .await
        .assert_status(400);

    Ok(())
}

#[laravel::test(app = app_in_production)]
async fn only_caddys_check_may_name_127_0_0_1_in_production(app: Application) -> laravel::Result<()> {
    app.get("/login")
        .header("host", "127.0.0.1:8001")
        .await
        .assert_status(400);
    app.get("/mcp")
        .header("host", "127.0.0.1:8001")
        .await
        .assert_status(400);
    app.get("/api/caddy/ask")
        .header("host", "127.0.0.1:8001")
        .header("x-forwarded-host", "evil.example.net")
        .await
        .assert_status(400);

    Ok(())
}
