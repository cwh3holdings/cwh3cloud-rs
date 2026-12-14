use app::models::{Site, User};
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
    client::fake()
        .with("api.github.com/*", 200)
        .with("route53.amazonaws.com/*", move |request: &Request| {
            let url = request.url().to_string();
            if request.method() == "POST" {
                "<ChangeResourceRecordSetsResponse><ChangeInfo><Id>/change/C1</Id><Status>PENDING</Status></ChangeInfo></ChangeResourceRecordSetsResponse>".to_owned()
            } else if url.contains("/rrset") {
                records(existing)
            } else {
                ZONES.to_owned()
            }
        })
}

async fn site() -> laravel::Result<Site> {
    create!(Site {
        name: "demo",
        repository: "example/demo",
        domain: "demo.example.com",
        port: 8101
    })
    .await
}

#[laravel::test(app = app_with_aws)]
async fn an_added_domain_gets_an_a_record_in_the_closest_zone(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site().await?;
    let processes = process::fake().with("sudo -n /opt/cwh3/bin/cwh3-site-domains demo *", "");
    let http = route53("");

    app.post("/sites/demo/domains")
        .acting_as(&user)
        .form([("domain", "www.shop.example.com"), ("role", "serve")])
        .await
        .assert_redirect_to("/sites/demo/domains")
        .assert_session_has(
            "status",
            "Domain added. Caddy gets its HTTPS certificate once its DNS points here. \
             Route 53 now points www.shop.example.com here.",
        );

    processes.assert_ran("sudo -n /opt/cwh3/bin/cwh3-site-domains demo serve www.shop.example.com");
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
async fn a_domain_that_points_elsewhere_is_refused(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site().await?;
    let processes = process::fake();
    let http = route53(
        "<ResourceRecordSet><Name>shop.example.com.</Name><Type>CNAME</Type><TTL>300</TTL>\
         <ResourceRecords><ResourceRecord><Value>elsewhere.example.net</Value></ResourceRecord></ResourceRecords>\
         </ResourceRecordSet>",
    );

    app.post("/sites/demo/domains")
        .acting_as(&user)
        .from("/sites/demo/domains")
        .form([("domain", "shop.example.com"), ("role", "serve")])
        .await
        .assert_redirect_back_with_errors(&["domain"]);

    http.assert_sent_count(2);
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
    assert!(!http.sent().iter().any(|request| request.method() == "POST"));

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn a_refusal_from_aws_still_adds_the_domain(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site().await?;
    let _processes = process::fake().with("sudo -n /opt/cwh3/bin/cwh3-site-domains demo *", "");
    let _http = client::fake().with(
        "route53.amazonaws.com/*",
        client::response().status(403).body(
            "<ErrorResponse><Error><Type>Sender</Type><Code>AccessDenied</Code>\
             <Message>Not allowed</Message></Error></ErrorResponse>",
        ),
    );

    app.post("/sites/demo/domains")
        .acting_as(&user)
        .form([("domain", "shop.example.com"), ("role", "redirect")])
        .await
        .assert_redirect_to("/sites/demo/domains")
        .assert_session_has(
            "status",
            "Domain added. Caddy gets its HTTPS certificate once its DNS points here. \
             Route 53 refused the change: Not allowed Add shop.example.com's A record yourself.",
        );

    Ok(())
}

#[laravel::test]
async fn without_an_aws_key_nothing_is_sent_to_aws(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site().await?;
    let _processes = process::fake().with("sudo -n /opt/cwh3/bin/cwh3-site-domains demo *", "");
    let http = client::fake();

    app.post("/sites/demo/domains")
        .acting_as(&user)
        .form([("domain", "shop.example.com"), ("role", "serve")])
        .await
        .assert_redirect_to("/sites/demo/domains");

    http.assert_sent_count(0);

    Ok(())
}
