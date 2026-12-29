use std::sync::atomic::{AtomicU32, Ordering};

use app::models::{Site, SiteKind, User};
use app::support::alerts;
use app::testing::fake_github;
use laravel::http::client::{self, HttpFake};
use laravel::model::create;
use laravel::process;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";

fn app_with_alerts() -> Application {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let state = std::env::temp_dir().join(format!(
        "cwh3-security-updates-test-{}-{}.json",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_file(&state);
    app::testing::configure()
        .with_envs([("ALERTS_STATE_PATH", state.to_str().unwrap())])
        .create()
}

async fn shop() -> laravel::Result<Site> {
    create!(Site {
        name: "shop",
        kind: SiteKind::Php,
        repository: "example/shop",
        domain: "shop.example.com",
        port: 8101,
        live_release: Some("20261229T190000Z-aaaaaaaaaaaa".to_owned()),
        live_commit: Some("aaaaaaaaaaaa".to_owned()),
    })
    .await
}

fn lock(livewire: &str) -> client::FakeResponse {
    client::response().body(
        json!({ "packages": [
            { "name": "livewire/livewire", "version": livewire, "notification-url": "https://packagist.org/downloads/" },
            { "name": "example/private", "version": "1.0.0" },
        ] })
        .to_string(),
    )
}

/// GitHub with the shop's lock file in its live commit, on main and on the update branch, and the
/// one hole Packagist knows, fixed in 4.4.14.
fn github(live: &str, main: &str, update: Option<&str>, has_workflow: bool) -> HttpFake {
    let missing = || client::response().status(404);
    let contents = "api.github.com/repos/example/shop/contents";
    fake_github()
        .with(&format!("{contents}/composer.lock?ref=aaaaaaaaaaaa"), lock(live))
        .with(&format!("{contents}/composer.lock?ref=main"), lock(main))
        .with(
            &format!("{contents}/composer.lock?ref=cwh3-security-updates*"),
            update.map_or_else(missing, lock),
        )
        .with(&format!("{contents}/composer.json*"), missing())
        .with(
            &format!("{contents}/.github/workflows/cwh3-security-updates.yml*"),
            if has_workflow {
                client::response().body("on: push")
            } else {
                missing()
            },
        )
        .with(
            "https://packagist.org/api/security-advisories/",
            json!({ "advisories": { "livewire/livewire": [{
                "advisoryId": "PKSA-test",
                "packageName": "livewire/livewire",
                "affectedVersions": ">=4.0.0,<4.4.14",
                "title": "Remote code execution",
                "link": "https://example.com/advisory",
                "severity": "critical",
                "sources": [],
            }] } }),
        )
        .with("http://127.0.0.1:*", client::response().status(200))
}

async fn check(app: &Application, user: &User) -> laravel::Result<Value> {
    app.post("/sites/shop/security-updates/check")
        .acting_as(user)
        .await
        .assert_redirect_to("/sites/shop/security-updates");
    let site = Site::first_where(Site::name.eq("shop")).await?.unwrap();
    Ok(serde_json::to_value(site.package_check.unwrap().0)?)
}

#[laravel::test(app = app_with_alerts)]
async fn a_hole_in_a_live_package_opens_an_alert_that_leads_to_the_fix(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    shop().await?;
    let _processes = process::fake();
    let http = github("v4.4.13", "v4.4.13", None, false);

    alerts::run().await?;

    let open = alerts::open().await;
    let alert = open
        .iter()
        .find(|alert| alert.title == "shop needs security updates")
        .unwrap_or_else(|| panic!("{open:?}"));
    assert_eq!(alert.path, "/sites/shop/security-updates");
    assert!(alert.detail.contains("livewire/livewire"), "{}", alert.detail);
    // Private packages' names stay here.
    http.assert_sent(|request| {
        let body = String::from_utf8_lossy(request.body()).into_owned();
        request.url().contains("packagist.org") && body.contains("livewire") && !body.contains("private")
    });

    app.get("/sites/shop/security-updates")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("sites/SecurityUpdates")
        .equals("check.packages.0.name", "livewire/livewire")
        .equals("check.packages.0.fixed_in", "4.4.14")
        .equals("check.packages.0.advisories.0.severity", "critical")
        .equals("check.fix.step", "add_workflow")
        .missing("site.package_check");
    app.get("/sites/shop")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("unsafe_packages", 1);

    Ok(())
}

#[laravel::test(app = app_with_alerts)]
async fn the_fix_follows_what_is_on_github(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    shop().await?;

    let steps = [
        ("v4.4.13", None, "wait"),
        ("v4.4.13", Some("v4.4.13"), "wait"),
        ("v4.4.13", Some("v4.4.14"), "merge"),
        ("v4.4.14", Some("v4.4.14"), "deploy"),
    ];
    for (main, update, step) in steps {
        let _http = github("v4.4.13", main, update, true);
        let found = check(&app, &user).await?;
        assert_eq!(found["fix"]["step"], step, "{found}");
        if step == "merge" {
            assert_eq!(
                found["fix"]["url"],
                "https://github.com/example/shop/compare/main...cwh3-security-updates/main?expand=1"
            );
        }
    }

    let _http = github("v4.4.14", "v4.4.14", None, true);
    let found = check(&app, &user).await?;
    assert_eq!((&found["packages"], &found["fix"]), (&json!([]), &Value::Null));

    Ok(())
}

#[laravel::test(app = app_with_alerts)]
async fn a_check_that_fails_keeps_what_was_found_and_says_so(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    shop().await?;
    {
        let _http = github("v4.4.13", "v4.4.13", None, false);
        check(&app, &user).await?;
    }

    let _http = fake_github().with(
        "api.github.com/repos/example/shop/contents/*",
        client::response().status(500),
    );
    let found = check(&app, &user).await?;

    assert_eq!(found["packages"][0]["name"], "livewire/livewire");
    assert!(found["error"].is_string() && found["failing_since"].is_i64(), "{found}");

    Ok(())
}
