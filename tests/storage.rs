use app::models::{SetupStatus, Site, User};
use laravel::http::client::{self, Request};
use laravel::model::{create, update};
use laravel::process::{self, Invocation};
use laravel::testing::prelude::*;

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";
const ACCOUNT: &str = "111122223333";
const BUCKET: &str = "cwh3cloud-demo-111122223333";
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

/// Who an existing IAM user or bucket was made by: `None` for one that doesn't exist yet,
/// `Some("")` for one without the owner tag.
#[derive(Clone, Copy)]
struct Existing {
    user: Option<&'static str>,
    bucket: Option<&'static str>,
}

fn error(status: u16, code: &str) -> client::FakeResponse {
    client::response()
        .status(status)
        .body(format!("<Error><Code>{code}</Code><Message>{code}</Message></Error>"))
}

/// Fakes STS, IAM and S3 for the demo Site.
fn aws(existing: Existing) -> client::HttpFake {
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
                let tags = match existing.user {
                    Some(owner) if !owner.is_empty() => {
                        format!("<member><Key>cwh3-console</Key><Value>{owner}</Value></member>")
                    }
                    _ => String::new(),
                };
                return client::response()
                    .body(format!("<ListUserTagsResponse><ListUserTagsResult><Tags>{tags}</Tags></ListUserTagsResult></ListUserTagsResponse>"));
            }
            if body.contains("Action=ListAccessKeys") {
                return client::response().body(
                    "<ListAccessKeysResponse><ListAccessKeysResult><AccessKeyMetadata>\
                     <member><AccessKeyId>AKIAOLDKEY0000000000</AccessKeyId></member>\
                     </AccessKeyMetadata></ListAccessKeysResult></ListAccessKeysResponse>",
                );
            }
            if body.contains("Action=CreateAccessKey") {
                return client::response().body(format!(
                    "<CreateAccessKeyResponse><CreateAccessKeyResult><AccessKey><AccessKeyId>{NEW_KEY_ID}</AccessKeyId>\
                     <SecretAccessKey>{NEW_KEY_SECRET}</SecretAccessKey></AccessKey></CreateAccessKeyResult></CreateAccessKeyResponse>"
                ));
            }
            client::response().body("<Response/>")
        })
        .with("https://cwh3cloud-demo-111122223333.s3.amazonaws.com/*", move |request: &Request| {
            let url = request.url().to_string();
            if request.method() == "PUT" && url.ends_with(".com/") {
                return match existing.bucket {
                    None => client::response(),
                    Some(_) => error(409, "BucketAlreadyOwnedByYou"),
                };
            }
            if request.method() == "GET" && url.contains("tagging") {
                return match existing.bucket {
                    Some(owner) if !owner.is_empty() => client::response().body(format!(
                        "<Tagging><TagSet><Tag><Key>cwh3-console</Key><Value>{owner}</Value></Tag></TagSet></Tagging>"
                    )),
                    _ => error(404, "NoSuchTagSet"),
                };
            }
            client::response()
        })
}

fn script() -> process::ProcessFake {
    process::fake().with("sudo -n /opt/cwh3/bin/cwh3-site-storage *", "Set FILESYSTEM_DISK=s3.\n")
}

async fn site() -> laravel::Result<Site> {
    create!(Site {
        name: "demo",
        repository: "example/demo",
        domain: "demo.example.com",
        aliases: laravel::db::Json(vec!["www.demo.example.com".to_owned()]),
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
    app.post("/sites/demo/storage")
        .acting_as(&user)
        .await
        .assert_redirect_to("/sites/demo/storage");
    reload().await
}

fn sent_iam(http: &client::HttpFake, action: &str) -> bool {
    http.sent()
        .iter()
        .any(|request| String::from_utf8_lossy(request.body()).contains(&format!("Action={action}")))
}

fn sent_s3(http: &client::HttpFake, subresource: &str) -> bool {
    http.sent()
        .iter()
        .any(|request| request.method() == "PUT" && request.url().to_string().ends_with(&format!("?{subresource}=")))
}

#[laravel::test(app = app_with_aws)]
async fn storage_creates_a_tagged_bucket_and_user_and_writes_the_key(app: Application) -> laravel::Result<()> {
    site().await?;
    let processes = script();
    let http = aws(Existing {
        user: None,
        bucket: None,
    });

    let site = set_up(&app).await?;

    assert_eq!(
        site.storage_status,
        Some(SetupStatus::Succeeded),
        "{}",
        site.storage_output
    );
    assert_eq!(site.storage_bucket.as_deref(), Some(BUCKET));
    assert!(
        site.storage_output
            .contains("Created the S3 bucket cwh3cloud-demo-111122223333.")
    );
    http.assert_sent(|request| {
        let body = String::from_utf8_lossy(request.body());
        body.contains("Action=CreateUser")
            && body.contains("UserName=cwh3-site-demo")
            && body.contains("Path=%2Fcwh3-sites%2F")
            && body.contains("PermissionsBoundary=arn%3Aaws%3Aiam%3A%3A111122223333%3Apolicy%2Fcwh3-site-boundary")
            && body.contains("Tags.member.1.Key=cwh3-console&Tags.member.1.Value=console.example.com")
    });
    http.assert_sent(|request| {
        let body = String::from_utf8_lossy(request.body());
        request.url().to_string().ends_with("?tagging=")
            && body.contains("<Key>cwh3-console</Key><Value>console.example.com</Value>")
            && request.header("content-md5").is_some()
    });
    http.assert_sent(|request| {
        let body = String::from_utf8_lossy(request.body());
        request.url().to_string().ends_with("?cors=")
            && body.contains("<AllowedOrigin>https://demo.example.com</AllowedOrigin><AllowedOrigin>https://www.demo.example.com</AllowedOrigin>")
    });
    assert!(sent_s3(&http, "publicAccessBlock") && sent_s3(&http, "lifecycle"));
    http.assert_sent(|request| {
        let body = String::from_utf8_lossy(request.body());
        body.contains("Action=PutUserPolicy") && body.contains("PolicyName=cwh3-site-storage")
    });
    http.assert_sent(|request| {
        String::from_utf8_lossy(request.body())
            .contains("Action=DeleteAccessKey&UserName=cwh3-site-demo&AccessKeyId=AKIAOLDKEY0000000000")
    });
    processes.assert_ran_where(|process: &Invocation| {
        process.command() == format!("sudo -n /opt/cwh3/bin/cwh3-site-storage demo {BUCKET}")
            && process
                .input()
                .is_some_and(|input| input == format!("{NEW_KEY_ID}\n{NEW_KEY_SECRET}\n").as_bytes())
    });

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn a_bucket_and_user_this_console_made_are_used_again(app: Application) -> laravel::Result<()> {
    site().await?;
    let processes = script();
    let _http = aws(Existing {
        user: Some("console.example.com"),
        bucket: Some("console.example.com"),
    });

    let site = set_up(&app).await?;

    assert_eq!(
        site.storage_status,
        Some(SetupStatus::Succeeded),
        "{}",
        site.storage_output
    );
    assert!(site.storage_output.contains("IAM user cwh3-site-demo already exists."));
    assert!(
        site.storage_output
            .contains("The S3 bucket cwh3cloud-demo-111122223333 already exists.")
    );
    processes.assert_ran(&format!("sudo -n /opt/cwh3/bin/cwh3-site-storage demo {BUCKET}"));

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn an_iam_user_another_console_made_is_left_alone(app: Application) -> laravel::Result<()> {
    site().await?;
    let processes = script();
    let http = aws(Existing {
        user: Some("other.example.net"),
        bucket: None,
    });

    let site = set_up(&app).await?;

    assert_eq!(site.storage_status, Some(SetupStatus::Failed));
    assert!(
        site.storage_output
            .contains("An IAM user called cwh3-site-demo already exists, but this Console didn't make it")
    );
    assert!(
        !http
            .sent()
            .iter()
            .any(|request| request.url().to_string().contains("s3.amazonaws.com"))
    );
    assert!(
        !sent_iam(&http, "PutUserPolicy") && !sent_iam(&http, "ListAccessKeys") && !sent_iam(&http, "DeleteAccessKey")
    );
    processes.assert_nothing_ran();

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn a_bucket_this_console_didnt_make_is_left_alone(app: Application) -> laravel::Result<()> {
    site().await?;
    let processes = script();
    let http = aws(Existing {
        user: None,
        bucket: Some(""),
    });

    let site = set_up(&app).await?;

    assert_eq!(site.storage_status, Some(SetupStatus::Failed));
    assert!(
        site.storage_output
            .contains("The S3 bucket cwh3cloud-demo-111122223333 already exists, but this Console didn't make it")
    );
    for subresource in ["tagging", "cors", "lifecycle", "publicAccessBlock"] {
        assert!(!sent_s3(&http, subresource), "{subresource} was changed");
    }
    assert!(
        !sent_iam(&http, "PutUserPolicy") && !sent_iam(&http, "CreateAccessKey") && !sent_iam(&http, "DeleteAccessKey")
    );
    processes.assert_nothing_ran();

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn changing_domains_updates_the_buckets_cors_rule(app: Application) -> laravel::Result<()> {
    let mut site = site().await?;
    update!(site {
        storage_bucket: Some(BUCKET.to_owned()),
        storage_status: Some(SetupStatus::Succeeded),
    })
    .await?;
    let _processes = process::fake().with("sudo -n /opt/cwh3/bin/cwh3-site-create *", "port=8101\n");
    let http = aws(Existing {
        user: None,
        bucket: None,
    })
    .with("https://route53.amazonaws.com/*", 403);
    let user = User::factory().with_two_factor(SECRET).create().await?;

    app.post("/sites/demo/domains")
        .acting_as(&user)
        .form([("domain", "shop.example.com"), ("role", "serve")])
        .await
        .assert_redirect_to("/sites/demo/domains");

    http.assert_sent(|request| {
        request.url().to_string().ends_with("?cors=")
            && String::from_utf8_lossy(request.body())
                .contains("<AllowedOrigin>https://shop.example.com</AllowedOrigin>")
    });

    Ok(())
}

fn app_without_aws() -> Application {
    app::testing::configure()
        .with_envs([("AWS_ACCESS_KEY_ID", ""), ("AWS_SECRET_ACCESS_KEY", "")])
        .create()
}

#[laravel::test(app = app_without_aws)]
async fn storage_needs_the_consoles_aws_key(app: Application) -> laravel::Result<()> {
    site().await?;
    let processes = process::fake();
    let http = client::fake();
    let user = User::factory().with_two_factor(SECRET).create().await?;

    app.get("/sites/demo/storage")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("sites/Storage")
        .equals("is_configured", false);
    app.post("/sites/demo/storage")
        .acting_as(&user)
        .await
        .assert_redirect_to("/sites/demo/storage");

    assert_eq!(reload().await?.storage_status, None);
    http.assert_sent_count(0);
    processes.assert_nothing_ran();

    Ok(())
}

#[laravel::test]
async fn the_console_has_no_storage_page(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    create!(Site {
        name: "console",
        repository: "example/console",
        domain: "console.example.com",
        port: 8001,
    })
    .await?;

    app.get("/sites/console/storage")
        .acting_as(&user)
        .await
        .assert_not_found();
    app.post("/sites/console/storage")
        .acting_as(&user)
        .await
        .assert_not_found();

    Ok(())
}
