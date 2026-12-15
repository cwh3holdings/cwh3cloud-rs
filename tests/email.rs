use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use app::models::{SetupStatus, Site, User};
use laravel::http::client::{self, Request};
use laravel::model::create;
use laravel::process::{self, Invocation};
use laravel::testing::prelude::*;

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";
const ACCOUNT: &str = "111122223333";
const NEW_KEY_ID: &str = "AKIAIOSFODNN7EXAMPLE";
const NEW_KEY_SECRET: &str = "wJalrXUtnFEMIK7MDENGbPxRfiCYEXAMPLEKEYAB";

fn app_with_aws() -> Application {
    app::testing::configure()
        .with_envs([
            ("APP_URL", "https://console.example.com"),
            ("AWS_ACCESS_KEY_ID", "AKIDEXAMPLE"),
            ("AWS_SECRET_ACCESS_KEY", "not-a-real-secret"),
        ])
        .create()
}

const ZONES: &str = "<ListHostedZonesResponse><HostedZones>\
    <HostedZone><Id>/hostedzone/ZPUBLIC</Id><Name>example.com.</Name><Config><PrivateZone>false</PrivateZone></Config></HostedZone>\
    </HostedZones><IsTruncated>false</IsTruncated></ListHostedZonesResponse>";

/// What already exists in AWS before the setup runs.
#[derive(Clone, Copy)]
struct Existing {
    /// The console that made the Site's IAM user, or `None` when there is no such user.
    user: Option<&'static str>,
    /// A record already at every name in Route 53, such as a CNAME somewhere else.
    record: &'static str,
}

fn error(status: u16, code: &str) -> client::FakeResponse {
    client::response()
        .status(status)
        .body(format!("<Error><Code>{code}</Code><Message>{code}</Message></Error>"))
}

/// Fakes STS, IAM, SES and Route 53 for the demo Site, whose domain isn't in SES yet.
fn aws(existing: Existing) -> client::HttpFake {
    let added = Arc::new(AtomicBool::new(false));
    client::fake()
        .with("https://sts.amazonaws.com/*", format!(
            "<GetCallerIdentityResponse><GetCallerIdentityResult><Account>{ACCOUNT}</Account></GetCallerIdentityResult></GetCallerIdentityResponse>"
        ))
        .with("https://iam.amazonaws.com/*", move |request: &Request| {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            if body.contains("Action=CreateUser") {
                return match existing.user {
                    None => client::response().body("<CreateUserResponse/>"),
                    Some(_) => error(409, "EntityAlreadyExists"),
                };
            }
            if body.contains("Action=ListUserTags") {
                let owner = existing.user.unwrap_or_default();
                return client::response().body(format!(
                    "<ListUserTagsResponse><ListUserTagsResult><Tags><member><Key>cwh3-console</Key><Value>{owner}</Value></member></Tags></ListUserTagsResult></ListUserTagsResponse>"
                ));
            }
            if body.contains("Action=ListAccessKeys") {
                return client::response().body("<ListAccessKeysResponse><ListAccessKeysResult><AccessKeyMetadata/></ListAccessKeysResult></ListAccessKeysResponse>");
            }
            if body.contains("Action=CreateAccessKey") {
                return client::response().body(format!(
                    "<CreateAccessKeyResponse><CreateAccessKeyResult><AccessKey><AccessKeyId>{NEW_KEY_ID}</AccessKeyId>\
                     <SecretAccessKey>{NEW_KEY_SECRET}</SecretAccessKey></AccessKey></CreateAccessKeyResult></CreateAccessKeyResponse>"
                ));
            }
            client::response().body("<Response/>")
        })
        .with("https://email.us-east-1.amazonaws.com/*", move |request: &Request| {
            let url = request.url().to_string();
            if url.ends_with("/v2/email/account") {
                return client::response()
                    .body(r#"{"ProductionAccessEnabled":false,"SendQuota":{"Max24HourSend":200.0}}"#);
            }
            if request.method() == "POST" {
                added.store(true, Ordering::SeqCst);
                return client::response().body("{}");
            }
            if added.load(Ordering::SeqCst) {
                client::response().body(
                    r#"{"VerifiedForSendingStatus":false,"DkimAttributes":{"Status":"PENDING","Tokens":["tokena","tokenb","tokenc"]}}"#,
                )
            } else {
                client::response()
                    .status(404)
                    .header("x-amzn-errortype", "NotFoundException:http://internal.amazon.com/")
                    .body(r#"{"message":"Email identity example.com does not exist."}"#)
            }
        })
        .with("https://route53.amazonaws.com/*", move |request: &Request| {
            let url = request.url().to_string();
            if request.method() == "POST" {
                "<ChangeResourceRecordSetsResponse><ChangeInfo><Id>/change/C1</Id><Status>PENDING</Status></ChangeInfo></ChangeResourceRecordSetsResponse>".to_owned()
            } else if url.contains("/change/") {
                "<GetChangeResponse><ChangeInfo><Id>/change/C1</Id><Status>INSYNC</Status></ChangeInfo></GetChangeResponse>".to_owned()
            } else if url.contains("/rrset") {
                format!(
                    "<ListResourceRecordSetsResponse><ResourceRecordSets>{}</ResourceRecordSets><IsTruncated>false</IsTruncated></ListResourceRecordSetsResponse>",
                    existing.record
                )
            } else {
                ZONES.to_owned()
            }
        })
}

fn script() -> process::ProcessFake {
    process::fake().with("sudo -n /opt/cwh3/bin/cwh3-site-email *", "Set MAIL_MAILER=ses.\n")
}

async fn site() -> laravel::Result<Site> {
    create!(Site {
        name: "demo",
        repository: "example/demo",
        domain: "www.example.com",
        aliases: laravel::db::Json(vec!["api.example.com".to_owned()]),
        port: 8101,
        setup_status: Some(SetupStatus::Succeeded),
    })
    .await
}

async fn reload() -> laravel::Result<Site> {
    Site::query().filter(Site::name.eq("demo")).first_or_fail().await
}

async fn set_up(app: &Application) -> laravel::Result<Site> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    app.post("/sites/demo/email")
        .acting_as(&user)
        .await
        .assert_redirect_to("/sites/demo/email");
    reload().await
}

fn sent(http: &client::HttpFake, needle: &str) -> bool {
    http.sent()
        .iter()
        .any(|request| String::from_utf8_lossy(request.body()).contains(needle))
}

#[laravel::test(app = app_with_aws)]
async fn email_verifies_the_zone_adds_dkim_records_and_writes_the_key(app: Application) -> laravel::Result<()> {
    site().await?;
    let processes = script();
    let http = aws(Existing { user: None, record: "" });

    let site = set_up(&app).await?;

    assert_eq!(site.email_status, Some(SetupStatus::Succeeded), "{}", site.email_output);
    assert_eq!(site.email_domains.0, vec!["example.com".to_owned()]);
    assert!(site.email_output.contains("Added example.com to Amazon SES."));
    http.assert_sent(|request| {
        request.method() == "POST"
            && request.url().to_string().ends_with("/v2/email/identities")
            && String::from_utf8_lossy(request.body()) == r#"{"EmailIdentity":"example.com"}"#
    });
    for token in ["tokena", "tokenb", "tokenc"] {
        assert!(
            sent(
                &http,
                &format!(
                    "<Action>CREATE</Action><ResourceRecordSet><Name>{token}._domainkey.example.com.</Name><Type>CNAME</Type>"
                )
            ),
            "no CNAME for {token}"
        );
    }
    http.assert_sent(|request| {
        let body = String::from_utf8_lossy(request.body());
        body.contains("Action=PutUserPolicy")
            && body.contains("PolicyName=cwh3-site-email")
            && body.contains("identity%2Fexample.com")
            && body.contains("identity%2F%2A%40example.com")
    });
    processes.assert_ran_where(|process: &Invocation| {
        process.command() == "sudo -n /opt/cwh3/bin/cwh3-site-email demo noreply@example.com example.com"
            && process
                .input()
                .is_some_and(|input| input == format!("{NEW_KEY_ID}\n{NEW_KEY_SECRET}\n").as_bytes())
    });

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn a_dkim_name_with_another_record_stops_the_setup(app: Application) -> laravel::Result<()> {
    site().await?;
    let processes = script();
    let http = aws(Existing {
        user: None,
        record: "<ResourceRecordSet><Name>tokena._domainkey.example.com.</Name><Type>CNAME</Type>\
                 <ResourceRecords><ResourceRecord><Value>elsewhere.example.net</Value></ResourceRecord></ResourceRecords></ResourceRecordSet>",
    });

    let site = set_up(&app).await?;

    assert_eq!(site.email_status, Some(SetupStatus::Failed));
    assert!(
        site.email_output
            .contains("tokena._domainkey.example.com already has a CNAME record in Route 53")
    );
    assert!(!sent(&http, "<Action>CREATE</Action>"));
    assert!(!sent(&http, "Action=PutUserPolicy") && !sent(&http, "Action=CreateAccessKey"));
    processes.assert_nothing_ran();

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn an_iam_user_another_console_made_is_left_alone(app: Application) -> laravel::Result<()> {
    site().await?;
    let processes = script();
    let http = aws(Existing {
        user: Some("other.example.net"),
        record: "",
    });

    let site = set_up(&app).await?;

    assert_eq!(site.email_status, Some(SetupStatus::Failed));
    assert!(
        site.email_output
            .contains("An IAM user called cwh3-site-demo already exists, but this Console didn't make it")
    );
    assert!(
        !http
            .sent()
            .iter()
            .any(|request| request.method() == "POST" && request.url().to_string().contains("email.us-east-1"))
    );
    assert!(!sent(&http, "<Action>CREATE</Action>") && !sent(&http, "Action=PutUserPolicy"));
    processes.assert_nothing_ran();

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn the_page_shows_the_sandbox_and_each_domains_records(app: Application) -> laravel::Result<()> {
    site().await?;
    let _processes = script();
    let _http = aws(Existing { user: None, record: "" });
    set_up(&app).await?;
    let user = User::factory().with_two_factor("JBSWY3DPEHPK3PXQ").create().await?;

    app.get("/sites/demo/email")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("sites/Email")
        .equals("from_address", "noreply@example.com")
        .equals("account.production", false)
        .equals("account.max_per_day", 200)
        .equals("domains.0.domain", "example.com")
        .equals("domains.0.identity.records.0.value", "tokena.dkim.amazonses.com");

    Ok(())
}

fn app_without_aws() -> Application {
    app::testing::configure()
        .with_envs([("AWS_ACCESS_KEY_ID", ""), ("AWS_SECRET_ACCESS_KEY", "")])
        .create()
}

#[laravel::test(app = app_without_aws)]
async fn email_needs_the_consoles_aws_key(app: Application) -> laravel::Result<()> {
    site().await?;
    let processes = process::fake();
    let http = client::fake();
    let user = User::factory().with_two_factor(SECRET).create().await?;

    app.get("/sites/demo/email")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("sites/Email")
        .equals("is_configured", false)
        .equals("domains_to_send_from", serde_json::json!(["example.com"]));
    app.post("/sites/demo/email")
        .acting_as(&user)
        .await
        .assert_redirect_to("/sites/demo/email");

    assert_eq!(reload().await?.email_status, None);
    http.assert_sent_count(0);
    processes.assert_nothing_ran();

    Ok(())
}

#[laravel::test]
async fn the_console_has_no_email_page(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    create!(Site {
        name: "console",
        repository: "example/console",
        domain: "console.example.com",
        port: 8001,
    })
    .await?;

    app.get("/sites/console/email")
        .acting_as(&user)
        .await
        .assert_not_found();
    app.post("/sites/console/email")
        .acting_as(&user)
        .await
        .assert_not_found();

    Ok(())
}
