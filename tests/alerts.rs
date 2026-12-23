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
    aws_with_iam(sending, true)
}

fn aws_with_iam(sending: u16, may_make_users: bool) -> client::HttpFake {
    client::fake()
        .with(
            "https://sts.amazonaws.com/*",
            "<GetCallerIdentityResult><Account>111122223333</Account></GetCallerIdentityResult>",
        )
        .with("https://iam.amazonaws.com/*", move |request: &Request| {
            if !may_make_users {
                return client::response()
                    .status(403)
                    .body("<Error><Code>AccessDenied</Code><Message>Not authorized.</Message></Error>");
            }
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
        .with("https://route53.amazonaws.com/*", ZONES)
        .with("https://email.us-east-1.amazonaws.com/*", move |request: &Request| {
            let url = request.url().to_string();
            if url.ends_with("/v2/email/outbound-emails") {
                return client::response().status(sending).body(r#"{"message":"Not allowed to send."}"#);
            }
            client::response().body(if url.ends_with("/v2/email/account") {
                r#"{"ProductionAccessEnabled":false,"SendingEnabled":true,"EnforcementStatus":"HEALTHY","SendQuota":{"Max24HourSend":200.0,"SentLast24Hours":170.0}}"#
            } else {
                r#"{"VerifiedForSendingStatus":true,"DkimAttributes":{"Status":"SUCCESS","Tokens":[]}}"#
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

async fn settings() -> laravel::Result<AlertSettings> {
    create!(AlertSettings {
        email: "ada@example.com",
        from_address: "alerts@example.com",
        outside_check_url: "https://checks.example.net/ping".to_owned(),
        needs_permission: false,
    })
    .await
}

#[laravel::test(app = app_with_aws)]
async fn problems_are_emailed_once(_app: Application) -> laravel::Result<()> {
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
async fn saving_gets_ses_ready_and_a_test_can_be_sent(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let _processes = process::fake();
    let http = aws(200);

    app.put("/settings/alerts")
        .acting_as(&user)
        .form([("email", "ada@example.net"), ("outside_check_url", "")])
        .await
        .assert_redirect_to("/settings/alerts");

    let saved = AlertSettings::current().await?.unwrap();
    assert_eq!(saved.from_address, "alerts@example.com");
    assert_eq!(saved.outside_check_url, None);
    // The sandbox needs an address at another domain verified first.
    http.assert_sent(|request| {
        request.method() == "POST"
            && String::from_utf8_lossy(request.body()) == r#"{"EmailIdentity":"ada@example.net"}"#
    });

    // The Console makes its own sender, as a Site's Email does.
    let body = |request: &Request| String::from_utf8_lossy(request.body()).into_owned();
    http.assert_sent(|request| {
        body(request).contains("Action=CreateUser&UserName=cwh3-alerts-console.example.com&Path=%2Fcwh3-sites%2F")
    });
    http.assert_sent(|request| {
        body(request).contains("Action=PutUserPolicy") && body(request).contains("alerts%40example.com")
    });
    assert_eq!(saved.sender_key_id.as_deref(), Some(SENDER_KEY_ID));

    app.post("/settings/alerts/test")
        .acting_as(&user)
        .await
        .assert_redirect_to("/settings/alerts");
    assert_eq!(emails(&http).len(), 1);
    assert_eq!(sent_with_sender(&http), 1);
    assert!(AlertSettings::current().await?.unwrap().tested_at.is_some());

    // Changing only the outside check keeps the sender that works.
    app.put("/settings/alerts")
        .acting_as(&user)
        .form([
            ("email", "ada@example.net"),
            ("outside_check_url", "https://checks.example.net/ping"),
        ])
        .await
        .assert_redirect_to("/settings/alerts");
    let keys_made = http
        .sent()
        .iter()
        .filter(|request| body(request).contains("Action=CreateAccessKey"))
        .count();
    assert_eq!(keys_made, 1);

    // The scheduled checks send with it too, and keep its secret encrypted in their file.
    alerts::run().await?;
    assert_eq!(sent_with_sender(&http), 2);
    assert!(!serde_json::to_string(&alerts::state().await)?.contains(&"s".repeat(40)));

    app.get("/settings/alerts")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("settings/Alerts")
        .equals("is_on", true)
        .equals("is_verified", true)
        .equals("permission_commands", serde_json::Value::Null)
        .equals("email", "ada@example.net");

    app.delete("/settings/alerts")
        .acting_as(&user)
        .await
        .assert_redirect_to("/settings/alerts");
    assert!(AlertSettings::current().await?.is_none());

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn the_outside_check_must_be_an_https_address(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;

    app.put("/settings/alerts")
        .from("/settings/alerts")
        .acting_as(&user)
        .form([("email", "ada@example.com"), ("outside_check_url", "http://127.0.0.1/")])
        .await
        .assert_redirect_back_with_errors(&["outside_check_url"]);
    assert!(AlertSettings::current().await?.is_none());

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn without_the_permission_to_make_a_sender_the_page_gives_the_paste(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let _processes = process::fake();
    let http = aws_with_iam(200, false);

    app.put("/settings/alerts")
        .acting_as(&user)
        .form([("email", "ada@example.com"), ("outside_check_url", "")])
        .await
        .assert_redirect_to("/settings/alerts");
    app.get("/settings/alerts")
        .acting_as(&user)
        .await
        .assert_inertia()
        .has("permission_commands");
    assert!(AlertSettings::current().await?.unwrap().needs_permission);

    // Once pasted, the Console's main key sends, and the page stops asking.
    app.post("/settings/alerts/test").acting_as(&user).await;
    assert_eq!(emails(&http).len(), 1);
    assert!(!AlertSettings::current().await?.unwrap().needs_permission);

    Ok(())
}
