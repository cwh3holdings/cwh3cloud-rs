use app::models::{Site, SiteMove, User};
use app::testing::fake_repository;
use laravel::http::client::{self, HttpFake};
use laravel::model::create;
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
