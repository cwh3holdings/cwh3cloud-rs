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
