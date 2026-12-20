//! A Domain's Certificate page shows why it has an HTTPS certificate or not, and the Console
//! notes each answer it gives Caddy's on-demand TLS, which Caddy itself logs only at debug level.

use app::models::{AskAnswer, CertificateAsk, Site, User};
use app::support::caddy;
use laravel::http::client;
use laravel::model::create;
use laravel::process;
use laravel::testing::prelude::*;
use serde_json::json;

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";
const SERVER_IP: &str = "192.0.2.10";

fn app_on_server() -> Application {
    app::testing::configure()
        .with_envs([("SHARED_SERVER_IP", SERVER_IP)])
        .create()
}

async fn demo_site() -> laravel::Result<Site> {
    // An address stands in for a Domain whose DNS points at the server, since tests can't rely
    // on real DNS records.
    create!(Site {
        name: "demo",
        repository: "example/demo",
        domain: SERVER_IP,
        aliases: laravel::db::Json(vec!["demo.example.com".to_owned()]),
        port: 8101
    })
    .await
}

#[laravel::test(app = app_on_server)]
async fn each_answer_caddy_gets_is_noted_once_per_run(app: Application) -> laravel::Result<()> {
    demo_site().await?;

    for _ in 0..3 {
        app.get("/api/caddy/ask?domain=demo.example.com")
            .await
            .assert_status(403);
    }
    app.get(format!("/api/caddy/ask?domain={SERVER_IP}")).await.assert_ok();
    app.get("/api/caddy/ask?domain=unknown.example.com")
        .await
        .assert_status(403);

    let asks = CertificateAsk::recent("demo.example.com", 10).await?;
    assert_eq!(asks.len(), 1);
    assert_eq!(asks[0].answer, AskAnswer::DnsElsewhere);
    assert_eq!(asks[0].times, 3);
    assert_eq!(
        CertificateAsk::recent(SERVER_IP, 10).await?[0].answer,
        AskAnswer::Allowed
    );
    assert_eq!(
        CertificateAsk::recent("unknown.example.com", 10).await?[0].answer,
        AskAnswer::UnknownDomain
    );

    Ok(())
}

#[laravel::test(app = app_on_server)]
async fn the_consoles_own_check_and_outside_requests_arent_noted(app: Application) -> laravel::Result<()> {
    demo_site().await?;

    app.get(format!("/api/caddy/ask?domain={SERVER_IP}&check=1"))
        .await
        .assert_ok();
    app.get(format!("/api/caddy/ask?domain={SERVER_IP}"))
        .header("x-forwarded-for", "203.0.113.7")
        .await
        .assert_status(404);

    assert!(CertificateAsk::recent(SERVER_IP, 10).await?.is_empty());

    Ok(())
}

#[laravel::test(app = app_on_server)]
async fn the_certificate_page_shows_the_checks_the_answers_and_caddys_log(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    demo_site().await?;
    app.get("/api/caddy/ask?domain=demo.example.com")
        .await
        .assert_status(403);
    let _processes = process::fake()
        .with(
            "systemctl show caddy.service *",
            "LoadState=loaded\nActiveState=inactive\nActiveEnterTimestamp=\n",
        )
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-caddy-log",
            concat!(
                r#"{"level":"info","ts":1797181100.0,"logger":"tls.obtain","msg":"acquiring lock","identifier":"other.example.com"}"#,
                "\n",
                r#"{"level":"error","ts":1797181202.0,"logger":"tls.obtain","msg":"could not get certificate from issuer","identifier":"demo.example.com","error":"HTTP 400 urn:ietf:params:acme:error:dns - DNS problem: NXDOMAIN looking up A for demo.example.com"}"#,
                "\n"
            ),
        );

    app.get("/sites/demo/domains/demo.example.com/certificate")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("sites/Certificate")
        .equals("domain", "demo.example.com")
        .equals("role", "serve")
        .equals("caddy_state", "inactive")
        .equals("certificate", json!(null))
        .equals("answer", "dns_elsewhere")
        .equals("dns.points_here", false)
        .equals("asks.0.answer", "dns_elsewhere")
        .equals("asks.0.times", 1)
        .equals("log.0.message", "could not get certificate from issuer")
        .equals("log.0.error", "DNS problem: NXDOMAIN looking up A for demo.example.com")
        .has_count("log", 1);

    Ok(())
}

#[laravel::test(app = app_on_server)]
async fn only_a_sites_own_domains_have_a_certificate_page(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    demo_site().await?;

    app.get("/sites/demo/domains/other.example.com/certificate")
        .acting_as(&user)
        .await
        .assert_status(404);

    Ok(())
}

#[laravel::test(app = app_on_server)]
async fn the_domains_page_shows_each_domains_certificate(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    demo_site().await?;

    app.get("/sites/demo/domains")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("certificates.0.domain", SERVER_IP)
        .equals("certificates.1.domain", "demo.example.com")
        .equals("certificates.1.certificate", json!(null));

    Ok(())
}

#[laravel::test]
async fn the_consoles_check_of_the_ask_route_shows_what_turns_caddy_away(_app: Application) -> laravel::Result<()> {
    let http = client::fake()
        .with("http://127.0.0.1:8001/api/caddy/ask*", client::response().status(400))
        .with("http://127.0.0.1:8002/api/caddy/ask*", client::failed_connection());

    let check = caddy::check_ask("http://127.0.0.1:8001/api/caddy/ask", "demo.example.com").await;
    assert_eq!(check.status, Some(400));
    assert_eq!(check.error, None);
    http.assert_sent(|request| request.url().contains("domain=demo.example.com") && request.url().contains("check=1"));

    let check = caddy::check_ask("http://127.0.0.1:8002/api/caddy/ask", "demo.example.com").await;
    assert_eq!(check.status, None);
    assert!(check.error.is_some());

    // An ask address anywhere else isn't called at all.
    let check = caddy::check_ask("http://example.com/api/caddy/ask", "demo.example.com").await;
    assert_eq!(check.status, None);
    http.assert_sent_count(2);

    Ok(())
}
