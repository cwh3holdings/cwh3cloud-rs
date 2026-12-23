//! While a Domain is on its way, the pages that show it say which step it is at and ask again by
//! themselves, without getting in the way: it isn't looked up before its DNS record is there, and
//! Caddy isn't made to ask Let's Encrypt again right after a refusal.

use app::models::{DnsOutcome, SetupStatus, Site, User};
use app::testing::fake_repository;
use laravel::http::client::{self, Request};
use laravel::model::create;
use laravel::process;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::json;

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";
const SERVER_IP: &str = "192.0.2.10";

fn app_with_aws() -> Application {
    app::testing::configure()
        .with_envs([
            ("AWS_ACCESS_KEY_ID", "AKIDEXAMPLE"),
            ("AWS_SECRET_ACCESS_KEY", "not-a-real-secret"),
            ("SHARED_SERVER_IP", SERVER_IP),
        ])
        .create()
}

/// A Site whose main Domain is `domain`. An address stands in for a Domain whose DNS points at the
/// server, since tests can't rely on real DNS records.
async fn site(domain: &str, setup: SetupStatus) -> laravel::Result<Site> {
    create!(Site {
        name: "demo",
        repository: "example/demo",
        domain: domain,
        live_release: Some("20261222000000-0123456789ab".to_owned()),
        setup_status: Some(setup),
        port: 8101
    })
    .await
}

#[laravel::test(app = app_with_aws)]
async fn a_new_domain_isnt_looked_up_before_its_record_is_there(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site("new.example.com", SetupStatus::Queued).await?;
    let http = client::fake().with("*", 200);

    app.get("/sites/demo")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("domain_statuses.0.stage", "adding_record")
        .equals("domain_statuses.0.tone", "progress")
        .equals("domain_statuses.0.check_again", 3)
        // The sidebar would make the browser look it up, for the Site's favicon.
        .equals("sidebar_sites.0.domain", "");
    app.get("/")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("sites.0.domains.0.stage", "adding_record");

    assert!(
        !http
            .sent()
            .iter()
            .any(|request| request.url().contains("new.example.com"))
    );

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn setup_keeps_what_happened_to_each_domains_record(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site("demo.example.com", SetupStatus::Failed).await?;
    let _scripts = process::fake()
        .with("sudo -n /opt/cwh3/bin/cwh3-site-create *", "port=8101\n")
        .with("sudo -n /opt/cwh3/bin/cwh3-site-domains *", process::result());
    let _http = fake_repository(false, true).with("route53.amazonaws.com/*", |request: &Request| {
        if request.url().contains("/rrset") {
            "<ListResourceRecordSetsResponse><ResourceRecordSets></ResourceRecordSets><IsTruncated>false</IsTruncated><ChangeInfo><Id>/change/C1</Id></ChangeInfo></ListResourceRecordSetsResponse>"
        } else if request.url().contains("/change/") {
            "<GetChangeResponse><ChangeInfo><Status>INSYNC</Status></ChangeInfo></GetChangeResponse>"
        } else {
            "<ListHostedZonesResponse><HostedZones><HostedZone><Id>/hostedzone/Z1</Id><Name>example.com.</Name></HostedZone></HostedZones><IsTruncated>false</IsTruncated></ListHostedZonesResponse>"
        }
    });

    app.post("/sites/demo/setup").acting_as(&user).await;

    let site = Site::query().filter(Site::name.eq("demo")).first_or_fail().await?;
    assert_eq!(site.dns_notes.0["demo.example.com"].outcome, DnsOutcome::Added);

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn a_refused_certificate_isnt_asked_for_again_by_watching(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site(SERVER_IP, SetupStatus::Succeeded).await?;
    let now = Timestamp::now().as_second();
    let _processes = process::fake().with(
        "sudo -n /opt/cwh3/bin/cwh3-caddy-log",
        format!(
            "{}\n{}\n",
            json!({"level": "info", "ts": now - 20, "logger": "tls.obtain", "msg": "obtaining certificate", "identifier": SERVER_IP}),
            json!({"level": "error", "ts": now - 10, "logger": "tls.obtain", "msg": "could not get certificate from issuer", "identifier": SERVER_IP, "error": "CAA record forbids issuance"}),
        ),
    );
    let http = client::fake().with("*", 200);

    app.get("/sites/demo/domains/progress")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_json_fragment(json!({ "stage": "certificate_failed" }))
        .assert_json_fragment(json!({ "tone": "error" }))
        .assert_see("CAA record forbids issuance");

    assert!(http.sent().is_empty());

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn a_working_domain_is_settled(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site("ready.example.com", SetupStatus::Succeeded).await?;
    let _http = client::fake().with("https://ready.example.com/up", 200);

    app.get("/sites/demo/domains/progress")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_json_fragment(json!({ "stage": "answering" }))
        .assert_json_fragment(json!({ "check_again": null }));

    Ok(())
}
