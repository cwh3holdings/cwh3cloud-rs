use app::jobs::CopySiteHere;
use app::models::{Deployment, SetupStatus, Site, SiteMove, User};
use app::support::site_removal;
use app::testing::fake_repository;
use laravel::http::client::{self, HttpFake};
use laravel::model::create;
use laravel::process;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";
const CODE: &str = "cwh3_move_abcdefghijklmnopqrstuvwxyz";
const COMMIT: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn app_with_aws() -> Application {
    app::testing::configure()
        .with_envs([
            ("APP_URL", "https://new.example.com"),
            ("AWS_ACCESS_KEY_ID", "AKIDEXAMPLE"),
            ("AWS_SECRET_ACCESS_KEY", "not-a-real-secret"),
        ])
        .create()
}

async fn a_move() -> laravel::Result<SiteMove> {
    create!(SiteMove {
        site_name: "shop",
        from_console: "old.example.com",
        token: "the-token",
    })
    .await
}

fn approved() -> Value {
    json!({"status": "approved", "site": {
        "name": "shop",
        "kind": "php",
        "domains": ["shop.example.com"],
        "redirect_domains": ["www.shop.example.com"],
        "repository": "example/shop",
        "branch": "main",
        "live_commit": COMMIT,
        "database_bytes": 1024,
        "server_packages": [],
        "storage_bucket": "a-field-this-version-does-not-use",
    }})
}

fn with_builds(fake: HttpFake, of_live_commit: bool, any: bool) -> HttpFake {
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
    let live = if of_live_commit {
        client::response().json(release.clone())
    } else {
        client::response().status(404)
    };

    fake.with("api.github.com/repos/example/shop/releases/tags/*", live)
        .with(
            "api.github.com/repos/example/shop/releases?*",
            client::response().json(if any { json!([release]) } else { json!([]) }),
        )
}

/// The state of one check on the move's page.
fn state_of(checks: &Value, label: &str) -> String {
    checks
        .as_array()
        .and_then(|checks| checks.iter().find(|check| check["label"] == label))
        .map(|check| check["state"].as_str().unwrap_or_default().to_owned())
        .unwrap_or_else(|| panic!("There is no check called {label} in {checks}"))
}

#[laravel::test(app = app_with_aws)]
async fn a_code_is_swapped_for_a_token_with_proof_of_the_aws_account(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let http = client::fake().with(
        "https://old.example.com/moves/connect",
        client::response().json(json!({"token": "the-token", "site": "shop"})),
    );

    app.post("/moves")
        .acting_as(&user)
        .form([("console", "https://old.example.com/"), ("code", CODE)])
        .await
        .assert_redirect();

    http.assert_sent(|request| {
        let body: Value = request.json().unwrap_or_default();
        let authorization = body["authorization"].as_str().unwrap_or_default();
        request.url() == "https://old.example.com/moves/connect"
            && body["code"] == CODE
            && body["server"] == "new.example.com"
            && authorization.contains("/us-east-1/sts/aws4_request, SignedHeaders=host;x-amz-date;x-cwh3-move-from;x-cwh3-move-to, Signature=")
            && !String::from_utf8_lossy(request.body()).contains("not-a-real-secret")
    });
    let site_move = SiteMove::query().first_or_fail().await?;
    assert_eq!(site_move.site_name, "shop");
    assert_eq!(site_move.from_console, "old.example.com");
    assert_eq!(*site_move.token, "the-token");

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn the_other_consoles_refusal_is_shown_and_nothing_is_saved(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    for (status, message, shown) in [
        (
            404,
            "This move code is wrong, already used or expired.",
            "This move code is wrong, already used or expired.",
        ),
        (
            422,
            "Both servers have to be in the same AWS account.",
            "Both servers have to be in the same AWS account.",
        ),
        (
            404,
            "The route moves/connect could not be found.",
            "old.example.com can't move Sites. Check the address, or update that Console first.",
        ),
    ] {
        let _http = client::fake().with(
            "https://old.example.com/moves/connect",
            client::response().status(status).json(json!({"message": message})),
        );
        app.post("/moves")
            .acting_as(&user)
            .from("/moves/create")
            .form([("console", "old.example.com"), ("code", CODE)])
            .await
            .assert_invalid_messages(&[("code", shown)]);
    }
    assert_eq!(SiteMove::query().count().await?, 0);

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn a_site_cant_be_moved_from_this_console_to_itself(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;

    app.post("/moves")
        .acting_as(&user)
        .from("/moves/create")
        .form([("console", "new.example.com"), ("code", CODE)])
        .await
        .assert_invalid(&["console"]);

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn nothing_is_known_until_the_other_console_approves(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let site_move = a_move().await?;
    for (answer, state) in [
        (client::response().json(json!({"status": "waiting"})), "waiting"),
        (
            client::response().status(401).json(json!({"message": "Ended"})),
            "ended",
        ),
        (client::response().status(500), "unreachable"),
    ] {
        let http = client::fake().with("https://old.example.com/moves/site", answer);
        app.get(format!("/moves/{}", site_move.id))
            .acting_as(&user)
            .await
            .assert_ok()
            .assert_inertia()
            .component("moves/Show")
            .equals("state", state)
            .equals("facts", Value::Null);
        http.assert_sent(|request| request.has_header("authorization", "Bearer the-token"));
    }

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn a_site_that_fits_passes_the_checks(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let site_move = a_move().await?;
    let _http = with_builds(fake_repository(true, false), true, true).with(
        "https://old.example.com/moves/site",
        client::response().json(approved()),
    );

    let page = app.get(format!("/moves/{}", site_move.id)).acting_as(&user).await;
    let checks = page
        .assert_ok()
        .assert_inertia()
        .prop("checks")
        .cloned()
        .unwrap_or_default();
    for label in ["Site name", "Domains", "GitHub repo", "Build", "Server packages"] {
        assert_eq!(state_of(&checks, label), "ok", "{checks}");
    }

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn what_stands_in_the_way_is_named(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let site_move = a_move().await?;
    create!(Site {
        name: "shop",
        repository: "example/other",
        branch: "main",
        domain: "www.shop.example.com",
        port: 8101,
    })
    .await?;
    let mut answer = approved();
    answer["site"]["server_packages"] = json!(["imagemagick"]);
    let _http = with_builds(fake_repository(true, false), false, false)
        .with("https://old.example.com/moves/site", client::response().json(answer));

    let page = app.get(format!("/moves/{}", site_move.id)).acting_as(&user).await;
    let checks = page
        .assert_ok()
        .assert_inertia()
        .prop("checks")
        .cloned()
        .unwrap_or_default();
    for label in ["Site name", "Domains", "Build"] {
        assert_eq!(state_of(&checks, label), "problem", "{checks}");
    }
    assert_eq!(state_of(&checks, "Server packages"), "note");

    Ok(())
}

/// The Build check of a repo without Builds, given its two possible workflow files.
async fn build_check_with(app: &Application, build: Option<&str>, other: Option<&str>) -> laravel::Result<Value> {
    build_check_after(app, build, other, "2026-01-01T00:00:00Z", None).await
}

/// The same, with the time of the branch's newest commit and the notes of its failed Build.
async fn build_check_after(
    app: &Application,
    build: Option<&str>,
    other: Option<&str>,
    committed_at: &str,
    failure: Option<&str>,
) -> laravel::Result<Value> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let site_move = a_move().await?;
    let file = |content: Option<&str>| match content {
        Some(content) => client::response().body(content.to_owned()),
        None => client::response().status(404),
    };
    let failed = match failure {
        Some(notes) => client::response().json(json!({
            "tag_name": "build-failed-bbbbbbbbbbbb", "published_at": committed_at, "body": notes, "assets": [],
        })),
        None => client::response().status(404),
    };
    let fake = fake_repository(true, false)
        .with("api.github.com/repos/example/shop/releases/tags/build-failed-*", failed)
        .with(
            "api.github.com/repos/example/shop/commits?*",
            client::response().json(json!([{"sha": "b".repeat(40), "commit": {"committer": {"date": committed_at}}}])),
        );
    let _http = with_builds(fake, false, false)
        .with(
            "api.github.com/repos/example/shop/contents/.github/workflows/build.yml?*",
            file(build),
        )
        .with(
            "api.github.com/repos/example/shop/contents/.github/workflows/cwh3-build.yml?*",
            file(other),
        )
        .with(
            "https://old.example.com/moves/site",
            client::response().json(approved()),
        );

    let page = app.get(format!("/moves/{}", site_move.id)).acting_as(&user).await;
    let checks = page
        .assert_ok()
        .assert_inertia()
        .prop("checks")
        .cloned()
        .unwrap_or_default();

    Ok(checks
        .as_array()
        .and_then(|checks| checks.iter().find(|check| check["label"] == "Build"))
        .cloned()
        .unwrap_or_default())
}

#[laravel::test(app = app_with_aws)]
async fn a_repo_without_the_build_file_can_add_it_from_the_page(app: Application) -> laravel::Result<()> {
    let check = build_check_with(&app, None, None).await?;
    assert_eq!(check["state"], "problem", "{check}");
    assert_eq!(check["file"]["path"], ".github/workflows/build.yml");
    let url = check["link"]["url"].as_str().unwrap_or_default();
    assert!(
        url.starts_with("https://github.com/example/shop/new/main?filename="),
        "{url}"
    );

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn a_build_yml_that_does_something_else_is_left_alone(app: Application) -> laravel::Result<()> {
    let check = build_check_with(&app, Some("name: Build the mobile app"), None).await?;
    assert_eq!(check["file"]["path"], ".github/workflows/cwh3-build.yml", "{check}");

    Ok(())
}

const CALLS_THE_WORKFLOW: &str = "uses: cwh3holdings/cwh3cloud-rs/.github/workflows/build-php-site.yml@main";

#[laravel::test(app = app_with_aws)]
async fn a_repo_with_the_build_file_waits_for_github(app: Application) -> laravel::Result<()> {
    let now = laravel::time::Timestamp::now().to_string();
    let check = build_check_after(&app, None, Some(CALLS_THE_WORKFLOW), &now, None).await?;
    assert_eq!(check["state"], "waiting", "{check}");
    assert!(check["file"].is_null(), "{check}");
    assert_eq!(check["link"]["url"], "https://github.com/example/shop/actions");

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn a_failed_build_says_why(app: Application) -> laravel::Result<()> {
    let now = laravel::time::Timestamp::now().to_string();
    let notes = "These PHP packages have security holes: a/b.\n\nhttps://github.com/run\n\nbranch=main";
    let check = build_check_after(&app, Some(CALLS_THE_WORKFLOW), None, &now, Some(notes)).await?;
    assert_eq!(check["state"], "problem", "{check}");
    assert_eq!(
        check["detail"],
        "GitHub couldn't build the app. These PHP packages have security holes: a/b."
    );

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn an_update_github_prepared_can_be_merged_from_the_page(app: Application) -> laravel::Result<()> {
    let now = laravel::time::Timestamp::now().to_string();
    let notes = "a/b has a security hole.\n\nbranch=main\nupdates=cwh3-security-updates/main";
    let check = build_check_after(&app, Some(CALLS_THE_WORKFLOW), None, &now, Some(notes)).await?;
    assert_eq!(check["state"], "problem", "{check}");
    assert_eq!(
        check["link"]["url"],
        "https://github.com/example/shop/compare/main...cwh3-security-updates/main?expand=1"
    );

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn a_build_that_never_came_stops_waiting(app: Application) -> laravel::Result<()> {
    let check = build_check_with(&app, Some(CALLS_THE_WORKFLOW), None).await?;
    assert_eq!(check["state"], "problem", "{check}");

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn a_move_can_be_cancelled(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let site_move = a_move().await?;

    app.delete(format!("/moves/{}", site_move.id))
        .acting_as(&user)
        .await
        .assert_redirect_to("/sites/create");
    assert_eq!(SiteMove::query().count().await?, 0);

    Ok(())
}

const ENV: &str = "APP_KEY=base64:old-app-key\nDB_HOST=127.0.0.1\nDB_PASSWORD=old-password\n";
const DATABASE_LINK: &str = "https://backups.s3.amazonaws.com/shop.dump?X-Amz-Signature=secret-one";
const FILES_LINK: &str = "https://backups.s3.amazonaws.com/shop.tar.gz?X-Amz-Signature=secret-two";

/// The other Console, with copying allowed and its answer to "is the copy ready?".
fn handing_over(copy: Value) -> HttpFake {
    let mut site = approved();
    site["may_copy"] = json!(true);
    with_builds(fake_repository(true, false), true, true)
        .with("https://old.example.com/moves/site", client::response().json(site))
        .with("https://old.example.com/moves/copy", client::response().json(copy))
}

fn a_ready_copy() -> Value {
    json!({
        "status": "succeeded",
        "copy": "20261228T031500Z",
        "links": {"database": DATABASE_LINK, "files": FILES_LINK},
        "env": ENV,
    })
}

#[laravel::test(app = app_with_aws)]
async fn a_trial_copy_is_loaded_and_deployed_without_touching_dns(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let site_move = a_move().await?;
    let http = handing_over(a_ready_copy());
    let processes = process::fake()
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-create shop shop.example.com php",
            "port=8107\n",
        )
        .with("sudo -n /opt/cwh3/bin/cwh3-site-env shop show", "APP_KEY=new\n")
        .with("sudo -n /opt/cwh3/bin/cwh3-site-env shop save *", "Saved the .env.\n")
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-receive shop",
            "Copied the database and 3 files.\n",
        );

    app.post(format!("/moves/{}/copy", site_move.id)).acting_as(&user).await;
    // The other server was only asked for a copy so far. The worker looks again a little later.
    let asked = SiteMove::query().first_or_fail().await?;
    assert!(asked.handover_asked && asked.is_copying());
    CopySiteHere { site_move: asked }.dispatch().await?;

    let site = Site::first_where(Site::name.eq("shop")).await?.expect("the trial copy");
    assert_eq!(site.moving_from.as_deref(), Some("old.example.com"));
    assert_eq!(site.setup_status, Some(SetupStatus::Succeeded));
    assert_eq!(site.port, 8107);
    assert_eq!(site.redirect_domains.0, ["www.shop.example.com"]);
    assert!(!site.auto_deploy);
    processes.assert_ran("sudo -n /opt/cwh3/bin/cwh3-site-receive shop");
    let deployment = Deployment::query().first_or_fail().await?;
    assert!(deployment.commit.is_some_and(|commit| COMMIT.starts_with(&commit)));
    http.assert_not_sent(|request| request.url().contains("route53"));

    let site_move = SiteMove::query().first_or_fail().await?;
    assert_eq!(
        site_move.copy_status,
        Some(SetupStatus::Succeeded),
        "{}",
        site_move.copy_output
    );
    for secret in ["old-app-key", "old-password", "secret-one", "secret-two"] {
        assert!(!site_move.copy_output.contains(secret));
        assert!(!site.setup_output.contains(secret));
    }

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn a_copy_the_other_server_couldnt_make_says_why(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let site_move = a_move().await?;
    let _http = handing_over(json!({"status": "failed", "output": "BACKUP_BUCKET is not set"}));
    let _processes = process::fake();

    app.post(format!("/moves/{}/copy", site_move.id)).acting_as(&user).await;
    // The other server was only asked for a copy so far. The worker looks again a little later.
    let asked = SiteMove::query().first_or_fail().await?;
    assert!(asked.handover_asked && asked.is_copying());
    CopySiteHere { site_move: asked }.dispatch().await?;

    let site_move = SiteMove::query().first_or_fail().await?;
    assert_eq!(site_move.copy_status, Some(SetupStatus::Failed));
    assert!(site_move.copy_output.contains("BACKUP_BUCKET is not set"));
    assert_eq!(Site::query().count().await?, 0);

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn nothing_is_copied_before_the_other_console_allows_it(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let site_move = a_move().await?;
    let http = with_builds(fake_repository(true, false), true, true).with(
        "https://old.example.com/moves/site",
        client::response().json(approved()),
    );

    app.post(format!("/moves/{}/copy", site_move.id)).acting_as(&user).await;

    assert!(SiteMove::query().first_or_fail().await?.copy_status.is_none());
    http.assert_not_sent(|request| request.url().ends_with("/moves/copy"));

    Ok(())
}

async fn a_trial_copy() -> laravel::Result<Site> {
    create!(Site {
        name: "shop",
        repository: "example/shop",
        domain: "shop.example.com",
        port: 8107,
        moving_from: Some("old.example.com".to_owned()),
        setup_status: Some(SetupStatus::Succeeded),
        storage_status: Some(SetupStatus::Succeeded),
        storage_bucket: Some("shop-files".to_owned()),
        cdn_distribution_id: Some("E123".to_owned()),
    })
    .await
}

#[laravel::test(app = app_with_aws)]
async fn a_trial_copy_cant_act_as_the_real_site(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let site = a_trial_copy().await?;
    let processes = process::fake();

    for path in ["queue", "scheduler", "realtime"] {
        app.post(format!("/sites/shop/{path}"))
            .acting_as(&user)
            .form([("action", "on")])
            .await
            .assert_redirect();
    }
    for path in ["setup", "storage", "email", "cdn"] {
        app.post(format!("/sites/shop/{path}")).acting_as(&user).await;
    }

    processes.assert_nothing_ran();
    let after = Site::query().first_or_fail().await?;
    assert_eq!(after.setup_status, Some(SetupStatus::Succeeded));
    assert_eq!(after.email_status, None);
    // Removing it never offers what the real Site uses, and the server refuses what isn't offered.
    let keys: Vec<String> = site_removal::leftovers(&site)
        .into_iter()
        .map(|left| left.key)
        .collect();
    assert_eq!(keys, ["repository"]);

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn a_move_with_a_trial_copy_isnt_forgotten(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let site_move = a_move().await?;
    a_trial_copy().await?;

    app.delete(format!("/moves/{}", site_move.id)).acting_as(&user).await;

    assert_eq!(SiteMove::query().count().await?, 1);

    Ok(())
}
