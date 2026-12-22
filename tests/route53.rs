use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use app::models::{Deployment, DeploymentKind, DeploymentStatus, SetupStatus, Site, User};
use app::testing::fake_repository;
use laravel::http::client::{self, Request};
use laravel::model::create;
use laravel::process;
use laravel::testing::prelude::*;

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

const ZONES: &str = "<ListHostedZonesResponse><HostedZones>\
    <HostedZone><Id>/hostedzone/ZPUBLIC</Id><Name>example.com.</Name><Config><PrivateZone>false</PrivateZone></Config></HostedZone>\
    <HostedZone><Id>/hostedzone/ZSHOP</Id><Name>shop.example.com.</Name><Config><PrivateZone>false</PrivateZone></Config></HostedZone>\
    <HostedZone><Id>/hostedzone/ZPRIVATE</Id><Name>www.shop.example.com.</Name><Config><PrivateZone>true</PrivateZone></Config></HostedZone>\
    </HostedZones><IsTruncated>false</IsTruncated></ListHostedZonesResponse>";

fn records(xml_sets: &str) -> String {
    format!(
        "<ListResourceRecordSetsResponse><ResourceRecordSets>{xml_sets}</ResourceRecordSets>\
         <IsTruncated>false</IsTruncated></ListResourceRecordSetsResponse>"
    )
}

/// Fakes Route 53 with `existing` record sets at every name.
fn route53(existing: &'static str) -> client::HttpFake {
    fake_repository(false, true)
        .with("route53.amazonaws.com/*", move |request: &Request| {
            let url = request.url().to_string();
            if request.method() == "POST" {
                "<ChangeResourceRecordSetsResponse><ChangeInfo><Id>/change/C1</Id><Status>PENDING</Status></ChangeInfo></ChangeResourceRecordSetsResponse>".to_owned()
            } else if url.contains("/change/") {
                "<GetChangeResponse><ChangeInfo><Id>/change/C1</Id><Status>INSYNC</Status></ChangeInfo></GetChangeResponse>".to_owned()
            } else if url.contains("/rrset") {
                records(existing)
            } else {
                ZONES.to_owned()
            }
        })
}

/// A Site that has been deployed before, so changing its Domains doesn't deploy it again.
async fn site() -> laravel::Result<Site> {
    let site = create!(Site {
        name: "demo",
        repository: "example/demo",
        domain: "demo.example.com",
        port: 8101
    })
    .await?;
    create!(Deployment {
        site_id: site.id,
        kind: DeploymentKind::Deploy,
        status: DeploymentStatus::Succeeded,
    })
    .await?;
    Ok(site)
}

async fn reload() -> laravel::Result<Site> {
    Site::query().filter(Site::name.eq("demo")).first_or_fail().await
}

fn scripts() -> process::ProcessFake {
    process::fake().with("sudo -n /opt/cwh3/bin/cwh3-site-create *", "port=8101\n")
}

async fn add_domain(app: &Application, user: &User, domain: &str, role: &str) {
    app.post("/sites/demo/domains")
        .acting_as(user)
        .form([("domain", domain), ("role", role)])
        .await
        .assert_redirect_to("/sites/demo/domains");
}

#[laravel::test(app = app_with_aws)]
async fn an_added_domain_gets_an_a_record_in_the_closest_zone(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site().await?;
    let processes = scripts();
    let http = route53("");

    add_domain(&app, &user, "www.shop.example.com", "serve").await;

    let site = reload().await?;
    assert_eq!(site.setup_status, Some(SetupStatus::Succeeded));
    assert!(
        site.setup_output
            .contains("Route 53 now points www.shop.example.com here, and all of its DNS servers have the record.")
    );
    processes
        .assert_ran("sudo -n /opt/cwh3/bin/cwh3-site-domains demo main demo.example.com serve www.shop.example.com");
    http.assert_sent(|request| {
        request.method() == "GET" && request.url() == "https://route53.amazonaws.com/2013-04-01/change/C1"
    });
    http.assert_sent(|request| {
        let body = String::from_utf8_lossy(request.body());
        request.method() == "POST"
            && request.url() == "https://route53.amazonaws.com/2013-04-01/hostedzone/ZSHOP/rrset"
            && body.contains("<Action>CREATE</Action>")
            && body.contains("<Name>www.shop.example.com.</Name><Type>A</Type><TTL>300</TTL>")
            && body.contains(&format!("<Value>{SERVER_IP}</Value>"))
            && request
                .header("authorization")
                .is_some_and(|value| value.starts_with("AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/"))
    });

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn a_domain_that_points_elsewhere_fails_the_setup(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site().await?;
    let processes = scripts();
    let http = route53(
        "<ResourceRecordSet><Name>shop.example.com.</Name><Type>CNAME</Type><TTL>300</TTL>\
         <ResourceRecords><ResourceRecord><Value>elsewhere.example.net</Value></ResourceRecord></ResourceRecords>\
         </ResourceRecordSet>",
    );

    add_domain(&app, &user, "shop.example.com", "serve").await;

    let site = reload().await?;
    assert_eq!(site.setup_status, Some(SetupStatus::Failed));
    assert!(site.setup_output.contains("pointing at elsewhere.example.net"));
    // The main Domain still gets its record; the one in use is left alone.
    assert!(!http.sent().iter().any(|request| {
        request.method() == "POST" && String::from_utf8_lossy(request.body()).contains("<Name>shop.example.com.</Name>")
    }));
    processes.assert_nothing_ran();

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn a_domain_already_pointed_here_is_left_as_it_is(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let _processes = process::fake().with("sudo -n /opt/cwh3/bin/cwh3-site-create *", "port=8102\n");
    let http = route53(
        "<ResourceRecordSet><Name>demo.example.com.</Name><Type>A</Type><TTL>300</TTL>\
         <ResourceRecords><ResourceRecord><Value>192.0.2.10</Value></ResourceRecord></ResourceRecords>\
         </ResourceRecordSet>",
    );

    app.post("/sites")
        .acting_as(&user)
        .from("/sites/create")
        .form([
            ("name", "demo"),
            ("kind", "rust"),
            ("repository", "example/demo"),
            ("branch", "main"),
            ("domain", "demo.example.com"),
        ])
        .await
        .assert_redirect_to("/sites/demo");

    let site = Site::query().filter(Site::name.eq("demo")).first_or_fail().await?;
    assert!(
        site.setup_output
            .contains("Route 53 already points demo.example.com here.")
    );

    http.assert_sent(|request| request.url().contains("/hostedzone/ZPUBLIC/rrset?"));
    http.assert_not_sent(|request| request.method() == "POST" && request.url().contains("route53.amazonaws.com"));

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn a_refusal_from_aws_still_adds_the_domain(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site().await?;
    let processes = scripts();
    let _http = client::fake().with(
        "route53.amazonaws.com/*",
        client::response().status(403).body(
            "<ErrorResponse><Error><Type>Sender</Type><Code>AccessDenied</Code>\
             <Message>Not allowed</Message></Error></ErrorResponse>",
        ),
    );

    add_domain(&app, &user, "shop.example.com", "redirect").await;

    let site = reload().await?;
    assert_eq!(site.setup_status, Some(SetupStatus::Succeeded));
    assert!(
        site.setup_output
            .contains("Route 53 refused the request: Not allowed Add shop.example.com's A record yourself.")
    );
    processes
        .assert_ran("sudo -n /opt/cwh3/bin/cwh3-site-domains demo main demo.example.com redirect shop.example.com");

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn a_record_that_cannot_be_confirmed_live_is_still_added(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site().await?;
    let processes = scripts();
    let _http = client::fake()
        .with(
            "route53.amazonaws.com/2013-04-01/change/*",
            client::response().status(403).body(
                "<ErrorResponse><Error><Code>AccessDenied</Code><Message>No GetChange</Message></Error></ErrorResponse>",
            ),
        )
        .with("route53.amazonaws.com/*", |request: &Request| {
            if request.method() == "POST" {
                "<ChangeResourceRecordSetsResponse><ChangeInfo><Id>/change/C1</Id></ChangeInfo></ChangeResourceRecordSetsResponse>".to_owned()
            } else if request.url().contains("/rrset") {
                records("")
            } else {
                ZONES.to_owned()
            }
        });

    add_domain(&app, &user, "shop.example.com", "redirect").await;

    let site = reload().await?;
    assert!(site.setup_output.contains(
        "Route 53 now points shop.example.com here. Route 53 couldn't say whether the record has spread \
         (Route 53 refused the request: No GetChange). So the first HTTPS certificate request may fail; \
         Caddy tries again by itself, waiting longer each time."
    ));
    processes
        .assert_ran("sudo -n /opt/cwh3/bin/cwh3-site-domains demo main demo.example.com redirect shop.example.com");

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn caddy_waits_until_every_route53_server_has_the_record(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site().await?;
    let processes = scripts();
    let checks = Arc::new(AtomicUsize::new(0));
    let counted = checks.clone();
    let _http = client::fake().with("route53.amazonaws.com/*", move |request: &Request| {
        if request.method() == "POST" {
            "<ChangeResourceRecordSetsResponse><ChangeInfo><Id>/change/C1</Id></ChangeInfo></ChangeResourceRecordSetsResponse>".to_owned()
        } else if request.url().contains("/change/") {
            let status = if counted.fetch_add(1, Ordering::SeqCst) == 0 { "PENDING" } else { "INSYNC" };
            format!("<GetChangeResponse><ChangeInfo><Status>{status}</Status></ChangeInfo></GetChangeResponse>")
        } else if request.url().contains("/rrset") {
            records("")
        } else {
            ZONES.to_owned()
        }
    });

    add_domain(&app, &user, "shop.example.com", "redirect").await;

    // The main Domain's record is PENDING once, then INSYNC; the new one is INSYNC at once.
    assert_eq!(checks.load(Ordering::SeqCst), 3);
    assert!(
        reload()
            .await?
            .setup_output
            .contains("all of its DNS servers have the record")
    );
    processes
        .assert_ran("sudo -n /opt/cwh3/bin/cwh3-site-domains demo main demo.example.com redirect shop.example.com");

    Ok(())
}

#[laravel::test]
async fn without_an_aws_key_nothing_is_sent_to_aws(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site().await?;
    let _processes = scripts();
    let http = client::fake();

    add_domain(&app, &user, "shop.example.com", "serve").await;

    http.assert_sent_count(0);

    Ok(())
}
