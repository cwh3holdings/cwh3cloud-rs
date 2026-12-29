use std::sync::atomic::{AtomicU32, Ordering};

use app::models::{AlertSettings, Site, User};
use app::support::alerts;
use laravel::http::client::{self, Request};
use laravel::model::create;
use laravel::process;
use laravel::testing::prelude::*;

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";
const SENDER_KEY_ID: &str = "AKIAIOSFODNN7EXAMPLE";
const ZONES: &str = "<ListHostedZonesResponse><HostedZones>\
    <HostedZone><Id>/hostedzone/ZPUBLIC</Id><Name>example.com.</Name><Config><PrivateZone>false</PrivateZone></Config></HostedZone>\
    </HostedZones><IsTruncated>false</IsTruncated></ListHostedZonesResponse>";

/// An app whose alert checks keep their state in a file of the test's own.
fn app_with_aws() -> Application {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let state = std::env::temp_dir().join(format!(
        "cwh3-alerts-test-{}-{}.json",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_file(&state);
    app::testing::configure()
        .with_envs([
            ("APP_URL", "https://console.example.com"),
            ("AWS_ACCESS_KEY_ID", "AKIDEXAMPLE"),
            ("AWS_SECRET_ACCESS_KEY", "not-a-real-secret"),
            ("ALERTS_STATE_PATH", state.to_str().unwrap()),
        ])
        .create()
}

/// Fakes SES with example.com already verified and still in its sandbox, and Route 53.
fn aws(sending: u16) -> client::HttpFake {
    aws_with(
        sending,
        r#"{"VerifiedForSendingStatus":true,"DkimAttributes":{"Status":"SUCCESS","Tokens":[]}}"#,
        ZONES,
    )
}

fn aws_with(sending: u16, identity: &'static str, zones: &'static str) -> client::HttpFake {
    with_aws(client::fake(), sending, identity, zones)
}

/// Adds the fakes to ones that go first.
fn with_aws(http: client::HttpFake, sending: u16, identity: &'static str, zones: &'static str) -> client::HttpFake {
    http
        .with(
            "https://sts.amazonaws.com/*",
            "<GetCallerIdentityResult><Account>111122223333</Account></GetCallerIdentityResult>",
        )
        .with("https://iam.amazonaws.com/*", |request: &Request| {
            let is_new_key = String::from_utf8_lossy(request.body()).contains("Action=CreateAccessKey");
            client::response().body(if is_new_key {
                format!(
                    "<AccessKey><AccessKeyId>{SENDER_KEY_ID}</AccessKeyId><SecretAccessKey>{}</SecretAccessKey></AccessKey>",
                    "s".repeat(40)
                )
            } else {
                "<Response/>".to_owned()
            })
        })
        .with("https://route53.amazonaws.com/*", zones)
        .with("https://email.us-east-1.amazonaws.com/*", move |request: &Request| {
            let url = request.url().to_string();
            if url.ends_with("/v2/email/outbound-emails") {
                return client::response().status(sending).body(r#"{"message":"Not allowed to send."}"#);
            }
            client::response().body(if url.ends_with("/v2/email/account") {
                r#"{"ProductionAccessEnabled":false,"SendingEnabled":true,"EnforcementStatus":"HEALTHY","SendQuota":{"Max24HourSend":200.0,"SentLast24Hours":170.0}}"#
            } else {
                identity
            })
        })
        .with("https://checks.example.net/*", "OK")
}

/// The email requests' bodies, in order.
fn emails(http: &client::HttpFake) -> Vec<serde_json::Value> {
    http.sent()
        .iter()
        .filter(|request| request.url().to_string().ends_with("/v2/email/outbound-emails"))
        .map(|request| serde_json::from_slice(request.body()).unwrap())
        .collect()
}

/// How many emails were signed with the sender's own key.
fn sent_with_sender(http: &client::HttpFake) -> usize {
    http.sent()
        .iter()
        .filter(|request| {
            request.url().to_string().ends_with("/v2/email/outbound-emails")
                && request
                    .header("authorization")
                    .is_some_and(|header| header.contains(&format!("Credential={SENDER_KEY_ID}/")))
        })
        .count()
}

fn outside_checks(http: &client::HttpFake) -> usize {
    http.sent()
        .iter()
        .filter(|request| request.url().to_string().contains("checks.example.net"))
        .count()
}

async fn console() -> laravel::Result<Site> {
    create!(Site {
        name: "console",
        repository: "example/console",
        domain: "console.example.com",
        port: 8000,
    })
    .await
}

/// The Console with its Email Service set up.
async fn console_with_email() -> laravel::Result<()> {
    let mut console = console().await?;
    laravel::model::update!(console {
        email_key_id: SENDER_KEY_ID.to_owned(),
        email_secret: "s".repeat(40),
        email_domains: laravel::db::Json(vec!["example.com".to_owned()]),
    })
    .await
    .map(|_| ())
}

async fn settings() -> laravel::Result<AlertSettings> {
    create!(AlertSettings {
        email: "ada@example.com",
        from_address: "alerts@example.com",
        outside_check_url: "https://checks.example.net/ping".to_owned(),
    })
    .await
}

#[laravel::test(app = app_with_aws)]
async fn problems_are_emailed_once(_app: Application) -> laravel::Result<()> {
    console_with_email().await?;
    settings().await?;
    create!(Site {
        name: "demo",
        repository: "example/demo",
        domain: "demo.example.com",
        port: 8101,
    })
    .await?;
    let _processes = process::fake().with(
        "sudo -n /opt/cwh3/bin/cwh3-site-queue demo status",
        "enabled=yes\nworker=active\nwatcher=active\nwaiting=3\nfailed=0\noldest=1200\nfailed_last_hour=0\n",
    );
    let http = aws(200);

    alerts::run().await?;
    alerts::run().await?;

    let sent = emails(&http);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["FromEmailAddress"], "CWH3 Cloud <alerts@example.com>");
    assert_eq!(sent[0]["Destination"]["ToAddresses"][0], "ada@example.com");
    let text = sent[0]["Content"]["Simple"]["Body"]["Text"]["Data"].as_str().unwrap();
    assert!(
        text.contains("demo's queue isn't emptying\nA job has waited 20 minutes to run."),
        "{text}"
    );
    assert!(text.contains("170 of the 200 emails"), "{text}");
    assert!(text.contains("https://console.example.com/sites/demo/queue"));
    assert_eq!(outside_checks(&http), 2);
    assert!(
        alerts::open()
            .await
            .iter()
            .any(|alert| alert.title == "demo's queue isn't emptying")
    );

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn an_email_that_isnt_accepted_is_kept_and_silences_the_outside_check(_app: Application) -> laravel::Result<()> {
    console_with_email().await?;
    settings().await?;
    let _processes = process::fake();
    let http = aws(403);

    alerts::run().await?;
    // Too soon to try again.
    alerts::run().await?;

    assert_eq!(emails(&http).len(), 1);
    assert_eq!(outside_checks(&http), 0);
    let state = alerts::state().await;
    assert!(state.send_error.unwrap().contains("Not allowed to send."));

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn without_settings_problems_only_show_on_the_dashboard(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    laravel::db::query!(
        "INSERT INTO failed_jobs (job_id, connection, queue, payload, error, failed_at) VALUES (1, 'database', 'default', '{{}}', 'Oh no', now())"
    )
    .insert()
    .await?;
    let _processes = process::fake();
    let http = aws(200);

    alerts::run().await?;

    assert!(emails(&http).is_empty());
    let titles: Vec<String> = alerts::open().await.into_iter().map(|alert| alert.title).collect();
    assert!(titles.contains(&"console's jobs are failing".to_owned()), "{titles:?}");
    app.get("/")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .has("alerts.0.title");

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn the_consoles_email_is_set_up_like_a_sites_and_sends_alerts(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    console().await?;
    let processes = process::fake();
    let http = aws(200);

    app.get("/alerts/settings")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("sender.state", "not_set_up");

    // The Console's Services have no Storage or CDN, and Email opens its page.
    app.get("/sites/console")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("service_rows.4.label", "Email (SES)")
        .equals("service_rows.4.state", "Not set up")
        .equals("service_rows.4.href", "/sites/console/email")
        .missing("service_rows.5");

    app.post("/sites/console/email")
        .acting_as(&user)
        .await
        .assert_redirect_to("/sites/console/email");

    let body = |request: &Request| String::from_utf8_lossy(request.body()).into_owned();
    http.assert_sent(|request| {
        body(request).contains("Action=CreateUser&UserName=cwh3-site-console-console.example.com&Path=%2Fcwh3-sites%2F")
    });
    http.assert_sent(|request| {
        body(request).contains("Action=PutUserPolicy") && body(request).contains("%2A%40example.com")
    });
    // The Console's .env, which holds its main AWS key, isn't touched.
    processes.assert_not_ran("sudo -n /opt/cwh3/bin/cwh3-site-email*");
    app.get("/sites/console/email")
        .acting_as(&user)
        .await
        .assert_inertia()
        .component("sites/Email")
        .equals("is_console", true)
        .equals("site.email_status", "succeeded")
        .equals("from_address", "alerts@example.com")
        .missing("site.email_key_id")
        .missing("site.email_secret");

    app.put("/alerts/settings")
        .acting_as(&user)
        .form([
            ("email", "ada@example.com"),
            ("from_domain", "example.com"),
            ("outside_check_url", ""),
        ])
        .await
        .assert_redirect_to("/alerts/settings");
    app.post("/alerts/settings/test")
        .acting_as(&user)
        .await
        .assert_redirect_to("/alerts/settings");
    assert_eq!(sent_with_sender(&http), 1);
    assert!(AlertSettings::current().await?.unwrap().tested_at.is_some());

    // The scheduled checks send with it too, and keep its secret encrypted in their file.
    alerts::run().await?;
    assert_eq!(sent_with_sender(&http), 2);
    assert!(!serde_json::to_string(&alerts::state().await)?.contains(&"s".repeat(40)));

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn the_sandbox_needs_an_address_elsewhere_verified(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    console_with_email().await?;
    let http = aws(200);

    app.put("/alerts/settings")
        .acting_as(&user)
        .form([
            ("email", "ada@example.net"),
            ("from_domain", "example.com"),
            ("outside_check_url", ""),
        ])
        .await
        .assert_redirect_to("/alerts/settings");

    let saved = AlertSettings::current().await?.unwrap();
    assert_eq!(saved.from_address, "alerts@example.com");
    assert_eq!(saved.outside_check_url, None);
    http.assert_sent(|request| {
        request.method() == "POST"
            && String::from_utf8_lossy(request.body()) == r#"{"EmailIdentity":"ada@example.net"}"#
    });
    app.get("/alerts/settings")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("alerts/Settings")
        .equals("is_on", true)
        .equals("sender.state", "ready")
        .equals("email", "ada@example.net");

    app.delete("/alerts/settings")
        .acting_as(&user)
        .await
        .assert_redirect_to("/alerts/settings");
    assert!(AlertSettings::current().await?.is_none());

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn the_outside_check_must_be_an_https_address(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;

    app.put("/alerts/settings")
        .from("/alerts/settings")
        .acting_as(&user)
        .form([
            ("email", "ada@example.com"),
            ("from_domain", "example.com"),
            ("outside_check_url", "http://127.0.0.1/"),
        ])
        .await
        .assert_redirect_back_with_errors(&["outside_check_url"]);
    assert!(AlertSettings::current().await?.is_none());

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn a_site_that_is_offline_isnt_reported_down(_app: Application) -> laravel::Result<()> {
    let _http = client::fake().with("http://127.0.0.1:*", client::response().status(503));
    let _processes = process::fake();
    for (name, port, offline_at) in [("shop", 8101, None), ("demo", 8102, Some(laravel::now()))] {
        create!(Site {
            name: name,
            repository: format!("example/{name}"),
            domain: format!("{name}.example.com"),
            port: port,
            live_release: Some("20261226T190000Z-abc".to_owned()),
            offline_at: offline_at,
        })
        .await?;
    }

    alerts::run().await?;

    let state = alerts::state().await;
    assert!(state.alerts.contains_key("site:shop"));
    assert!(!state.alerts.contains_key("site:demo"));

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn an_unverified_domain_keeps_alerts_off_and_shows_the_records_to_add(app: Application) -> laravel::Result<()> {
    const UNVERIFIED: &str = r#"{"VerifiedForSendingStatus":false,"DkimAttributes":{"Status":"PENDING","Tokens":["tokena","tokenb","tokenc"]}}"#;
    let user = User::factory().with_two_factor(SECRET).create().await?;
    console_with_email().await?;
    // The account's Route 53 has no zone for the domain.
    let _http = aws_with(
        200,
        UNVERIFIED,
        "<ListHostedZonesResponse><HostedZones/><IsTruncated>false</IsTruncated></ListHostedZonesResponse>",
    );

    app.put("/alerts/settings")
        .from("/alerts/settings")
        .acting_as(&user)
        .form([
            ("email", "ada@example.com"),
            ("from_domain", "example.com"),
            ("outside_check_url", ""),
        ])
        .await
        .assert_redirect_back_with_errors(&["from_domain"]);
    assert!(AlertSettings::current().await?.is_none());

    app.get("/alerts/settings")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("from_domain", "example.com")
        .equals("sender.state", "unverified")
        .equals("sender.domain", "example.com")
        .equals("sender.is_in_route53", false)
        .equals("sender.identity.records.2.name", "tokenc._domainkey.example.com")
        .equals("sender.identity.records.2.value", "tokenc.dkim.amazonses.com");
    app.get("/sites/console/email")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("domains.0.is_in_route53", false);

    // Another one starts being verified, but alerts stay off until it is.
    let _processes = process::fake();
    app.put("/alerts/settings")
        .acting_as(&user)
        .form([
            ("email", "ada@example.com"),
            ("from_domain", "Example.net"),
            ("outside_check_url", ""),
        ])
        .await
        .assert_redirect_to("/alerts/settings");
    assert!(AlertSettings::current().await?.is_none());
    app.get("/alerts/settings")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("from_domain", "example.net")
        .equals("sender.state", "unverified")
        .equals("sender.identity.records.0.name", "tokena._domainkey.example.net");

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn the_alerts_page_lists_what_fired_and_says_when_alerts_arent_set_up(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    laravel::db::query!(
        "INSERT INTO failed_jobs (job_id, connection, queue, payload, error, failed_at) VALUES (1, 'database', 'default', '{{}}', 'Oh no', now())"
    )
    .insert()
    .await?;
    let _processes = process::fake();
    let _http = aws(200);
    alerts::run().await?;

    app.get("/alerts")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("alerts/Index")
        .equals("is_on", false)
        .has("open.0.title")
        .has_count("past", 0);

    console_with_email().await?;
    settings().await?;
    app.get("/alerts")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("is_on", true)
        .equals("can_send", true)
        .equals("email", "ada@example.com");
    // Emails sent before the page moved link to the old address.
    app.get("/settings/alerts")
        .acting_as(&user)
        .await
        .assert_redirect_to("/alerts/settings");

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn alerts_can_come_from_another_sites_verified_domain(app: Application) -> laravel::Result<()> {
    const UNVERIFIED: &str =
        r#"{"VerifiedForSendingStatus":false,"DkimAttributes":{"Status":"FAILED","Tokens":["tokena"]}}"#;
    let user = User::factory().with_two_factor(SECRET).create().await?;
    console_with_email().await?;
    settings().await?;
    let mut shop = create!(Site {
        name: "shop",
        repository: "example/shop",
        domain: "shop.example.org",
        port: 8101,
    })
    .await?;
    laravel::model::update!(shop {
        email_domains: laravel::db::Json(vec!["example.org".to_owned()]),
    })
    .await?;
    let _processes = process::fake();
    let http = client::fake()
        .with(
            "https://email.us-east-1.amazonaws.com/v2/email/identities/example.com",
            UNVERIFIED,
        )
        .with(
            "https://email.us-east-1.amazonaws.com/v2/email/identities/example.net",
            UNVERIFIED,
        );
    let http = with_aws(
        http,
        200,
        r#"{"VerifiedForSendingStatus":true,"DkimAttributes":{"Status":"SUCCESS","Tokens":[]}}"#,
        ZONES,
    );

    // Alerts are on, but Amazon SES gave up on their domain: every page says so.
    alerts::run().await?;
    assert_eq!(outside_checks(&http), 0);
    app.get("/")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("alert_status.is_on", true)
        .equals("alert_status.is_failing", true);
    app.get("/alerts/settings")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("from_domain", "example.com")
        .equals("sender.state", "unverified")
        .equals("verified_domains.0", "example.org")
        .missing("verified_domains.1");

    app.put("/alerts/settings")
        .acting_as(&user)
        .form([
            ("email", "ada@example.com"),
            ("from_domain", "example.org"),
            ("outside_check_url", ""),
        ])
        .await
        .assert_redirect_to("/alerts/settings");

    // Its key may now send from the new domain, and only from that.
    http.assert_sent(|request| {
        let body = String::from_utf8_lossy(request.body()).into_owned();
        body.contains("Action=PutUserPolicy")
            && body.contains("%2A%40example.org")
            && !body.contains("%2A%40example.com")
    });
    assert_eq!(
        AlertSettings::current().await?.unwrap().from_address,
        "alerts@example.org"
    );
    // The left menu stops saying that alerts don't work right away, before the next checks.
    app.get("/")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("alert_status.is_failing", false);
    alerts::run().await?;
    app.get("/alerts/settings")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("from_domain", "example.org")
        .equals("sender.state", "ready")
        .equals("alert_status.is_failing", false);

    // Alerts that work aren't switched to a domain that can't send yet.
    app.put("/alerts/settings")
        .from("/alerts/settings")
        .acting_as(&user)
        .form([
            ("email", "ada@example.com"),
            ("from_domain", "example.net"),
            ("outside_check_url", ""),
        ])
        .await
        .assert_redirect_back_with_errors(&["from_domain"]);
    app.put("/alerts/settings")
        .from("/alerts/settings")
        .acting_as(&user)
        .form([
            ("email", "ada@example.com"),
            ("from_domain", "not a/domain"),
            ("outside_check_url", ""),
        ])
        .await
        .assert_redirect_back_with_errors(&["from_domain"]);
    assert_eq!(
        AlertSettings::current().await?.unwrap().from_address,
        "alerts@example.org"
    );

    Ok(())
}
