use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use app::jobs::CopySiteHere;
use app::models::{Deployment, DeploymentKind, DeploymentStatus, DeploymentTrigger, SetupStatus, Site, SiteMove, User};
use app::support::site_removal;
use app::testing::fake_repository;
use laravel::db::Json;
use laravel::http::client::{self, HttpFake, Request};
use laravel::model::{create, update};
use laravel::process;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";
const COMMIT: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const CONSOLE: &str = "new.example.com";
const HERE: &str = "192.0.2.10";
const THERE: &str = "198.51.100.7";
const BUCKET: &str = "cwh3cloud-shop-111122223333";
const NEW_KEY: &str = "AKIANNNNNNNNNNNNNNNN";

fn new_secret() -> String {
    "n/+n".repeat(10)
}

fn app_with_aws() -> Application {
    app::testing::configure()
        .with_envs([
            ("APP_URL", "https://new.example.com"),
            ("SHARED_SERVER_IP", HERE),
            ("AWS_ACCESS_KEY_ID", "AKIDEXAMPLE"),
            ("AWS_SECRET_ACCESS_KEY", "not-a-real-secret"),
        ])
        .create()
}

/// The other server and what the account has in AWS.
struct World {
    /// The A records, by name.
    records: BTreeMap<&'static str, String>,
    /// What the other server does with visitors.
    switch: Option<&'static str>,
    /// Whether the other Console knows how to switch.
    can_switch: bool,
    /// Whether the Console's IAM user may change records.
    allowed: bool,
    /// Whether the bucket and the IAM user carry a label, and whose.
    owner: Option<String>,
    /// Whether the last copy fails.
    copy_fails: bool,
    /// Whether passing on visitors fails.
    forward_fails: bool,
    asked: Vec<String>,
    /// Whether the other Console has removed the copy left there, and forgotten the move with it.
    copy_removed: bool,
    /// The access keys of the Site's IAM user.
    keys: Vec<&'static str>,
}

type Shared = Arc<Mutex<World>>;

impl World {
    fn new() -> Shared {
        Arc::new(Mutex::new(Self {
            records: BTreeMap::from([
                ("shop.example.com.", THERE.to_owned()),
                ("www.shop.example.com.", THERE.to_owned()),
            ]),
            switch: None,
            can_switch: true,
            allowed: true,
            owner: None,
            copy_fails: false,
            forward_fails: false,
            asked: Vec::new(),
            copy_removed: false,
            keys: vec!["AKIAOLD"],
        }))
    }
}

fn other_console(world: &mut World, request: &Request) -> client::FakeResponse {
    let url = request.url();
    let action = url.rsplit('/').next().unwrap_or_default();
    if request.method() == "POST" {
        let body: Value = request.json().unwrap_or_default();
        world.asked.push(format!("{action} {body}"));
        match action {
            "copy" if body["last"] == true && !world.copy_fails => world.switch = Some("paused"),
            "forward" if !world.forward_fails => world.switch = Some("forwarding"),
            "forward" => {
                return client::response()
                    .status(409)
                    .json(json!({"message": "This Site isn't paused."}));
            }
            "resume" => world.switch = None,
            _ => {}
        }
        return client::response().status(202).json(json!({"status": "queued"}));
    }
    if world.copy_removed {
        return client::response()
            .status(401)
            .json(json!({"message": "This move was cancelled or has expired."}));
    }
    if action == "copy" {
        return client::response().json(if world.copy_fails {
            json!({"status": "failed", "output": "The disk is full"})
        } else {
            json!({
                "status": "succeeded",
                "links": {"database": "https://b.s3.amazonaws.com/a", "files": "https://b.s3.amazonaws.com/b"},
                "env": "APP_KEY=base64:abc=\n",
            })
        });
    }
    // Pausing turned these off.
    let is_running = world.switch.is_none();
    let mut answer = json!({
        "status": "approved",
        "may_copy": true,
        "site": {
            "name": "shop",
            "kind": "php",
            "domains": ["shop.example.com"],
            "redirect_domains": ["www.shop.example.com", "unused.example.com"],
            "repository": "example/shop",
            "branch": "main",
            "live_commit": COMMIT,
            "database_bytes": 1024,
            "server_packages": [],
            "auto_deploy": true,
            "queue_enabled": is_running,
            "scheduler_enabled": is_running,
            "realtime_enabled": false,
            "email_domains": ["example.com"],
            "storage_bucket": BUCKET,
            "cdn_domain": null,
        },
    });
    if world.can_switch {
        answer["switch"] = json!(world.switch);
        answer["switch_error"] = Value::Null;
    }
    client::response().json(answer)
}

fn route53(world: &mut World, request: &Request) -> client::FakeResponse {
    let url = request.url();
    if request.method() == "POST" {
        let body = String::from_utf8_lossy(request.body()).into_owned();
        assert_eq!(body.matches("<Action>").count(), 1);
        assert!(body.contains("<Action>UPSERT</Action>") && body.contains("<Type>A</Type>"));
        let between = |start: &str, end: &str| {
            let rest = body.split(start).nth(1).unwrap_or_default();
            rest.split(end).next().unwrap_or_default().to_owned()
        };
        let name = between("<Name>", "</Name>");
        let address = between("<Value>", "</Value>");
        world.asked.push(format!("dns {name} {address}"));
        *world
            .records
            .iter_mut()
            .find(|(known, _)| **known == name)
            .expect("only existing records are changed")
            .1 = address;
        return client::response().body("<R><ChangeInfo><Id>/change/C1</Id></ChangeInfo></R>");
    }
    if url.contains("/change/") {
        return client::response().body("<R><ChangeInfo><Status>INSYNC</Status></ChangeInfo></R>");
    }
    if url.contains("/rrset") {
        let sets: String = world
            .records
            .iter()
            .map(|(name, address)| {
                format!(
                    "<ResourceRecordSet><Name>{name}</Name><Type>A</Type><TTL>300</TTL><ResourceRecords><ResourceRecord>\
                     <Value>{address}</Value></ResourceRecord></ResourceRecords></ResourceRecordSet>"
                )
            })
            .collect();
        return client::response().body(format!("<R><ResourceRecordSets>{sets}</ResourceRecordSets></R>"));
    }
    client::response().body(
        "<R><HostedZones><HostedZone><Id>/hostedzone/Z1</Id><Name>example.com.</Name></HostedZone></HostedZones></R>",
    )
}

fn tag(owner: Option<&String>) -> String {
    owner
        .map(|owner| format!("<Key>cwh3-console</Key><Value>{owner}</Value>"))
        .unwrap_or_default()
}

fn iam(world: &mut World, request: &Request) -> client::FakeResponse {
    let body = String::from_utf8_lossy(request.body()).into_owned();
    if body.contains("Action=GetPolicy") {
        if !world.allowed {
            return client::response()
                .status(403)
                .body("<E><Error><Code>AccessDenied</Code></Error></E>");
        }
        let policy = include_str!("../server/iam/console-remove.json")
            .replace("ACCOUNT_ID", "111122223333")
            .replace("CONSOLE_NAME", CONSOLE)
            .replace("CONSOLE_USER", "cwh3-console-new.example.com");
        let encoded: String = policy.bytes().map(|byte| format!("%{byte:02X}")).collect();
        return client::response().body(format!(
            "<R><DefaultVersionId>v1</DefaultVersionId><Document>{encoded}</Document></R>"
        ));
    }
    if body.contains("Action=TagUser") {
        assert!(body.contains(CONSOLE));
        world.asked.push("tag user".to_owned());
        return client::response().body("<R/>");
    }
    if body.contains("Action=ListAccessKeys") {
        let keys: String = world
            .keys
            .iter()
            .map(|key| format!("<member><AccessKeyId>{key}</AccessKeyId></member>"))
            .collect();
        return client::response().body(format!("<R><AccessKeyMetadata>{keys}</AccessKeyMetadata></R>"));
    }
    if body.contains("Action=DeleteAccessKey") {
        world.keys.retain(|key| !body.contains(&format!("AccessKeyId={key}")));
        world.asked.push(format!("keys left: {}", world.keys.join(" ")));
        return client::response().body("<R/>");
    }
    if body.contains("Action=CreateAccessKey") {
        world.keys.push(NEW_KEY);
        world.asked.push("new key".to_owned());
        return client::response().body(format!(
            "<R><AccessKey><AccessKeyId>{NEW_KEY}</AccessKeyId><SecretAccessKey>{}</SecretAccessKey></AccessKey></R>",
            new_secret()
        ));
    }
    assert!(body.contains("Action=ListUserTags"), "{body}");
    client::response().body(format!(
        "<R><Tags><member>{}</member></Tags></R>",
        tag(world.owner.as_ref())
    ))
}

fn s3(world: &mut World, request: &Request) -> client::FakeResponse {
    assert!(
        request
            .url()
            .starts_with(&format!("https://{BUCKET}.s3.amazonaws.com/?tagging"))
    );
    if request.method() == "PUT" {
        let body = String::from_utf8_lossy(request.body()).into_owned();
        assert!(body.contains(CONSOLE));
        world.asked.push("tag bucket".to_owned());
        return client::response().body("");
    }
    client::response().body(format!(
        "<Tagging><TagSet><Tag>{}</Tag></TagSet></Tagging>",
        tag(world.owner.as_ref())
    ))
}

fn fake(world: &Shared) -> HttpFake {
    let with = |answer: fn(&mut World, &Request) -> client::FakeResponse| {
        let world = Arc::clone(world);
        move |request: &Request| answer(&mut world.lock().unwrap(), request)
    };
    let release = json!({
        "tag_name": "build-bbbbbbbbbbbb",
        "target_commitish": "main",
        "published_at": "2026-12-27T12:00:00Z",
        "body": "",
        "assets": [
            {"name": "site-build.tar.gz", "url": "https://api.github.com/repos/example/shop/releases/assets/1"},
            {"name": "site-build.tar.gz.sha256", "url": "https://api.github.com/repos/example/shop/releases/assets/2"},
        ],
    });
    fake_repository(true, false)
        .with("releases/assets/2", format!("{}  site-build.tar.gz\n", "a".repeat(64)))
        .with("releases/assets/1", "the build")
        .with(
            "api.github.com/repos/example/shop/releases/tags/*",
            client::response().json(release.clone()),
        )
        .with(
            "api.github.com/repos/example/shop/releases?*",
            client::response().json(json!([release])),
        )
        .with("https://old.example.com/moves/*", with(other_console))
        .with(
            "https://sts.amazonaws.com/*",
            "<R><Arn>arn:aws:iam::111122223333:user/cwh3-console-new.example.com</Arn><Account>111122223333</Account></R>",
        )
        .with("https://iam.amazonaws.com/*", with(iam))
        .with("s3.amazonaws.com/*", with(s3))
        .with("https://route53.amazonaws.com/*", with(route53))
}

/// The Shared Server, where Caddy ends the main Domain's certificate with `error`, or gets it.
fn server(error: Option<&str>) -> process::ProcessFake {
    let at = Timestamp::now().as_second() + 60;
    let line = match error {
        Some(error) => json!({"level": "error", "ts": at, "logger": "tls.obtain", "msg": "will retry",
            "identifier": "shop.example.com", "error": error}),
        None => json!({"level": "info", "ts": at, "logger": "tls.obtain", "msg": "certificate obtained successfully",
            "identifier": "shop.example.com"}),
    };
    process::fake()
        .with("sha256sum", format!("{}  -\n", "a".repeat(64)))
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-deploy shop",
            "release=20261228000000-bbbbbbbbbbbb\n",
        )
        .with("sudo -n /opt/cwh3/bin/cwh3-site-create *", "port=8107\n")
        .with("sudo -n /opt/cwh3/bin/cwh3-site-env shop show", "APP_KEY=new\n")
        .with("sudo -n /opt/cwh3/bin/cwh3-site-env shop save *", "Saved the .env.\n")
        .with("sudo -n /opt/cwh3/bin/cwh3-caddy-log", format!("{line}\n"))
}

/// A move whose trial copy works here, and someone to switch it over.
async fn ready_to_switch() -> laravel::Result<(User, SiteMove)> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let site = create!(Site {
        name: "shop",
        repository: "example/shop",
        branch: "main",
        domain: "shop.example.com",
        redirect_domains: Json(vec!["www.shop.example.com".to_owned(), "unused.example.com".to_owned()]),
        port: 8107,
        moving_from: Some("old.example.com".to_owned()),
        setup_status: Some(SetupStatus::Succeeded),
    })
    .await?;
    create!(Deployment {
        site_id: site.id,
        kind: DeploymentKind::Deploy,
        trigger: DeploymentTrigger::Manual,
        status: DeploymentStatus::Succeeded,
    })
    .await?;
    let site_move = create!(SiteMove {
        site_name: "shop",
        from_console: "old.example.com",
        token: "the-token",
        copy_status: Some(SetupStatus::Succeeded),
    })
    .await?;

    Ok((user, site_move))
}

/// Presses Switch over, then lets the worker look again once the last copy is ready. The tests' queue
/// runs every other step by itself.
async fn switch(app: &Application, user: &User, site_move: &SiteMove) -> laravel::Result<SiteMove> {
    app.post(format!("/moves/{}/switch", site_move.id))
        .acting_as(user)
        .await;
    let asked = SiteMove::query().first_or_fail().await?;
    if asked.is_copying() {
        CopySiteHere { site_move: asked }.dispatch().await?;
    }

    SiteMove::query().first_or_fail().await
}

#[laravel::test(app = app_with_aws)]
async fn a_site_is_switched_over_with_everything_it_had(app: Application) -> laravel::Result<()> {
    let (user, site_move) = ready_to_switch().await?;
    let world = World::new();
    let _http = fake(&world);
    let processes = server(None);

    let site_move = switch(&app, &user, &site_move).await?;

    assert_eq!(
        site_move.switch_status,
        Some(SetupStatus::Succeeded),
        "{}\n{}",
        site_move.copy_output,
        site_move.switch_output
    );
    assert!(site_move.switched_at.is_some());
    let site = Site::query().first_or_fail().await?;
    assert_eq!(site.moving_from, None);
    assert!(site.auto_deploy);
    assert_eq!(site.storage_bucket.as_deref(), Some(BUCKET));
    assert_eq!(site.storage_status, Some(SetupStatus::Succeeded));
    assert_eq!(site.email_domains.0, ["example.com"]);
    assert_eq!(site.cdn_status, None);
    // Its settings from before it was paused count.
    processes.assert_ran("sudo -n /opt/cwh3/bin/cwh3-site-queue shop on");
    processes.assert_ran("sudo -n /opt/cwh3/bin/cwh3-site-schedule shop on");
    processes.assert_not_ran("sudo -n /opt/cwh3/bin/cwh3-site-realtime *");
    assert!(site_move.switch_output.contains("so left off: Realtime."));
    // Remove Site now offers what it has in AWS.
    let keys: Vec<String> = site_removal::leftovers(&site)
        .into_iter()
        .map(|left| left.key)
        .collect();
    for key in ["dns", "user", "bucket"] {
        assert!(keys.iter().any(|known| known == key), "{keys:?}");
    }
    assert_eq!(
        world.lock().unwrap().asked,
        [
            "copy {\"last\":true}".to_owned(),
            format!("dns shop.example.com. {HERE}"),
            format!("dns www.shop.example.com. {HERE}"),
            format!("forward {{\"ip\":\"{HERE}\"}}"),
            "tag user".to_owned(),
            "tag bucket".to_owned(),
        ]
    );

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn without_a_certificate_here_everything_goes_back(app: Application) -> laravel::Result<()> {
    let (user, site_move) = ready_to_switch().await?;
    let world = World::new();
    let _http = fake(&world);
    let processes = server(Some("CAA record forbids issuance"));

    let site_move = switch(&app, &user, &site_move).await?;

    assert_eq!(site_move.switch_status, Some(SetupStatus::Failed));
    assert!(site_move.switched_at.is_none());
    assert!(site_move.switch_output.contains("CAA record forbids issuance"));
    assert!(site_move.switch_output.contains("runs on old.example.com again"));
    let site = Site::query().first_or_fail().await?;
    assert!(site.is_trial_copy());
    processes.assert_not_ran("sudo -n /opt/cwh3/bin/cwh3-site-queue *");
    let world = world.lock().unwrap();
    assert_eq!(world.switch, None);
    assert_eq!(world.records["shop.example.com."], THERE);
    assert_eq!(world.records["www.shop.example.com."], THERE);

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn a_last_copy_that_fails_leaves_dns_alone(app: Application) -> laravel::Result<()> {
    let (user, site_move) = ready_to_switch().await?;
    let world = World::new();
    world.lock().unwrap().copy_fails = true;
    let _http = fake(&world);
    let _processes = server(None);

    let site_move = switch(&app, &user, &site_move).await?;

    assert_eq!(site_move.switch_status, Some(SetupStatus::Failed));
    assert!(site_move.copy_output.contains("The disk is full"));
    assert_eq!(
        world.lock().unwrap().asked,
        ["copy {\"last\":true}", "resume {}"].map(str::to_owned)
    );

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn what_fails_after_the_switch_is_tried_again_without_another_copy(app: Application) -> laravel::Result<()> {
    let (user, site_move) = ready_to_switch().await?;
    let world = World::new();
    world.lock().unwrap().forward_fails = true;
    let _http = fake(&world);
    let _processes = server(None);

    let site_move = switch(&app, &user, &site_move).await?;
    assert_eq!(site_move.switch_status, Some(SetupStatus::Failed));
    assert!(site_move.switched_at.is_some());
    assert!(site_move.switch_output.contains("This Site isn't paused."));

    {
        let mut world = world.lock().unwrap();
        world.forward_fails = false;
        world.asked.clear();
        world.owner = Some(CONSOLE.to_owned());
    }
    // Neither a new copy, which would replace the data the Site has here by now, nor forgetting the move.
    app.post(format!("/moves/{}/copy", site_move.id)).acting_as(&user).await;
    app.delete(format!("/moves/{}", site_move.id)).acting_as(&user).await;
    let site_move = switch(&app, &user, &site_move).await?;

    assert_eq!(
        site_move.switch_status,
        Some(SetupStatus::Succeeded),
        "{}",
        site_move.switch_output
    );
    assert_eq!(world.lock().unwrap().asked, [format!("forward {{\"ip\":\"{HERE}\"}}")]);

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn what_another_console_labeled_isnt_taken_over(app: Application) -> laravel::Result<()> {
    let (user, site_move) = ready_to_switch().await?;
    let world = World::new();
    world.lock().unwrap().owner = Some("third.example.com".to_owned());
    let _http = fake(&world);
    let _processes = server(None);

    let site_move = switch(&app, &user, &site_move).await?;

    assert_eq!(site_move.switch_status, Some(SetupStatus::Failed));
    assert!(
        site_move
            .switch_output
            .contains("belongs to the Console named third.example.com")
    );
    assert!(!world.lock().unwrap().asked.iter().any(|asked| asked.starts_with("tag")));

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn nothing_is_paused_until_the_switch_can_work(app: Application) -> laravel::Result<()> {
    let (user, site_move) = ready_to_switch().await?;
    type Change = fn(&mut World);
    let cases: [(Change, &str); 5] = [
        (|world| world.can_switch = false, "Update that Console first"),
        (|world| world.switch = Some("paused"), "paused or moved already"),
        (|world| world.allowed = false, ""),
        (
            |world| {
                world.records.remove("shop.example.com.");
            },
            "has no A record",
        ),
        (
            |world| {
                world.records.insert("www.shop.example.com.", "203.0.113.9".to_owned());
            },
            "points at 203.0.113.9",
        ),
    ];
    for (change, problem) in cases {
        let world = World::new();
        change(&mut world.lock().unwrap());
        let _http = fake(&world);
        let _processes = server(None);

        let page = app.get(format!("/moves/{}", site_move.id)).acting_as(&user).await;
        let shown = page
            .assert_ok()
            .assert_inertia()
            .prop("switch_over")
            .cloned()
            .unwrap_or_default();
        if problem.is_empty() {
            assert_eq!(shown["aws"]["state"], "missing");
            assert!(
                shown["aws"]["paste"]
                    .as_str()
                    .is_some_and(|paste| paste.contains("UPSERT"))
            );
        } else {
            assert!(
                shown["problem"].as_str().is_some_and(|shown| shown.contains(problem)),
                "{shown}"
            );
        }

        let site_move = switch(&app, &user, &site_move).await?;
        assert_eq!(site_move.switch_status, None);
        assert!(world.lock().unwrap().asked.is_empty());
    }

    Ok(())
}

/// A Site that has moved here with its files and email, and someone to finish the move.
async fn moved_here() -> laravel::Result<(User, SiteMove)> {
    let (user, mut site_move) = ready_to_switch().await?;
    let mut site = Site::query().first_or_fail().await?;
    update!(site {
        moving_from: None,
        storage_bucket: Some(BUCKET.to_owned())
    })
    .await?;
    update!(site_move {
        switch_status: Some(SetupStatus::Succeeded),
        switched_at: Some(laravel::now()),
    })
    .await?;

    Ok((user, site_move))
}

fn server_with_env(saved: process::FakeResult) -> process::ProcessFake {
    process::fake()
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-env shop show",
            "AWS_ACCESS_KEY_ID=AKIAOLD\nAWS_SECRET_ACCESS_KEY=old\nSES_KEY=AKIAOLD\n",
        )
        .with("sudo -n /opt/cwh3/bin/cwh3-site-env shop save *", saved)
}

#[laravel::test(app = app_with_aws)]
async fn a_moved_site_gets_a_new_aws_key_before_its_old_one_goes(app: Application) -> laravel::Result<()> {
    let (user, site_move) = moved_here().await?;
    let world = World::new();
    {
        let mut world = world.lock().unwrap();
        world.owner = Some(CONSOLE.to_owned());
        world.keys = vec!["AKIALEFTOVER", "AKIAOLD"];
    }
    let _http = fake(&world);
    let processes = server_with_env(process::result().output("Saved the .env.\n"));

    app.post(format!("/moves/{}/key", site_move.id)).acting_as(&user).await;

    let site_move = SiteMove::query().first_or_fail().await?;
    assert_eq!(
        site_move.key_status,
        Some(SetupStatus::Succeeded),
        "{}",
        site_move.key_output
    );
    assert_eq!(
        world.lock().unwrap().asked,
        [
            "keys left: AKIAOLD".to_owned(),
            "new key".to_owned(),
            format!("keys left: {NEW_KEY}")
        ]
    );
    let wanted = format!(
        "AWS_ACCESS_KEY_ID={NEW_KEY}\nAWS_SECRET_ACCESS_KEY={}\nSES_KEY={NEW_KEY}\n",
        new_secret()
    );
    processes.assert_ran_where(|process| process.input() == Some(wanted.as_bytes()));
    assert!(!site_move.key_output.contains(&new_secret()));

    // Once is enough.
    app.post(format!("/moves/{}/key", site_move.id)).acting_as(&user).await;
    assert_eq!(world.lock().unwrap().asked.len(), 3);

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn the_old_key_stays_when_the_site_doesnt_take_the_new_one(app: Application) -> laravel::Result<()> {
    let (user, site_move) = moved_here().await?;
    let world = World::new();
    world.lock().unwrap().owner = Some(CONSOLE.to_owned());
    let _http = fake(&world);
    let processes = server_with_env(process::result().output("Saved the .env.\n").exit_code(1));

    app.post(format!("/moves/{}/key", site_move.id)).acting_as(&user).await;

    let site_move = SiteMove::query().first_or_fail().await?;
    assert_eq!(site_move.key_status, Some(SetupStatus::Failed));
    assert_eq!(world.lock().unwrap().keys, ["AKIAOLD", NEW_KEY]);
    drop(processes);

    // The next try goes on with the key the Site has by now, and restarts it before the old one goes.
    let processes = process::fake()
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-env shop show",
            format!("AWS_ACCESS_KEY_ID={NEW_KEY}\n"),
        )
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-env shop save *",
            process::result().output("Saved the .env.\n"),
        );
    app.post(format!("/moves/{}/key", site_move.id)).acting_as(&user).await;

    let site_move = SiteMove::query().first_or_fail().await?;
    assert_eq!(
        site_move.key_status,
        Some(SetupStatus::Succeeded),
        "{}",
        site_move.key_output
    );
    assert_eq!(world.lock().unwrap().keys, [NEW_KEY]);
    processes.assert_ran_where(|process| {
        process.command().contains(" shop save ")
            && process.input() == Some(format!("AWS_ACCESS_KEY_ID={NEW_KEY}\n\n").as_bytes())
    });

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn a_key_is_only_renewed_for_a_site_that_moved_and_is_this_consoles(app: Application) -> laravel::Result<()> {
    let (user, site_move) = moved_here().await?;
    let world = World::new();
    world.lock().unwrap().owner = Some("third.example.com".to_owned());
    let _http = fake(&world);
    let _processes = server_with_env(process::result().output("Saved the .env.\n"));

    app.post(format!("/moves/{}/key", site_move.id)).acting_as(&user).await;
    let mut failed = SiteMove::query().first_or_fail().await?;
    assert_eq!(failed.key_status, Some(SetupStatus::Failed));

    update!(failed {
        key_status: None,
        switched_at: None
    })
    .await?;
    app.post(format!("/moves/{}/key", site_move.id)).acting_as(&user).await;
    assert_eq!(SiteMove::query().first_or_fail().await?.key_status, None);
    assert!(world.lock().unwrap().asked.is_empty());

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn the_sites_page_leads_to_its_move_until_that_is_finished(app: Application) -> laravel::Result<()> {
    let (user, mut site_move) = moved_here().await?;
    let world = World::new();
    world.lock().unwrap().switch = Some("forwarding");
    let _http = fake(&world);
    let _processes = process::fake();
    let page = async || {
        app.get("/sites/shop")
            .acting_as(&user)
            .await
            .assert_ok()
            .assert_inertia()
            .reload_only(&["unfinished_move"])
            .await
    };

    page().await.equals("unfinished_move.id", site_move.id);

    // The other Console forgets the move once the old copy is gone, but the old key still works.
    world.lock().unwrap().copy_removed = true;
    page().await.equals("unfinished_move.id", site_move.id);
    assert!(SiteMove::query().first_or_fail().await?.copy_removed_at.is_some());

    update!(site_move {
        key_status: Some(SetupStatus::Succeeded)
    })
    .await?;
    page().await.equals("unfinished_move", Value::Null);

    Ok(())
}
