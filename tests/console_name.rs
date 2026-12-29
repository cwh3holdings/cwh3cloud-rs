use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use app::models::{Leftover, RemovalAction, SetupStatus, Site, SiteRemoval, User};
use laravel::db::Json;
use laravel::http::client::{self, HttpFake, Request};
use laravel::model::create;
use laravel::process::{self, Invocation};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";
const DOMAIN: &str = "console.example.com";
const BUCKET: &str = "cwh3cloud-demo-111122223333";
const ENV: &str = "APP_URL=https://console.example.com\nAWS_ACCESS_KEY_ID=AKIDEXAMPLE\n";

fn app_with_aws() -> Application {
    app::testing::configure()
        .with_envs([
            ("APP_URL", "https://console.example.com"),
            ("AWS_ACCESS_KEY_ID", "AKIDEXAMPLE"),
            ("AWS_SECRET_ACCESS_KEY", "not-a-real-secret"),
        ])
        .create()
}

fn named_app() -> Application {
    app::testing::configure()
        .with_envs([
            ("APP_URL", "https://console.example.com"),
            ("CONSOLE_NAME", "main-cloud"),
            ("AWS_ACCESS_KEY_ID", "AKIDEXAMPLE"),
            ("AWS_SECRET_ACCESS_KEY", "not-a-real-secret"),
        ])
        .create()
}

fn app_without_aws() -> Application {
    app::testing::configure()
        .with_envs([
            ("APP_URL", "https://console.example.com"),
            ("AWS_ACCESS_KEY_ID", ""),
            ("AWS_SECRET_ACCESS_KEY", ""),
        ])
        .create()
}

/// The `cwh3-console` tag of everything in AWS, by name, with the users' `cwh3-console-was` tags.
#[derive(Default)]
struct Cloud {
    owners: BTreeMap<String, String>,
    previous: BTreeMap<String, String>,
    users_with_policy: BTreeSet<String>,
    refuses_buckets: bool,
}

type Shared = Arc<Mutex<Cloud>>;

fn cloud(owned: &[(&str, &str)]) -> Shared {
    Arc::new(Mutex::new(Cloud {
        owners: owned
            .iter()
            .map(|(name, owner)| ((*name).to_owned(), (*owner).to_owned()))
            .collect(),
        ..Cloud::default()
    }))
}

fn owner(cloud: &Shared, name: &str) -> Option<String> {
    cloud.lock().unwrap().owners.get(name).cloned()
}

fn error(status: u16, code: &str) -> client::FakeResponse {
    client::response()
        .status(status)
        .body(format!("<Error><Code>{code}</Code><Message>{code}</Message></Error>"))
}

fn iam(cloud: &mut Cloud, request: &Request) -> client::FakeResponse {
    let body = String::from_utf8_lossy(request.body()).into_owned();
    let field = |name: &str| {
        body.split('&')
            .filter_map(|field| field.split_once('='))
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value.to_owned())
            .unwrap_or_default()
    };
    let user = field("UserName");
    let action = field("Action");
    if action == "CreateUser" {
        if cloud.owners.contains_key(&user) {
            return error(409, "EntityAlreadyExists");
        }
        cloud.owners.insert(user.clone(), field("Tags.member.1.Value"));
        cloud.previous.insert(user, field("Tags.member.2.Value"));
        return client::response().body("<R/>");
    }
    let Some(owner) = cloud.owners.get(&user).cloned() else {
        return error(404, "NoSuchEntity");
    };
    match action.as_str() {
        "ListUserTags" => client::response().body(format!(
            "<R><Tags><member><Key>cwh3-console</Key><Value>{owner}</Value></member>\
             <member><Key>cwh3-console-was</Key><Value>{}</Value></member></Tags></R>",
            cloud.previous.get(&user).cloned().unwrap_or_default()
        )),
        "TagUser" => {
            cloud.owners.insert(user, field("Tags.member.1.Value"));
            client::response().body("<R/>")
        }
        "PutUserPolicy" => {
            cloud.users_with_policy.insert(user);
            client::response().body("<R/>")
        }
        "CreateAccessKey" => client::response().body(
            "<R><AccessKey><AccessKeyId>AKIAIOSFODNN7EXAMPLE</AccessKeyId>\
             <SecretAccessKey>wJalrXUtnFEMIK7MDENGbPxRfiCYEXAMPLEKEYAB</SecretAccessKey></AccessKey></R>",
        ),
        "DeleteUser" => {
            cloud.owners.remove(&user);
            client::response().body("<R/>")
        }
        _ => client::response().body("<R/>"),
    }
}

fn s3(cloud: &mut Cloud, request: &Request) -> client::FakeResponse {
    if cloud.refuses_buckets {
        return error(503, "SlowDown");
    }
    if request.method() == "PUT" {
        let body = String::from_utf8_lossy(request.body()).into_owned();
        assert!(body.contains("<Tag><Key>team</Key><Value>web</Value></Tag>"), "{body}");
        let owner = body
            .split("<Key>cwh3-console</Key>")
            .nth(1)
            .and_then(|rest| rest.split("<Value>").nth(1))
            .and_then(|rest| rest.split("</Value>").next())
            .unwrap_or_default();
        cloud.owners.insert(BUCKET.to_owned(), owner.to_owned());
        return client::response().body("");
    }
    client::response().body(format!(
        "<Tagging><TagSet><Tag><Key>cwh3-console</Key><Value>{}</Value></Tag>\
         <Tag><Key>team</Key><Value>web</Value></Tag></TagSet></Tagging>",
        cloud.owners[BUCKET]
    ))
}

fn cloudfront(cloud: &mut Cloud, request: &Request) -> client::FakeResponse {
    if request.url().contains("/tagging") {
        if request.method() == "POST" {
            assert!(request.url().contains("Operation=Tag"));
            assert!(String::from_utf8_lossy(request.body()).contains("<Value>main-cloud</Value>"));
            cloud.owners.insert("E1".to_owned(), "main-cloud".to_owned());
            return client::response().status(204);
        }
        return client::response().body(format!(
            "<Tags><Items><Tag><Key>cwh3-console</Key><Value>{}</Value></Tag></Items></Tags>",
            cloud.owners["E1"]
        ));
    }
    client::response().body(
        "<Distribution><Id>E1</Id><ARN>arn:aws:cloudfront::111122223333:distribution/E1</ARN><Status>Deployed</Status>\
         <DomainName>d111111abcdef8.cloudfront.net</DomainName><DistributionConfig></DistributionConfig></Distribution>",
    )
}

fn fake(cloud: &Shared) -> HttpFake {
    let with = |answer: fn(&mut Cloud, &Request) -> client::FakeResponse| {
        let cloud = Arc::clone(cloud);
        move |request: &Request| answer(&mut cloud.lock().unwrap(), request)
    };
    client::fake()
        .with(
            "https://sts.amazonaws.com/*",
            "<R><Arn>arn:aws:iam::111122223333:user/cwh3-console-console.example.com</Arn><Account>111122223333</Account></R>",
        )
        .with("https://iam.amazonaws.com/*", with(iam))
        .with("https://cloudfront.amazonaws.com/*", with(cloudfront))
        .with("https://cwh3cloud-demo-111122223333.s3.amazonaws.com/*", with(s3))
}

fn server() -> process::ProcessFake {
    process::fake()
        .with("sudo -n /opt/cwh3/bin/cwh3-site-env console show", ENV)
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-env console save *",
            "Saved the .env.\n",
        )
}

/// The Console's `.env` that was saved, if any.
fn saved(processes: &process::ProcessFake) -> Option<String> {
    processes
        .ran()
        .iter()
        .find(|process: &&Invocation| process.command().contains("cwh3-site-env console save "))
        .and_then(|process| process.input().map(|input| String::from_utf8_lossy(input).into_owned()))
}

async fn demo() -> laravel::Result<Site> {
    create!(Site {
        name: "demo",
        repository: "example/demo",
        domain: "demo.example.com",
        port: 8101,
        setup_status: Some(SetupStatus::Succeeded),
        storage_bucket: Some(BUCKET.to_owned()),
        storage_status: Some(SetupStatus::Succeeded),
        cdn_distribution_id: Some("E1".to_owned()),
        cdn_status: Some(SetupStatus::Succeeded),
    })
    .await
}

async fn console_with_email() -> laravel::Result<Site> {
    create!(Site {
        name: Site::CONSOLE,
        repository: "example/console",
        domain: DOMAIN,
        port: 8001,
        email_domains: Json(vec!["example.com".to_owned()]),
        email_status: Some(SetupStatus::Succeeded),
        email_key_id: Some("AKIAOLDKEY0000000001".to_owned()),
    })
    .await
}

fn confirmed_password() -> serde_json::Value {
    serde_json::json!({ "auth": { "password_confirmed_at": laravel::now().timestamp().as_second() } })
}

async fn rename(app: &Application, name: &str) -> laravel::Result<TestResponse> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    Ok(app
        .put("/server/name")
        .acting_as(&user)
        .with_session(confirmed_password())
        .from("/server/name")
        .form([("name", name)])
        .await)
}

#[laravel::test(app = app_with_aws)]
async fn naming_the_console_moves_every_label_then_saves_the_name(app: Application) -> laravel::Result<()> {
    demo().await?;
    console_with_email().await?;
    create!(SiteRemoval {
        site_name: "gone",
        action: RemovalAction::Remove,
        status: SetupStatus::Succeeded,
        items: Json(Vec::new()),
        leftovers: Json(vec![Leftover {
            key: "user".to_owned(),
            label: "AWS user and its key".to_owned(),
            names: vec!["cwh3-site-gone".to_owned()],
            url: None,
        }]),
        removed_at: Some(laravel::now()),
    })
    .await?;
    let cloud = cloud(&[
        ("cwh3-site-demo", DOMAIN),
        ("cwh3-site-gone", DOMAIN),
        ("cwh3-site-console-console.example.com", DOMAIN),
        (BUCKET, DOMAIN),
        ("E1", DOMAIN),
    ]);
    let _http = fake(&cloud);
    let processes = server();

    rename(&app, "main-cloud")
        .await?
        .assert_redirect_to("/server/name")
        .assert_session_has(
            "status",
            "The Console is called main-cloud now, and restarts in a few seconds. Moved the label of 4 things in AWS.",
        );

    for name in [
        "cwh3-site-demo",
        "cwh3-site-gone",
        "cwh3-site-console-main-cloud",
        BUCKET,
        "E1",
    ] {
        assert_eq!(owner(&cloud, name).as_deref(), Some("main-cloud"), "{name}");
    }
    // The Console's email moved to the user that holds the name.
    assert_eq!(owner(&cloud, "cwh3-site-console-console.example.com"), None);
    assert!(
        cloud
            .lock()
            .unwrap()
            .users_with_policy
            .contains("cwh3-site-console-main-cloud")
    );
    let console = Site::query()
        .filter(Site::name.eq(Site::CONSOLE))
        .first_or_fail()
        .await?;
    assert_eq!(console.email_key_id.as_deref(), Some("AKIAIOSFODNN7EXAMPLE"));
    assert_eq!(saved(&processes), Some(format!("{ENV}CONSOLE_NAME=main-cloud\n")));

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn a_name_another_console_has_is_refused_before_anything_changes(app: Application) -> laravel::Result<()> {
    demo().await?;
    let cloud = cloud(&[
        ("cwh3-site-console-main-cloud", "main-cloud"),
        ("cwh3-site-demo", DOMAIN),
        (BUCKET, DOMAIN),
        ("E1", DOMAIN),
    ]);
    let _http = fake(&cloud);
    let processes = server();

    rename(&app, "main-cloud")
        .await?
        .assert_redirect_back_with_errors(&["name"]);

    assert_eq!(owner(&cloud, "cwh3-site-demo").as_deref(), Some(DOMAIN));
    assert_eq!(saved(&processes), None);

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn a_rename_that_stopped_halfway_goes_on_when_tried_again(app: Application) -> laravel::Result<()> {
    demo().await?;
    let cloud = cloud(&[("cwh3-site-demo", DOMAIN), (BUCKET, DOMAIN), ("E1", DOMAIN)]);
    cloud.lock().unwrap().refuses_buckets = true;
    let _http = fake(&cloud);
    let processes = server();

    rename(&app, "main-cloud")
        .await?
        .assert_redirect_back_with_errors(&["name"]);
    assert_eq!(owner(&cloud, "cwh3-site-demo").as_deref(), Some("main-cloud"));
    assert_eq!(saved(&processes), None);

    cloud.lock().unwrap().refuses_buckets = false;
    let user = User::factory().with_two_factor("JBSWY3DPEHPK3PXQ").create().await?;
    app.put("/server/name")
        .acting_as(&user)
        .with_session(confirmed_password())
        .form([("name", "main-cloud")])
        .await
        .assert_redirect_to("/server/name");

    assert_eq!(owner(&cloud, BUCKET).as_deref(), Some("main-cloud"));
    assert!(saved(&processes).is_some());

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn what_another_console_made_keeps_its_label(app: Application) -> laravel::Result<()> {
    demo().await?;
    let cloud = cloud(&[
        ("cwh3-site-demo", "other.example.net"),
        (BUCKET, "other.example.net"),
        ("E1", "other.example.net"),
    ]);
    let _http = fake(&cloud);
    let _processes = server();

    rename(&app, "main-cloud").await?.assert_redirect_to("/server/name");

    for name in ["cwh3-site-demo", BUCKET, "E1"] {
        assert_eq!(owner(&cloud, name).as_deref(), Some("other.example.net"), "{name}");
    }

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn the_name_waits_for_a_site_that_is_being_set_up(app: Application) -> laravel::Result<()> {
    create!(Site {
        name: "demo",
        repository: "example/demo",
        domain: "demo.example.com",
        port: 8101,
        storage_status: Some(SetupStatus::Running),
    })
    .await?;
    let http = client::fake();
    let processes = process::fake();

    rename(&app, "main-cloud")
        .await?
        .assert_redirect_back_with_errors(&["name"]);

    http.assert_sent_count(0);
    processes.assert_nothing_ran();

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn a_name_that_could_be_a_domain_is_refused(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    let processes = process::fake();

    rename(&app, "cloud.example.com")
        .await?
        .assert_redirect_back_with_errors(&["name"]);

    processes.assert_nothing_ran();

    Ok(())
}

#[laravel::test(app = app_without_aws)]
async fn without_an_aws_key_the_name_is_only_saved(app: Application) -> laravel::Result<()> {
    demo().await?;
    let http = client::fake();
    let processes = server();

    rename(&app, "main-cloud").await?.assert_redirect_to("/server/name");

    http.assert_sent_count(0);
    assert!(saved(&processes).is_some_and(|env| env.ends_with("CONSOLE_NAME=main-cloud\n")));

    Ok(())
}

#[laravel::test(app = named_app)]
async fn a_named_console_shows_the_paste_that_renames_its_aws_user(app: Application) -> laravel::Result<()> {
    let _http = fake(&cloud(&[]));
    let _processes = process::fake();
    let user = User::factory().with_two_factor(SECRET).create().await?;

    app.get("/server/name")
        .acting_as(&user)
        .with_session(confirmed_password())
        .await
        .assert_ok()
        .assert_see("--new-user-name")
        .assert_inertia()
        .component("server/ConsoleName")
        .equals("console_name", "main-cloud")
        .equals("aws.state", "missing");

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn the_page_waits_until_the_console_has_restarted_with_its_name(app: Application) -> laravel::Result<()> {
    let http = client::fake();
    let _processes = process::fake().with(
        "sudo -n /opt/cwh3/bin/cwh3-site-env console show",
        format!("{ENV}CONSOLE_NAME=main-cloud\n").as_str(),
    );
    let user = User::factory().with_two_factor(SECRET).create().await?;

    app.get("/server/name")
        .acting_as(&user)
        .with_session(confirmed_password())
        .await
        .assert_ok()
        .assert_inertia()
        .equals("arriving", "main-cloud")
        .equals("aws", serde_json::Value::Null);
    app.get("/server/name/restarting")
        .acting_as(&user)
        .with_session(confirmed_password())
        .await
        .assert_ok()
        .assert_see("true");
    http.assert_sent_count(0);

    Ok(())
}

#[laravel::test(app = named_app)]
async fn a_restarted_console_no_longer_waits(app: Application) -> laravel::Result<()> {
    let _processes = process::fake().with(
        "sudo -n /opt/cwh3/bin/cwh3-site-env console show",
        format!("{ENV}CONSOLE_NAME=main-cloud\n").as_str(),
    );
    let user = User::factory().with_two_factor(SECRET).create().await?;

    app.get("/server/name/restarting")
        .acting_as(&user)
        .with_session(confirmed_password())
        .await
        .assert_ok()
        .assert_see("false");

    Ok(())
}
