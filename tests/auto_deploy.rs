use app::jobs::RunDeployment;
use app::models::{Deployment, DeploymentKind, DeploymentStatus, DeploymentTrigger, Site, User};
use laravel::http::client;
use laravel::model::create;
use laravel::queue;
use laravel::testing::prelude::*;
use serde_json::json;

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";

fn releases(tag: &str) -> client::FakeResponse {
    releases_from(tag, "main")
}

fn releases_from(tag: &str, branch: &str) -> client::FakeResponse {
    let downloads = format!("https://github.com/example/demo/releases/download/{tag}");
    client::response().header("etag", &format!("\"{tag}\"")).json(json!([{
        "tag_name": tag,
        "published_at": "2026-12-12T09:00:00Z",
        "body": format!("Built from {tag}.\n\nbranch={branch}\n"),
        "assets": [
            { "name": "site-build.tar.gz", "browser_download_url": format!("{downloads}/site-build.tar.gz") },
            { "name": "site-build.tar.gz.sha256", "browser_download_url": format!("{downloads}/site-build.tar.gz.sha256") },
        ],
    }]))
}

async fn demo_site(auto_deploy: bool) -> laravel::Result<Site> {
    create!(Site {
        name: "demo",
        repository: "example/demo",
        domain: "demo.example.com",
        port: 8101,
        auto_deploy: auto_deploy,
    })
    .await
}

#[laravel::test]
async fn the_switch_turns_auto_deploy_on_and_off(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let site = demo_site(false).await?;

    app.put("/sites/demo/auto-deploy")
        .acting_as(&user)
        .await
        .assert_redirect_to("/sites/demo");
    assert!(Site::find_or_fail(site.id).await?.auto_deploy);

    app.put("/sites/demo/auto-deploy").acting_as(&user).await;
    assert!(!Site::find_or_fail(site.id).await?.auto_deploy);

    Ok(())
}

#[laravel::test]
async fn a_new_build_deploys_by_itself(_app: Application) -> laravel::Result<()> {
    demo_site(true).await?;
    let queue = queue::fake();
    let http = client::fake().with(
        "api.github.com/repos/example/demo/releases*",
        releases("build-bbbbbbbbbbbb"),
    );

    app::console::deploy_new_builds().await?;

    queue.assert_pushed_times::<RunDeployment>(1);
    let deployment = Deployment::query().first_or_fail().await?;
    assert_eq!(deployment.kind, DeploymentKind::Deploy);
    assert_eq!(deployment.trigger, DeploymentTrigger::Push);

    // The next check sends the ETag it got, so an unchanged list costs nothing.
    drop(http);
    let http = client::fake().with("api.github.com/repos/example/demo/releases*", 304);
    app::console::deploy_new_builds().await?;
    http.assert_sent(|request| request.header("if-none-match") == Some("\"build-bbbbbbbbbbbb\""));
    queue.assert_pushed_times::<RunDeployment>(1);

    Ok(())
}

#[laravel::test]
async fn a_build_from_another_branch_is_not_deployed(_app: Application) -> laravel::Result<()> {
    let mut site = demo_site(true).await?;
    laravel::model::update!(site { branch: "staging" }).await?;
    let queue = queue::fake();
    let _http = client::fake().with(
        "api.github.com/repos/example/demo/releases*",
        releases_from("build-bbbbbbbbbbbb", "main"),
    );

    app::console::deploy_new_builds().await?;
    queue.assert_nothing_pushed();

    Ok(())
}

#[laravel::test]
async fn a_build_that_was_deployed_before_is_not_deployed_again(_app: Application) -> laravel::Result<()> {
    let site = demo_site(true).await?;
    create!(Deployment {
        site_id: site.id,
        kind: DeploymentKind::Deploy,
        status: DeploymentStatus::Failed,
        build_tag: Some("build-bbbbbbbbbbbb".to_owned()),
    })
    .await?;
    let queue = queue::fake();
    let _http = client::fake().with(
        "api.github.com/repos/example/demo/releases*",
        releases("build-bbbbbbbbbbbb"),
    );

    app::console::deploy_new_builds().await?;

    queue.assert_nothing_pushed();

    Ok(())
}

#[laravel::test]
async fn a_build_that_is_already_live_is_not_deployed(_app: Application) -> laravel::Result<()> {
    // The Console is updated by `cwh3-update` too, which makes its newest Build live without a
    // Deployment for it.
    create!(Site {
        name: "demo",
        repository: "example/demo",
        domain: "demo.example.com",
        port: 8101,
        auto_deploy: true,
        live_release: Some("build-bbbbbbbbbbbb".to_owned()),
        live_commit: Some("bbbbbbbbbbbb".to_owned()),
    })
    .await?;
    let queue = queue::fake();
    let _http = client::fake().with(
        "api.github.com/repos/example/demo/releases*",
        releases("build-bbbbbbbbbbbb"),
    );

    app::console::deploy_new_builds().await?;

    queue.assert_nothing_pushed();
    assert_eq!(Deployment::query().count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn sites_without_auto_deploy_are_not_checked(_app: Application) -> laravel::Result<()> {
    demo_site(false).await?;
    let queue = queue::fake();
    let http = client::fake();

    app::console::deploy_new_builds().await?;

    http.assert_nothing_sent();
    queue.assert_nothing_pushed();

    Ok(())
}
