use app::jobs::RunDeployment;
use app::models::{Deployment, DeploymentKind, DeploymentStatus, Site, User};
use laravel::model::create;
use laravel::process;
use laravel::queue;
use laravel::testing::prelude::*;
use serde_json::json;

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";
/// Where the GitHub API serves a release's assets: 1 is the Build, 2 its checksum.
const ASSETS: &str = "https://api.github.com/repos/example/demo/releases/assets";

fn releases() -> serde_json::Value {
    json!([{
        "tag_name": "build-bbbbbbbbbbbb",
        "published_at": "2026-12-12T09:00:00Z",
        "assets": [
            { "name": "site-build.tar.gz", "url": format!("{ASSETS}/1") },
            { "name": "site-build.tar.gz.sha256", "url": format!("{ASSETS}/2") },
        ],
    }])
}

async fn demo_site() -> laravel::Result<Site> {
    create!(Site {
        name: "demo",
        repository: "example/demo",
        domain: "demo.example.com",
        port: 8101
    })
    .await
}

#[laravel::test]
async fn deploying_installs_the_newest_build(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let site = demo_site().await?;
    let digest = "a".repeat(64);
    let _http = app::testing::fake_github()
        .with("releases/assets/2", format!("{digest}  site-build.tar.gz\n"))
        .with("releases/assets/1", "the build")
        .with("api.github.com/repos/example/demo/releases*", releases());
    let processes = process::fake().with("sha256sum", format!("{digest}  -\n")).with(
        "sudo -n /opt/cwh3/bin/cwh3-site-deploy demo",
        "Running migrations\nrelease=20261212230000-bbbbbbbbbbbb\n",
    );

    app.post("/sites/demo/deployments")
        .acting_as(&user)
        .await
        .assert_redirect_to("/sites/demo");

    processes.assert_ran("sudo -n /opt/cwh3/bin/cwh3-site-deploy demo");
    let site = Site::find_or_fail(site.id).await?;
    assert_eq!(site.live_release.as_deref(), Some("20261212230000-bbbbbbbbbbbb"));
    assert_eq!(site.live_commit.as_deref(), Some("bbbbbbbbbbbb"));
    let deployment = Deployment::query().first_or_fail().await?;
    assert_eq!(deployment.status, DeploymentStatus::Succeeded);
    assert_eq!(deployment.build_tag.as_deref(), Some("build-bbbbbbbbbbbb"));
    assert!(deployment.output.unwrap_or_default().contains("Running migrations"));

    Ok(())
}

#[laravel::test]
async fn a_build_that_fails_its_checksum_is_not_installed(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let site = demo_site().await?;
    let _http = app::testing::fake_github()
        .with("releases/assets/2", format!("{}  site-build.tar.gz\n", "a".repeat(64)))
        .with("releases/assets/1", "the build")
        .with("api.github.com/repos/example/demo/releases*", releases());
    let processes = process::fake().with("sha256sum", format!("{}  -\n", "b".repeat(64)));

    app.post("/sites/demo/deployments")
        .acting_as(&user)
        .await
        .assert_redirect_to("/sites/demo");

    assert!(processes.ran().iter().all(|process| process.program() != "sudo"));
    assert_eq!(Site::find_or_fail(site.id).await?.live_release, None);
    let deployment = Deployment::query().first_or_fail().await?;
    assert_eq!(deployment.status, DeploymentStatus::Failed);
    let output = deployment.output.unwrap_or_default();
    assert!(output.contains("doesn't match its checksum"), "{output}");

    Ok(())
}

#[laravel::test]
async fn reverting_switches_back_to_an_earlier_release(app: Application) -> laravel::Result<()> {
    let _http = laravel::http::client::fake();
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let site = create!(Site {
        name: "demo",
        repository: "example/demo",
        domain: "demo.example.com",
        port: 8101,
        live_release: Some("20261212230000-bbbbbbbbbbbb"),
    })
    .await?;
    let earlier = create!(Deployment {
        site_id: site.id,
        kind: DeploymentKind::Deploy,
        status: DeploymentStatus::Succeeded,
        release: Some("20261212220000-aaaaaaaaaaaa"),
    })
    .await?;
    let processes = process::fake().with("sudo *", "Reverted\n");

    app.get("/sites/demo")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("deployments.0.can_revert", true);

    app.post(format!("/sites/demo/deployments/{}/revert", earlier.id))
        .acting_as(&user)
        .await
        .assert_redirect_to("/sites/demo");

    processes.assert_ran("sudo -n /opt/cwh3/bin/cwh3-site-revert demo 20261212220000-aaaaaaaaaaaa");
    let site = Site::find_or_fail(site.id).await?;
    assert_eq!(site.live_release.as_deref(), Some("20261212220000-aaaaaaaaaaaa"));
    assert_eq!(site.live_commit.as_deref(), Some("aaaaaaaaaaaa"));

    Ok(())
}

#[laravel::test]
async fn only_one_deployment_runs_at_a_time(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let site = demo_site().await?;
    create!(Deployment {
        site_id: site.id,
        kind: DeploymentKind::Deploy,
        status: DeploymentStatus::Running
    })
    .await?;
    let queue = queue::fake();

    app.post("/sites/demo/deployments")
        .acting_as(&user)
        .await
        .assert_redirect_to("/sites/demo");

    queue.assert_not_pushed::<RunDeployment>();
    assert_eq!(Deployment::query().count().await?, 1);

    Ok(())
}

#[laravel::test]
async fn deploying_the_console_installs_its_own_build(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let site = create!(Site {
        name: Site::CONSOLE,
        repository: "example/console",
        domain: "console.example.com",
        port: 8001
    })
    .await?;
    let assets = "https://api.github.com/repos/example/console/releases/assets";
    let digest = "a".repeat(64);
    let _http = app::testing::fake_github()
        .with("releases/assets/2", format!("{digest}  console-build.tar.gz\n"))
        .with("releases/assets/1", "the build")
        .with(
            "api.github.com/repos/example/console/releases*",
            json!([{
                "tag_name": "build-cccccccccccc",
                "published_at": "2026-12-12T09:00:00Z",
                "assets": [
                    { "name": "console-build.tar.gz", "url": format!("{assets}/1") },
                    { "name": "console-build.tar.gz.sha256", "url": format!("{assets}/2") },
                ],
            }]),
        );
    let processes = process::fake().with("sha256sum", format!("{digest}  -\n")).with(
        "sudo -n /opt/cwh3/bin/cwh3-console-deploy build-cccccccccccc",
        "The Console restarts in a few seconds.\nrelease=build-cccccccccccc\n",
    );

    laravel::cache::put(
        app::support::console_update::CACHE_KEY,
        vec!["build-aaaaaaaaaaaa"],
        15.minutes(),
    )
    .await?;

    app.post("/sites/console/deployments")
        .acting_as(&user)
        .await
        .assert_redirect_to("/sites/console");

    processes.assert_ran("sudo -n /opt/cwh3/bin/cwh3-console-deploy build-cccccccccccc");
    // The test machine records no server setup, so nothing differs and no server update starts.
    processes.assert_not_ran("sudo -n /opt/cwh3/bin/cwh3-server-update");
    processes.assert_not_ran("sudo -n /opt/cwh3/bin/cwh3-site-deploy *");
    // The Dashboard asks GitHub again, rather than compare an old answer with the new Build.
    assert!(!laravel::cache::has(app::support::console_update::CACHE_KEY).await?);
    let site = Site::find_or_fail(site.id).await?;
    assert_eq!(site.live_release.as_deref(), Some("build-cccccccccccc"));
    assert_eq!(site.live_commit.as_deref(), Some("cccccccccccc"));

    Ok(())
}

#[laravel::test]
async fn deploying_the_build_the_console_already_runs_changes_nothing(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let mut site = create!(Site {
        name: Site::CONSOLE,
        repository: "example/console",
        domain: "console.example.com",
        port: 8001
    })
    .await?;
    laravel::model::update!(site {
        live_release: Some("build-cccccccccccc".to_owned()),
        live_commit: Some("cccccccccccc".to_owned()),
    })
    .await?;
    let assets = "https://api.github.com/repos/example/console/releases/assets";
    let _http = app::testing::fake_github().with(
        "api.github.com/repos/example/console/releases*",
        json!([{
            "tag_name": "build-cccccccccccc",
            "published_at": "2026-12-12T09:00:00Z",
            "assets": [
                { "name": "console-build.tar.gz", "url": format!("{assets}/1") },
                { "name": "console-build.tar.gz.sha256", "url": format!("{assets}/2") },
            ],
        }]),
    );
    let processes = process::fake();

    app.post("/sites/console/deployments")
        .acting_as(&user)
        .await
        .assert_redirect_to("/sites/console");

    processes.assert_nothing_ran();
    let deployment = Deployment::query().first_or_fail().await?;
    assert_eq!(deployment.status, DeploymentStatus::Succeeded);
    assert!(
        deployment
            .output
            .unwrap_or_default()
            .contains("build-cccccccccccc is already live")
    );
    let after = Site::find_or_fail(site.id).await?;
    assert_eq!(after.live_release.as_deref(), Some("build-cccccccccccc"));
    assert_eq!(after.deployed_at, site.deployed_at);

    Ok(())
}

#[laravel::test]
async fn the_console_updates_from_its_public_releases_when_the_app_cant_read_its_repository(
    app: Application,
) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    create!(Site {
        name: Site::CONSOLE,
        repository: "example/console",
        domain: "console.example.com",
        port: 8001
    })
    .await?;
    let assets = "https://api.github.com/repos/example/console/releases/assets";
    let digest = "a".repeat(64);
    // The App belongs to another account, so it isn't installed on the Console's repository.
    let http = laravel::http::client::fake()
        .with(
            "api.github.com/repos/*/installation",
            laravel::http::client::response().status(404),
        )
        .with("releases/assets/2", format!("{digest}  console-build.tar.gz\n"))
        .with("releases/assets/1", "the build")
        .with(
            "api.github.com/repos/example/console/releases*",
            json!([{
                "tag_name": "build-cccccccccccc",
                "published_at": "2026-12-12T09:00:00Z",
                "assets": [
                    { "name": "console-build.tar.gz", "url": format!("{assets}/1") },
                    { "name": "console-build.tar.gz.sha256", "url": format!("{assets}/2") },
                ],
            }]),
        );
    let processes = process::fake().with("sha256sum", format!("{digest}  -\n")).with(
        "sudo -n /opt/cwh3/bin/cwh3-console-deploy build-cccccccccccc",
        "release=build-cccccccccccc\n",
    );

    app.post("/sites/console/deployments")
        .acting_as(&user)
        .await
        .assert_redirect_to("/sites/console");

    processes.assert_ran("sudo -n /opt/cwh3/bin/cwh3-console-deploy build-cccccccccccc");
    // The releases and the Build were read with no sign-in.
    http.assert_sent(|request| request.url().contains("/repos/example/console/releases"));
    assert!(
        http.sent()
            .iter()
            .filter(|request| request.url().contains("/releases"))
            .all(|request| request.header("authorization").is_none())
    );
    let deployment = Deployment::query().first().await?.expect("a Deployment");
    assert_eq!(deployment.status, DeploymentStatus::Succeeded);

    Ok(())
}

#[laravel::test]
async fn a_site_still_needs_the_app(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    demo_site().await?;
    let http = laravel::http::client::fake().with(
        "api.github.com/repos/*/installation",
        laravel::http::client::response().status(404),
    );
    let _processes = process::fake();

    app.post("/sites/demo/deployments")
        .acting_as(&user)
        .await
        .assert_redirect_to("/sites/demo");

    let deployment = Deployment::query().first().await?.expect("a Deployment");
    assert_eq!(deployment.status, DeploymentStatus::Failed);
    assert!(!http.sent().iter().any(|request| request.url().contains("/releases")));

    Ok(())
}

/// The demo Site running the Build of `commit`, while its newest Build is build-bbbbbbbbbbbb.
async fn demo_site_running(commit: &str) -> laravel::Result<Site> {
    let mut site = demo_site().await?;
    laravel::model::update!(site {
        live_release: Some(format!("20261212230000-{commit}")),
        live_commit: Some(commit.to_owned()),
    })
    .await?;

    Ok(site)
}

#[laravel::test]
async fn the_site_page_says_when_the_newest_build_is_live(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let mut site = demo_site_running("bbbbbbbbbbbb").await?;
    let _http = app::testing::fake_github().with("api.github.com/repos/example/demo/releases*", releases());
    let _processes = process::fake();

    // The page itself doesn't wait for GitHub.
    let page = app
        .get("/sites/demo")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia();
    page.missing("newest_build_is_live")
        .reload_only(&["newest_build_is_live"])
        .await
        .equals("newest_build_is_live", true);

    // A Site added from the server has a Release but no recorded commit.
    laravel::model::update!(site { live_commit: None }).await?;
    app.get("/sites/demo")
        .acting_as(&user)
        .await
        .assert_inertia()
        .reload_only(&["newest_build_is_live"])
        .await
        .equals("newest_build_is_live", true);

    Ok(())
}

#[laravel::test]
async fn a_newer_build_or_a_first_deployment_can_be_deployed(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let mut site = demo_site_running("aaaaaaaaaaaa").await?;
    let _http = app::testing::fake_github().with("api.github.com/repos/example/demo/releases*", releases());
    let _processes = process::fake();

    app.get("/sites/demo")
        .acting_as(&user)
        .await
        .assert_inertia()
        .reload_only(&["newest_build_is_live"])
        .await
        .equals("newest_build_is_live", false);

    laravel::model::update!(site {
        live_release: None,
        live_commit: None
    })
    .await?;
    app.get("/sites/demo")
        .acting_as(&user)
        .await
        .assert_inertia()
        .reload_only(&["newest_build_is_live"])
        .await
        .equals("newest_build_is_live", false);

    Ok(())
}

#[laravel::test]
async fn deploy_stays_on_when_github_cant_be_asked(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    demo_site_running("bbbbbbbbbbbb").await?;
    let _http = app::testing::fake_github().with(
        "api.github.com/repos/example/demo/releases*",
        laravel::http::client::response().status(500),
    );
    let _processes = process::fake();

    app.get("/sites/demo")
        .acting_as(&user)
        .await
        .assert_inertia()
        .reload_only(&["newest_build_is_live"])
        .await
        .equals("newest_build_is_live", false);

    Ok(())
}

#[laravel::test]
async fn the_site_page_lists_five_deployments_and_more_when_asked(app: Application) -> laravel::Result<()> {
    let _http = laravel::http::client::fake();
    let _processes = process::fake();
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let site = create!(Site {
        name: "demo",
        repository: "example/demo",
        domain: "demo.example.com",
        port: 8101,
        live_release: Some("20261212220000-bbbbbbbbbbbb"),
    })
    .await?;
    let mut ids = Vec::new();
    for release in ["20261212210000-aaaaaaaaaaaa", "20261212220000-bbbbbbbbbbbb"] {
        let deployment = create!(Deployment {
            site_id: site.id,
            kind: DeploymentKind::Deploy,
            status: DeploymentStatus::Succeeded,
            release: Some(release),
        })
        .await?;
        ids.push(deployment.id);
    }
    // Failed ones push both off the first five, without taking them off the Shared Server.
    for _ in 0..5 {
        create!(Deployment {
            site_id: site.id,
            kind: DeploymentKind::Deploy,
            status: DeploymentStatus::Failed,
        })
        .await?;
    }

    app.get("/sites/demo")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("deployments", 5)
        .equals("has_more_deployments", true)
        .equals("older_live_deployment.id", ids[1]);

    app.get("/sites/demo?deployments=10")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("deployments", 7)
        .equals("has_more_deployments", false)
        .equals("older_live_deployment", json!(null))
        .equals("deployments.5.id", ids[1])
        .equals("deployments.6.can_revert", true);

    Ok(())
}
