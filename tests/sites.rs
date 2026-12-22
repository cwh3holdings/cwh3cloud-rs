use app::models::{Deployment, DeploymentKind, DeploymentStatus, DeploymentTrigger, SetupStatus, Site, SiteKind, User};
use app::testing::fake_repository;
use laravel::http::client;
use laravel::model::create;
use laravel::process;
use laravel::testing::prelude::*;
use serde_json::json;

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";

const FORM: [(&str, &str); 5] = [
    ("name", "demo"),
    ("kind", "rust"),
    ("repository", "example/demo"),
    ("branch", "main"),
    ("domain", "Demo.Example.com"),
];

#[laravel::test]
async fn creating_a_site_runs_the_server_script_and_saves_it(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let _http = fake_repository(false, true);
    let processes = process::fake().with("sudo -n /opt/cwh3/bin/cwh3-site-create *", "port=8102\n");

    app.post("/sites")
        .acting_as(&user)
        .from("/sites/create")
        .form(FORM)
        .await
        .assert_redirect_to("/sites/demo");

    processes.assert_ran("sudo -n /opt/cwh3/bin/cwh3-site-create demo demo.example.com");
    let site = Site::query().filter(Site::name.eq("demo")).first_or_fail().await?;
    assert_eq!(site.port, 8102);
    assert_eq!(site.kind, SiteKind::Rust);
    assert_eq!(site.domain, "demo.example.com");
    assert_eq!(site.setup_status, Some(SetupStatus::Succeeded));
    assert!(
        site.setup_output
            .contains("The Shared Server set up the Site on port 8102.")
    );

    app.get("/sites/demo")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("sites/Show")
        .equals("site.repository", "example/demo")
        .equals("database", serde_json::Value::Null);

    Ok(())
}

const PHP_FORM: [(&str, &str); 5] = [
    ("name", "shop"),
    ("kind", "php"),
    ("repository", "example/shop"),
    ("branch", "main"),
    ("domain", "shop.example.com"),
];

#[laravel::test]
async fn a_php_site_is_set_up_and_deployed(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let assets = "https://api.github.com/repos/example/shop/releases/assets";
    let digest = "a".repeat(64);
    let _http = fake_repository(true, false)
        .with("releases/assets/2", format!("{digest}  site-build.tar.gz\n"))
        .with("releases/assets/1", "the build")
        .with(
            "api.github.com/repos/example/shop/releases*",
            json!([{
                "tag_name": "build-bbbbbbbbbbbb",
                "body": "branch=main",
                "published_at": "2026-12-22T09:00:00Z",
                "assets": [
                    { "name": "site-build.tar.gz", "url": format!("{assets}/1") },
                    { "name": "site-build.tar.gz.sha256", "url": format!("{assets}/2") },
                ],
            }]),
        );
    let processes = process::fake()
        .with("sha256sum", format!("{digest}  -\n"))
        .with(
            "systemctl show cwh3-site-shop.service *",
            "Id=cwh3-site-shop.service\nActiveState=active\nSubState=running\nUnitFileState=enabled\nResult=success\n",
        )
        .with("sudo -n /opt/cwh3/bin/cwh3-site-create *", "port=8103\n")
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-queue shop status",
            "enabled=no\nworker=inactive\nwatcher=active\n",
        )
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-schedule shop status",
            "enabled=yes\nstate=inactive\nlast_run=\nlast_exit=\n",
        )
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-deploy shop",
            "release=20261222090000-bbbbbbbbbbbb\n",
        );

    app.post("/sites")
        .acting_as(&user)
        .from("/sites/create")
        .form(PHP_FORM)
        .await
        .assert_redirect_to("/sites/shop");

    processes.assert_ran("sudo -n /opt/cwh3/bin/cwh3-site-create shop shop.example.com php");
    processes.assert_ran("sudo -n /opt/cwh3/bin/cwh3-site-deploy shop");
    let site = Site::query().filter(Site::name.eq("shop")).first_or_fail().await?;
    assert_eq!(site.kind, SiteKind::Php);
    assert_eq!(site.port, 8103);
    assert_eq!(site.setup_status, Some(SetupStatus::Succeeded));
    assert_eq!(site.live_release.as_deref(), Some("20261222090000-bbbbbbbbbbbb"));
    assert_eq!(site.live_commit.as_deref(), Some("bbbbbbbbbbbb"));

    app.get("/sites/shop")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("site.kind", "php")
        .equals("deployments.0.status", "succeeded")
        .equals("service_rows.1.label", "PHP (its own service)")
        .equals("service_rows.1.state", "Running")
        .equals("service_rows.3.label", "Queue")
        .equals("service_rows.3.state", "Off")
        .equals("service_rows.3.href", "/sites/shop/queue")
        .equals("service_rows.4.label", "Scheduler")
        .equals("service_rows.4.state", "On")
        .equals("service_rows.4.href", "/sites/shop/scheduler");

    Ok(())
}

fn form_without_kind(kind: Option<(&'static str, &'static str)>) -> Vec<(&'static str, &'static str)> {
    FORM.into_iter()
        .filter(|(name, _)| *name != "kind")
        .chain(kind)
        .collect()
}

#[laravel::test]
async fn nothing_is_set_up_until_the_page_has_shown_what_the_repository_holds(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let _http = fake_repository(true, false);
    let processes = process::fake();

    for kind in [None, Some(("kind", "rust")), Some(("kind", "node"))] {
        app.post("/sites")
            .acting_as(&user)
            .from("/sites/create")
            .form(form_without_kind(kind))
            .await
            .assert_redirect_back_with_errors(&["kind"]);
    }

    processes.assert_nothing_ran();
    assert_eq!(Site::query().count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn a_repository_that_cannot_tell_leaves_the_choice_to_the_person(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let processes = process::fake().with("sudo -n /opt/cwh3/bin/cwh3-site-create *", "port=8102\n");

    let http = fake_repository(true, true);
    app.post("/sites")
        .acting_as(&user)
        .from("/sites/create")
        .form(form_without_kind(None))
        .await
        .assert_redirect_back_with_errors(&["kind"]);
    processes.assert_nothing_ran();
    drop(http);

    let _http = fake_repository(false, false);
    app.post("/sites")
        .acting_as(&user)
        .from("/sites/create")
        .form(form_without_kind(Some(("kind", "php"))))
        .await
        .assert_redirect_to("/sites/demo");
    processes.assert_ran("sudo -n /opt/cwh3/bin/cwh3-site-create demo demo.example.com php");

    Ok(())
}

#[laravel::test]
async fn the_create_page_is_told_what_a_repository_holds(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let check = "/repositories/kind?repository=example%2Fdemo&branch=develop";

    let http = fake_repository(true, false);
    app.get(check)
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_json(json!({ "kind": "php", "question": null, "problem": null }));
    http.assert_sent(|request| request.url().ends_with("/contents/composer.json?ref=develop"));
    drop(http);

    let http = fake_repository(false, true);
    app.get(check)
        .acting_as(&user)
        .await
        .assert_json(json!({ "kind": "rust", "question": null, "problem": null }));
    drop(http);

    let http = fake_repository(true, true);
    let answer = app.get(check).acting_as(&user).await;
    answer.assert_ok().assert_json(json!({
        "kind": null,
        "question": "develop has both a composer.json that requires laravel/framework and a Cargo.toml that uses \
                     laravel-rust, so the Console can't tell which one this Site runs.",
        "problem": null,
    }));
    drop(http);

    let http = client::fake()
        .with("api.github.com/repos/example/demo/installation", 404)
        .with("api.github.com/repos/example/demo", 404)
        .with("api.github.com/app", 500);
    app.get(check).acting_as(&user).await.assert_ok().assert_json(json!({
        "kind": null,
        "question": null,
        "problem": "The Console's GitHub App can't see this repository yet. Give it access, then try again.",
    }));
    drop(http);

    Ok(())
}

#[laravel::test]
async fn a_repository_the_github_app_cannot_see_is_rejected(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let _http = client::fake()
        .with("api.github.com/repos/example/demo/installation", 404)
        .with(
            "api.github.com/app",
            json!({ "html_url": "https://github.com/apps/test-console" }),
        );
    let processes = process::fake();

    app.post("/sites")
        .acting_as(&user)
        .from("/sites/create")
        .form(FORM)
        .await
        .assert_redirect_back_with_errors(&["repository"])
        .assert_invalid_messages(&[(
            "repository",
            "Give it access at https://github.com/apps/test-console/installations/new",
        )]);

    processes.assert_nothing_ran();
    assert_eq!(Site::query().count().await?, 0);

    Ok(())
}

fn app_without_github() -> Application {
    app::testing::configure()
        .with_envs([("GITHUB_APP_CLIENT_ID", "")])
        .create()
}

#[laravel::test(app = app_without_github)]
async fn no_site_is_created_until_the_github_app_is_set_up(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let http = client::fake();
    let processes = process::fake();

    app.post("/sites")
        .acting_as(&user)
        .from("/sites/create")
        .form(FORM)
        .await
        .assert_redirect_back_with_errors(&["repository"])
        .assert_invalid_messages(&[("repository", "The GitHub App is not set up yet")]);

    http.assert_nothing_sent();
    processes.assert_nothing_ran();

    // A Site that's already there can't be deployed until it is.
    laravel::model::create!(Site {
        name: "demo",
        repository: "example/demo",
        domain: "demo.example.com",
        port: 8101
    })
    .await?;
    app.get("/sites/demo")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("github_is_configured", false);

    Ok(())
}

#[laravel::test]
async fn reserved_and_badly_formed_names_are_rejected(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let _http = client::fake();
    let processes = process::fake();

    for name in ["console", "Bad-Name", "x"] {
        app.post("/sites")
            .acting_as(&user)
            .from("/sites/create")
            .form([
                ("name", name),
                ("kind", "rust"),
                ("repository", "example/demo"),
                ("branch", "main"),
                ("domain", "demo.example.com"),
            ])
            .await
            .assert_redirect_back_with_errors(&["name"]);
    }

    processes.assert_nothing_ran();

    Ok(())
}

#[laravel::test]
async fn a_failed_server_script_keeps_the_site_with_its_log(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let _http = fake_repository(false, true);
    let _processes = process::fake().with(
        "sudo *",
        process::result()
            .error_output("'demo' is already a user on this server.\n")
            .exit_code(65),
    );

    app.post("/sites")
        .acting_as(&user)
        .from("/sites/create")
        .form(FORM)
        .await
        .assert_redirect_to("/sites/demo");

    let site = Site::query().filter(Site::name.eq("demo")).first_or_fail().await?;
    assert_eq!(site.setup_status, Some(SetupStatus::Failed));
    assert_eq!(site.port, 0);
    assert!(site.setup_output.contains("'demo' is already a user on this server."));
    assert!(site.setup_output.contains("Setting up the Site on the server failed."));

    Ok(())
}

#[laravel::test]
async fn a_failed_setup_can_be_tried_again(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let _http = fake_repository(false, true);
    let failing = process::fake().with("sudo *", process::result().exit_code(1));

    app.post("/sites")
        .acting_as(&user)
        .from("/sites/create")
        .form(FORM)
        .await;
    drop(failing);

    let processes = process::fake().with("sudo -n /opt/cwh3/bin/cwh3-site-create *", "port=8102\n");

    app.post("/sites/demo/setup")
        .acting_as(&user)
        .from("/sites/demo")
        .await
        .assert_redirect_to("/sites/demo");

    processes.assert_ran("sudo -n /opt/cwh3/bin/cwh3-site-create demo demo.example.com");
    let site = Site::query().filter(Site::name.eq("demo")).first_or_fail().await?;
    assert_eq!(site.setup_status, Some(SetupStatus::Succeeded));
    assert_eq!(site.port, 8102);

    Ok(())
}

#[laravel::test]
async fn a_site_made_before_setups_were_recorded_can_finish_its_setup(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let site = Site::factory().create().await?;
    assert!(site.setup_status.is_none());
    assert!(!site.can_use_storage());
    create!(Deployment {
        site_id: site.id,
        kind: DeploymentKind::Deploy,
        trigger: DeploymentTrigger::Manual,
        status: DeploymentStatus::Succeeded,
    })
    .await?;
    let processes = process::fake().with(
        "sudo -n /opt/cwh3/bin/cwh3-site-create *",
        format!("port={}\n", site.port),
    );

    app.post(format!("/sites/{}/setup", site.name))
        .acting_as(&user)
        .from(&format!("/sites/{}", site.name))
        .await
        .assert_redirect_to(format!("/sites/{}", site.name));

    processes.assert_ran(&format!(
        "sudo -n /opt/cwh3/bin/cwh3-site-create {} {}",
        site.name, site.domain
    ));
    let site = Site::find_or_fail(site.id).await?;
    assert_eq!(site.setup_status, Some(SetupStatus::Succeeded));
    assert!(site.setup_output.contains("wasn't deployed again"));
    assert!(site.can_use_storage());
    assert_eq!(
        Deployment::query()
            .filter(Deployment::site_id.eq(site.id))
            .count()
            .await?,
        1
    );

    Ok(())
}

#[laravel::test]
async fn a_finished_setup_is_not_run_again(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let _http = fake_repository(false, true);
    let _first = process::fake().with("sudo -n /opt/cwh3/bin/cwh3-site-create *", "port=8102\n");

    app.post("/sites")
        .acting_as(&user)
        .from("/sites/create")
        .form(FORM)
        .await;

    let processes = process::fake();
    app.post("/sites/demo/setup")
        .acting_as(&user)
        .from("/sites/demo")
        .await
        .assert_redirect_to("/sites/demo");

    processes.assert_nothing_ran();

    Ok(())
}

#[laravel::test]
async fn a_renamed_repository_can_be_entered_on_the_site_page(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let site = Site::factory().create().await?;
    let _http = app::testing::fake_github();

    app.put(format!("/sites/{}/repository", site.name))
        .acting_as(&user)
        .from(&format!("/sites/{}", site.name))
        .form([("repository", "example/renamed")])
        .await
        .assert_redirect_to(format!("/sites/{}", site.name));

    let site = Site::find_or_fail(site.id).await?;
    assert_eq!(site.repository, "example/renamed");

    Ok(())
}

#[laravel::test]
async fn a_repository_the_github_app_cannot_read_is_not_switched_to(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let site = Site::factory().create().await?;
    let _http = client::fake()
        .with("api.github.com/repos/example/elsewhere/installation", 404)
        .with(
            "api.github.com/app",
            json!({ "html_url": "https://github.com/apps/test-console" }),
        );

    app.put(format!("/sites/{}/repository", site.name))
        .acting_as(&user)
        .from(&format!("/sites/{}", site.name))
        .form([("repository", "example/elsewhere")])
        .await
        .assert_redirect_back_with_errors(&["repository"]);

    let unchanged = Site::find_or_fail(site.id).await?;
    assert_eq!(unchanged.repository, site.repository);

    Ok(())
}

const CONNECT: [(&str, &str); 3] = [("name", "demo"), ("repository", "example/demo"), ("branch", "main")];

#[laravel::test]
async fn a_site_made_on_the_server_by_hand_can_be_connected(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let _http = client::fake().with("api.github.com/*", 200);
    let processes = process::fake()
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-inspect demo site",
            "port=8104\nkind=rust\ndomain=demo.example.com\nserve=www.demo.example.com\nredirect=old.example.com\nrelease=20261217T010000Z-abc\n",
        )
        .with("sudo -n /opt/cwh3/bin/cwh3-site-create *", "port=8104\n")
        .with("sudo *", "");

    app.post("/sites/connect")
        .acting_as(&user)
        .from("/sites/create")
        .form(CONNECT)
        .await
        .assert_redirect_to("/sites/demo");

    let site = Site::query().filter(Site::name.eq("demo")).first_or_fail().await?;
    assert_eq!(site.port, 8104);
    assert_eq!(site.domain, "demo.example.com");
    assert_eq!(site.aliases.0, ["www.demo.example.com"]);
    assert_eq!(site.redirect_domains.0, ["old.example.com"]);
    assert_eq!(site.live_release.as_deref(), Some("20261217T010000Z-abc"));
    assert_eq!(site.setup_status, Some(SetupStatus::Succeeded));
    assert!(site.setup_output.contains("already running 20261217T010000Z-abc"));
    processes.assert_ran(
        "sudo -n /opt/cwh3/bin/cwh3-site-domains demo main demo.example.com serve www.demo.example.com redirect old.example.com",
    );
    processes.assert_not_ran("sudo -n /opt/cwh3/bin/cwh3-site-deploy *");

    Ok(())
}

#[laravel::test]
async fn only_a_site_the_server_has_can_be_connected(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let _http = client::fake().with("api.github.com/*", 200);
    let _processes = process::fake().with(
        "sudo -n /opt/cwh3/bin/cwh3-site-inspect demo site",
        process::result()
            .error_output("There is no Site called 'demo'.\n")
            .exit_code(65),
    );

    app.post("/sites/connect")
        .acting_as(&user)
        .from("/sites/create")
        .form(CONNECT)
        .await
        .assert_invalid_in("connect", &["name"]);

    assert!(Site::query().filter(Site::name.eq("demo")).first().await?.is_none());

    Ok(())
}

#[laravel::test]
async fn a_site_is_not_connected_with_a_domain_another_site_has(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let _http = client::fake().with("api.github.com/*", 200);
    laravel::model::create!(Site {
        name: "other",
        repository: "example/other",
        domain: "www.demo.example.com",
        port: 8105
    })
    .await?;
    let _processes = process::fake().with(
        "sudo -n /opt/cwh3/bin/cwh3-site-inspect demo site",
        "port=8104\ndomain=demo.example.com\nserve=www.demo.example.com\n",
    );

    app.post("/sites/connect")
        .acting_as(&user)
        .from("/sites/create")
        .form(CONNECT)
        .await
        .assert_invalid_in("connect", &["name"]);

    assert!(Site::query().filter(Site::name.eq("demo")).first().await?.is_none());

    Ok(())
}
