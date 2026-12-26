use app::jobs::RunDeployment;
use app::models::{Deployment, DeploymentKind, DeploymentStatus, DeploymentTrigger, Site, User};
use app::testing::{fake_github, github_signature};
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::json;

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";
const COMMIT: &str = "bbbbbbbbbbbb0123456789abcdef0123456789ab";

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

fn push(repository: &str, reference: &str) -> String {
    json!({
        "ref": reference,
        "after": COMMIT,
        "deleted": false,
        "repository": { "full_name": repository },
        "head_commit": { "message": "Fix the signup form\n\nIt lost the email." },
    })
    .to_string()
}

/// Sends `payload` to the webhook as the GitHub App would, signed with its secret.
fn deliver(app: &Application, event: &str, payload: &str) -> laravel::testing::TestRequest {
    app.post("/github/webhook")
        .header("content-type", "application/json")
        .header("x-github-event", event)
        .header("x-hub-signature-256", github_signature(payload.as_bytes()))
        .body(payload.to_owned())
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
async fn a_push_to_the_sites_branch_deploys_that_commit(app: Application) -> laravel::Result<()> {
    let site = demo_site(true).await?;
    let queue = queue::fake();

    deliver(&app, "push", &push("Example/Demo", "refs/heads/main"))
        .await
        .assert_accepted()
        .assert_json(json!({ "deploying": ["demo"] }));

    queue.assert_pushed_times::<RunDeployment>(1);
    let deployment = Deployment::query().first_or_fail().await?;
    assert_eq!(deployment.site_id, site.id);
    assert_eq!(deployment.kind, DeploymentKind::Deploy);
    assert_eq!(deployment.trigger, DeploymentTrigger::Push);
    assert_eq!(deployment.status, DeploymentStatus::Queued);
    assert_eq!(deployment.commit.as_deref(), Some("bbbbbbbbbbbb"));
    assert_eq!(
        deployment.commit_message.as_deref(),
        Some("Fix the signup form\n\nIt lost the email.")
    );

    Ok(())
}

#[laravel::test]
async fn a_push_doesnt_deploy_a_site_that_is_offline(app: Application) -> laravel::Result<()> {
    let mut site = demo_site(true).await?;
    update!(site {
        offline_at: Some(laravel::now())
    })
    .await?;
    let queue = queue::fake();

    deliver(&app, "push", &push("example/demo", "refs/heads/main"))
        .await
        .assert_accepted()
        .assert_json(json!({ "deploying": [] }));

    queue.assert_nothing_pushed();

    Ok(())
}

#[laravel::test]
async fn a_delivery_with_a_wrong_signature_is_refused(app: Application) -> laravel::Result<()> {
    demo_site(true).await?;
    let queue = queue::fake();

    app.post("/github/webhook")
        .header("content-type", "application/json")
        .header("x-github-event", "push")
        .header("x-hub-signature-256", format!("sha256={}", "0".repeat(64)))
        .body(push("example/demo", "refs/heads/main"))
        .await
        .assert_forbidden();

    queue.assert_nothing_pushed();
    assert_eq!(Deployment::query().count().await?, 0);

    Ok(())
}

fn app_without_webhook_secret() -> Application {
    app::testing::configure()
        .with_envs([("GITHUB_WEBHOOK_SECRET", "")])
        .create()
}

#[laravel::test(app = app_without_webhook_secret)]
async fn without_a_webhook_secret_every_delivery_is_refused(app: Application) -> laravel::Result<()> {
    demo_site(true).await?;
    let queue = queue::fake();

    deliver(&app, "push", &push("example/demo", "refs/heads/main"))
        .await
        .assert_forbidden();

    queue.assert_nothing_pushed();

    Ok(())
}

#[laravel::test]
async fn pushes_that_dont_match_a_site_with_auto_deploy_are_ignored(app: Application) -> laravel::Result<()> {
    let mut site = demo_site(true).await?;
    let queue = queue::fake();

    // Another branch, another repository, and a ping are each left alone.
    deliver(&app, "push", &push("example/demo", "refs/heads/staging"))
        .await
        .assert_accepted()
        .assert_json(json!({ "deploying": [] }));
    deliver(&app, "push", &push("example/other", "refs/heads/main"))
        .await
        .assert_accepted();
    deliver(&app, "ping", r#"{"zen":"Keep it simple."}"#)
        .await
        .assert_ok()
        .assert_json(json!({ "message": "Ignored." }));

    // A deleted branch has nothing to deploy.
    let deleted = json!({
        "ref": "refs/heads/main",
        "after": "0".repeat(40),
        "deleted": true,
        "repository": { "full_name": "example/demo" },
    })
    .to_string();
    deliver(&app, "push", &deleted)
        .await
        .assert_ok()
        .assert_json(json!({ "message": "Nothing to deploy." }));

    // With auto-deploy off, nothing deploys.
    update!(site { auto_deploy: false }).await?;
    deliver(&app, "push", &push("example/demo", "refs/heads/main"))
        .await
        .assert_accepted()
        .assert_json(json!({ "deploying": [] }));

    queue.assert_nothing_pushed();
    assert_eq!(Deployment::query().count().await?, 0);

    Ok(())
}

async fn pushed_deployment(site: &Site) -> laravel::Result<Deployment> {
    create!(Deployment {
        site_id: site.id,
        kind: DeploymentKind::Deploy,
        trigger: DeploymentTrigger::Push,
        status: DeploymentStatus::Queued,
        commit: Some("bbbbbbbbbbbb"),
    })
    .await
}

#[laravel::test]
async fn a_pushed_deployment_waits_until_its_build_is_published(app: Application) -> laravel::Result<()> {
    let site = demo_site(true).await?;
    let deployment = pushed_deployment(&site).await?;
    let http = fake_github().with("api.github.com/repos/example/demo/releases/tags/*", 404);

    app.job(RunDeployment {
        deployment: deployment.clone(),
    })
    .await
    .assert_released_after(15.seconds());

    http.assert_sent(|request| {
        request
            .url()
            .ends_with("/repos/example/demo/releases/tags/build-bbbbbbbbbbbb")
    });
    let deployment = Deployment::find_or_fail(deployment.id).await?;
    assert_eq!(deployment.status, DeploymentStatus::Queued);
    let output = deployment.output.unwrap_or_default();
    assert!(output.contains("Waiting for GitHub Actions"), "{output}");

    Ok(())
}

#[laravel::test]
async fn a_pushed_deployment_fails_when_no_build_appears_in_time(app: Application) -> laravel::Result<()> {
    let site = demo_site(true).await?;
    let mut deployment = pushed_deployment(&site).await?;
    update!(deployment {
        created_at: Timestamp::now() - 31.minutes()
    })
    .await?;
    let _http = fake_github().with("api.github.com/repos/example/demo/releases/tags/*", 404);

    app.job(RunDeployment {
        deployment: deployment.clone(),
    })
    .await
    .assert_succeeded();

    let deployment = Deployment::find_or_fail(deployment.id).await?;
    assert_eq!(deployment.status, DeploymentStatus::Failed);
    let output = deployment.output.unwrap_or_default();
    assert!(
        output.contains("No Build of this commit was published within 30 minutes"),
        "{output}"
    );

    Ok(())
}

#[laravel::test]
async fn a_pushed_deployment_waits_for_an_earlier_one(app: Application) -> laravel::Result<()> {
    let site = demo_site(true).await?;
    create!(Deployment {
        site_id: site.id,
        kind: DeploymentKind::Deploy,
        status: DeploymentStatus::Running,
    })
    .await?;
    let deployment = pushed_deployment(&site).await?;
    let http = fake_github();

    app.job(RunDeployment { deployment })
        .await
        .assert_released_after(15.seconds());

    http.assert_nothing_sent();

    Ok(())
}

#[laravel::test]
async fn the_app_signs_in_with_a_short_lived_token_and_reads_with_a_repository_token(
    app: Application,
) -> laravel::Result<()> {
    let site = demo_site(true).await?;
    let deployment = pushed_deployment(&site).await?;
    let http = fake_github().with("api.github.com/repos/example/demo/releases/tags/*", 404);

    app.job(RunDeployment { deployment }).await.assert_released();

    http.assert_sent(|request| {
        let Some(token) = request.url().ends_with("/repos/example/demo/installation").then(|| {
            request
                .header("authorization")
                .and_then(|value| value.strip_prefix("Bearer "))
                .unwrap_or_default()
                .to_owned()
        }) else {
            return false;
        };
        let parts: Vec<&str> = token.split('.').collect();
        let decode =
            |part: &str| -> serde_json::Value { serde_json::from_slice(&base64_url_decode(part)).unwrap_or_default() };
        let (header, claims) = (decode(parts[0]), decode(parts[1]));
        parts.len() == 3
            && !parts[2].is_empty()
            && header["alg"] == "RS256"
            && claims["iss"] == "Iv1.test"
            && claims["exp"].as_i64().unwrap() - claims["iat"].as_i64().unwrap() == 600
    });
    http.assert_sent(|request| {
        request.url().ends_with("/app/installations/1/access_tokens")
            && request.data()["repositories"] == json!(["demo"])
            && request.data()["permissions"] == json!({ "contents": "read" })
    });
    http.assert_sent(|request| {
        request.url().contains("/releases/tags/") && request.header("authorization") == Some("Bearer ghs_test")
    });

    Ok(())
}

/// Decodes unpadded URL-safe base64, as JSON Web Tokens use.
fn base64_url_decode(text: &str) -> Vec<u8> {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut bits = 0u32;
    let mut count = 0;
    let mut bytes = Vec::new();
    for byte in text.bytes() {
        let Some(value) = ALPHABET.iter().position(|&letter| letter == byte) else {
            return Vec::new();
        };
        bits = (bits << 6) | value as u32;
        count += 6;
        if count >= 8 {
            count -= 8;
            bytes.push((bits >> count) as u8);
        }
    }
    bytes
}
