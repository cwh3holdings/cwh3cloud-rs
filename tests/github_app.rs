use app::models::{Site, User};
use app::support::github_app_setup::STATE_KEY;
use laravel::http::client;
use laravel::model::create;
use laravel::process;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";
const STATE: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJ0123";
const SLUG: &str = "cwh3-cloud-console-example-com";

fn session(state: Option<&str>) -> Value {
    let mut session = json!({ "auth": { "password_confirmed_at": laravel::now().timestamp().as_second() } });
    if let Some(state) = state {
        session[STATE_KEY] = json!(state);
    }
    session
}

/// A .env the Console could start with: the database is the one the tests use.
fn console_env() -> laravel::Result<String> {
    let connection = laravel::db::default_connection()?;
    let laravel::config::database::Source::Url(database) = &connection.configuration().source else {
        panic!("the tests' database should be a URL");
    };
    Ok(format!(
        "APP_KEY=base64:{}\nAPP_URL=https://console.example.com\nSERVER_HOST=127.0.0.1\nSERVER_PORT=8001\nDB_CONNECTION=postgres\nDATABASE_URL={database}\nGITHUB_APP_CLIENT_ID=\nGITHUB_WEBHOOK_SECRET=old\n",
        "A".repeat(43) + "="
    ))
}

/// A stand-in for the webhook secret GitHub makes, built here so nothing secret-shaped is kept.
fn new_webhook_secret() -> String {
    "s".repeat(24)
}

/// What GitHub hands over for a new App, with `pem` as its key.
fn registered(id: u64, pem: &str) -> Value {
    json!({
        "id": id,
        "slug": SLUG,
        "client_id": "Iv23liTestClient",
        "pem": pem,
        "webhook_secret": new_webhook_secret(),
        "owner": { "login": "example" },
    })
}

fn test_key() -> String {
    std::fs::read_to_string(app::testing::github_app_key()).expect("the tests' GitHub App key")
}

fn key_beside_test_key(id: u64) -> std::path::PathBuf {
    std::path::Path::new(app::testing::github_app_key()).with_file_name(format!("github-app-{id}.pem"))
}

#[laravel::test]
async fn the_github_app_page_asks_for_the_password_first(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;

    app.get("/server/github")
        .acting_as(&user)
        .await
        .assert_inertia()
        .component("auth/ConfirmPassword");

    Ok(())
}

#[laravel::test]
async fn the_page_shows_the_connected_app_and_the_manifest(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let _http = client::fake().with(
        "api.github.com/app",
        json!({ "name": "CWH3 Cloud console", "slug": SLUG, "owner": { "login": "example" } }),
    );

    app.get("/server/github")
        .acting_as(&user)
        .with_session(session(Some(STATE)))
        .await
        .assert_ok()
        .assert_inertia()
        .equals("state", STATE)
        .equals("is_configured", true)
        .equals("connected.owner", "example")
        .equals(
            "connected.install_url",
            format!("https://github.com/apps/{SLUG}/installations/new"),
        )
        .satisfies("manifest", |manifest: String| {
            let manifest: Value = serde_json::from_str(&manifest).unwrap();
            manifest["redirect_url"]
                .as_str()
                .unwrap()
                .ends_with("/server/github/callback")
                && manifest["hook_attributes"]["url"]
                    .as_str()
                    .unwrap()
                    .ends_with("/github/webhook")
                && manifest["public"] == json!(false)
                && manifest["default_permissions"] == json!({ "contents": "read", "metadata": "read" })
                && manifest["name"].as_str().unwrap().len() <= 34
        });

    Ok(())
}

#[laravel::test]
async fn the_page_can_check_an_organization_name(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let http = client::fake()
        .with(
            "api.github.com/users/example-org",
            json!({ "login": "example-org", "type": "Organization" }),
        )
        .with(
            "api.github.com/users/someone",
            json!({ "login": "someone", "type": "User" }),
        )
        .with("api.github.com/users/busy-org", client::response().status(403))
        .with("api.github.com/users/*", client::response().status(404));

    for (login, kind) in [
        ("example-org", json!("organization")),
        ("someone", json!("user")),
        ("exmaple-org", json!("missing")),
        ("busy-org", json!("unchecked")),
    ] {
        app.get(format!("/server/github/accounts/{login}"))
            .acting_as(&user)
            .with_session(session(None))
            .await
            .assert_ok()
            .assert_json(json!({ "kind": kind }));
    }

    let asked = http.recorded().len();
    app.get("/server/github/accounts/not--a-name")
        .acting_as(&user)
        .with_session(session(None))
        .await
        .assert_ok()
        .assert_json(json!({ "kind": "missing" }));
    assert_eq!(http.recorded().len(), asked, "asked GitHub about a name it can't have");

    Ok(())
}

#[laravel::test]
async fn a_callback_for_another_page_saves_nothing(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let http = client::fake();
    let processes = process::fake();

    app.get("/server/github/callback?code=abc123&state=somebody-elses-state")
        .acting_as(&user)
        .with_session(session(Some(STATE)))
        .await
        .assert_redirect_to("/server/github");

    assert!(http.recorded().is_empty());
    processes.assert_nothing_ran();
    Ok(())
}

#[laravel::test]
async fn the_callback_saves_the_new_app_and_sends_you_to_install_it(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let env = console_env()?;
    let id = 910_000 + u64::from(std::process::id() % 10_000);
    let _http = client::fake().with(
        "api.github.com/app-manifests/abc123/conversions",
        registered(id, &test_key()),
    );
    let processes = process::fake()
        .with("sudo -n /opt/cwh3/bin/cwh3-site-env console show", env.as_str())
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-env console save *",
            "Saved the .env.\nThe Console restarts in a few seconds.\n",
        );

    app.get(format!("/server/github/callback?code=abc123&state={STATE}"))
        .acting_as(&user)
        .with_session(session(Some(STATE)))
        .await
        .assert_redirect_to(format!("https://github.com/apps/{SLUG}/installations/new"));

    let key = key_beside_test_key(id);
    let saved_key = std::fs::read_to_string(&key);
    let _ = std::fs::remove_file(&key);
    assert_eq!(saved_key?, test_key());

    let saves: Vec<String> = processes
        .ran()
        .iter()
        .filter(|process| process.command().contains("cwh3-site-env console save "))
        .map(|process| String::from_utf8_lossy(process.input().unwrap_or_default()).into_owned())
        .collect();
    assert_eq!(saves.len(), 1);
    let saved = &saves[0];
    assert!(saved.contains("\nGITHUB_APP_CLIENT_ID=Iv23liTestClient\n"));
    assert!(saved.contains(&format!("GITHUB_APP_PRIVATE_KEY_PATH={}\n", key.display())));
    assert!(saved.contains(&format!("\nGITHUB_WEBHOOK_SECRET={}\n", new_webhook_secret())));
    assert!(!saved.contains("GITHUB_WEBHOOK_SECRET=old"));
    assert!(saved.starts_with("APP_KEY="));
    Ok(())
}

#[laravel::test]
async fn an_answer_without_a_usable_key_saves_nothing(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let id = 920_000 + u64::from(std::process::id() % 10_000);
    let _http = client::fake().with(
        "api.github.com/app-manifests/abc123/conversions",
        registered(id, "not a key"),
    );
    let processes = process::fake();

    app.get(format!("/server/github/callback?code=abc123&state={STATE}"))
        .acting_as(&user)
        .with_session(session(Some(STATE)))
        .await
        .assert_redirect_to("/server/github")
        .assert_session_has(
            "status",
            "GitHub's answer didn't look like a GitHub App, so nothing was saved.",
        );

    processes.assert_nothing_ran();
    assert!(!key_beside_test_key(id).exists());
    Ok(())
}

#[laravel::test]
async fn the_page_lists_the_repositories_the_app_can_read_and_the_sites_that_use_them(
    app: Application,
) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    for (name, repository, port) in [
        ("demo", "example/demo", 8101),
        ("lost", "example/lost", 8102),
        (Site::CONSOLE, "example/console", 8001),
    ] {
        create!(Site {
            name,
            repository,
            domain: format!("{name}.example.com"),
            port
        })
        .await?;
    }
    let http = client::fake()
        .with(
            "api.github.com/app/installations/*/access_tokens",
            json!({ "token": "ghs_test" }),
        )
        .with(
            "api.github.com/app/installations*",
            client::response().json(json!([{
                "id": 7,
                "account": { "login": "example" },
                "html_url": "https://github.com/organizations/example/settings/installations/7",
            }])),
        )
        .with(
            "api.github.com/installation/repositories*",
            json!({ "total_count": 2, "repositories": [
                { "full_name": "example/zeta" },
                { "full_name": "Example/Demo" },
            ] }),
        )
        .with(
            "api.github.com/app",
            json!({ "name": "CWH3 Cloud console", "slug": SLUG, "owner": { "login": "example" } }),
        );

    app.get("/server/github")
        .acting_as(&user)
        .with_session(session(Some(STATE)))
        .await
        .assert_ok()
        .assert_inertia()
        .equals("installations.0.account", "example")
        .equals(
            "installations.0.manage_url",
            "https://github.com/organizations/example/settings/installations/7",
        )
        .equals("installations.0.repositories.0.name", "Example/Demo")
        .equals("installations.0.repositories.0.sites", json!(["demo"]))
        .equals("installations.0.repositories.1.name", "example/zeta")
        .equals("installations.0.repositories.1.sites", json!([]))
        .equals("unreachable", json!(["lost"]));

    http.assert_sent(|request| {
        request.url().ends_with("/app/installations/7/access_tokens")
            && request.data()["permissions"] == json!({ "metadata": "read" })
    });

    Ok(())
}

#[laravel::test]
async fn the_page_says_so_when_github_wont_list_the_repositories(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let _http = client::fake()
        .with("api.github.com/app/installations*", client::response().status(502))
        .with(
            "api.github.com/app",
            json!({ "name": "CWH3 Cloud console", "slug": SLUG, "owner": { "login": "example" } }),
        );

    app.get("/server/github")
        .acting_as(&user)
        .with_session(session(Some(STATE)))
        .await
        .assert_ok()
        .assert_inertia()
        .equals("connected.owner", "example")
        .equals("installations", Value::Null)
        .equals("unreachable", json!([]));

    Ok(())
}
