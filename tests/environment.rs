use app::models::{Site, User};
use app::support::site_environment::sha256;
use laravel::model::create;
use laravel::process;
use laravel::testing::prelude::*;
use serde_json::json;

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";
const ENV: &str = "APP_NAME=demo\nAPP_KEY=base64:one\nSERVER_PORT=8101\nMAIL_MAILER=log\n";

/// Whether the Console asked the server to save a .env.
fn saved(processes: &process::ProcessFake) -> bool {
    processes
        .ran()
        .iter()
        .any(|process| process.command().contains("cwh3-site-env demo save "))
}

fn confirmed_password() -> serde_json::Value {
    json!({ "auth": { "password_confirmed_at": laravel::now().timestamp().as_second() } })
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
async fn the_environment_asks_for_the_password_first(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    demo_site().await?;
    let processes = process::fake();

    app.get("/sites/demo/environment")
        .acting_as(&user)
        .await
        .assert_redirect_to("/confirm-password");

    processes.assert_nothing_ran();
    Ok(())
}

#[laravel::test]
async fn the_environment_lists_the_settings_and_earlier_versions(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    demo_site().await?;
    let _processes = process::fake()
        .with("sudo -n /opt/cwh3/bin/cwh3-site-env demo show", ENV)
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-env demo versions",
            "20261212T221100Z\n",
        );

    app.get("/sites/demo/environment")
        .acting_as(&user)
        .with_session(confirmed_password())
        .await
        .assert_ok()
        .assert_inertia()
        .component("sites/Environment")
        .equals("sha256", sha256(ENV))
        .equals("settings.0.key", "APP_NAME")
        .equals("settings.0.managed", serde_json::Value::Null)
        .has("settings.1.managed")
        .equals("versions.0.replaced_at", "2026-12-12T22:11:00Z")
        .equals("restoring", serde_json::Value::Null);

    Ok(())
}

#[laravel::test]
async fn an_earlier_version_can_be_loaded_to_put_back(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    demo_site().await?;
    let _processes = process::fake()
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-env demo show 20261212T221100Z",
            "APP_NAME=older\n",
        )
        .with("sudo -n /opt/cwh3/bin/cwh3-site-env demo show", ENV)
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-env demo versions",
            "20261212T221100Z\n",
        );

    app.get("/sites/demo/environment?restore=20261212T221100Z")
        .acting_as(&user)
        .with_session(confirmed_password())
        .await
        .assert_ok()
        .assert_inertia()
        .equals("restoring.contents", "APP_NAME=older\n");

    Ok(())
}

#[laravel::test]
async fn saving_sends_the_new_env_to_the_server(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    demo_site().await?;
    let processes = process::fake()
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-env demo save *",
            "Saved the .env.\nRestarted the Site.\n",
        )
        .with("sudo -n /opt/cwh3/bin/cwh3-site-env demo show", ENV);
    let changed = format!("{ENV}GREETING=hello");

    app.put("/sites/demo/environment")
        .acting_as(&user)
        .with_session(confirmed_password())
        .form([("contents", changed.as_str()), ("sha256", sha256(ENV).as_str())])
        .await
        .assert_redirect_to("/sites/demo/environment")
        .assert_session_has("status", "Restarted the Site.");

    processes.assert_ran_where(|process| {
        process.arguments().last().and_then(|argument| argument.to_str()) == Some(sha256(ENV).as_str())
            && process.input() == Some(format!("{changed}\n").as_bytes())
    });
    Ok(())
}

#[laravel::test]
async fn changing_the_consoles_own_settings_needs_save_anyway(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    demo_site().await?;
    let processes = process::fake()
        .with("sudo -n /opt/cwh3/bin/cwh3-site-env demo save *", "Saved the .env.\n")
        .with("sudo -n /opt/cwh3/bin/cwh3-site-env demo show", ENV);
    let changed = ENV.replace("SERVER_PORT=8101", "SERVER_PORT=9000");

    app.put("/sites/demo/environment")
        .acting_as(&user)
        .with_session(confirmed_password())
        .from("/sites/demo/environment")
        .form([("contents", changed.as_str()), ("sha256", sha256(ENV).as_str())])
        .await
        .assert_redirect_back_with_errors(&["managed"]);
    assert!(!saved(&processes));

    app.put("/sites/demo/environment")
        .acting_as(&user)
        .with_session(confirmed_password())
        .form([
            ("contents", changed.as_str()),
            ("sha256", sha256(ENV).as_str()),
            ("save_anyway", "1"),
        ])
        .await
        .assert_redirect_to("/sites/demo/environment");
    assert!(saved(&processes));

    Ok(())
}

#[laravel::test]
async fn a_change_made_since_opening_is_never_overwritten(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    demo_site().await?;
    let processes = process::fake().with("sudo -n /opt/cwh3/bin/cwh3-site-env demo show", ENV);

    app.put("/sites/demo/environment")
        .acting_as(&user)
        .with_session(confirmed_password())
        .from("/sites/demo/environment")
        .form([
            ("contents", "APP_NAME=new\n"),
            ("sha256", sha256("APP_NAME=old\n").as_str()),
        ])
        .await
        .assert_redirect_back_with_errors(&["contents"]);

    assert!(!saved(&processes));
    Ok(())
}

#[laravel::test]
async fn an_env_the_site_cant_read_is_not_saved(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    demo_site().await?;
    let processes = process::fake().with("sudo -n /opt/cwh3/bin/cwh3-site-env demo show", ENV);

    app.put("/sites/demo/environment")
        .acting_as(&user)
        .with_session(confirmed_password())
        .from("/sites/demo/environment")
        .form([("contents", "NOT A SETTING\n"), ("sha256", sha256(ENV).as_str())])
        .await
        .assert_redirect_back_with_errors(&["contents"]);

    assert!(!saved(&processes));
    Ok(())
}

#[laravel::test]
async fn the_consoles_own_env_is_never_shown(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    create!(Site {
        name: Site::CONSOLE,
        repository: "example/console",
        domain: "console.example.com",
        port: 8001
    })
    .await?;
    let processes = process::fake();

    app.get("/sites/console/environment")
        .acting_as(&user)
        .with_session(confirmed_password())
        .await
        .assert_ok()
        .assert_inertia()
        .equals("is_console", true)
        .equals("contents", serde_json::Value::Null);

    processes.assert_nothing_ran();
    Ok(())
}
