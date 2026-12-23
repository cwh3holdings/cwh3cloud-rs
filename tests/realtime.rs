use app::models::{SetupStatus, Site, User};
use laravel::model::create;
use laravel::process;
use laravel::testing::prelude::*;
use serde_json::Value;

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";
const STATUS: &str = "sudo -n /opt/cwh3/bin/cwh3-site-realtime demo status";

async fn site(name: &str, setup_status: Option<SetupStatus>) -> laravel::Result<Site> {
    create!(Site {
        name: name,
        repository: "example/demo",
        domain: "demo.example.com",
        port: 8101,
        setup_status: setup_status
    })
    .await
}

#[laravel::test]
async fn the_realtime_page_shows_what_clients_connect_to(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site("demo", Some(SetupStatus::Succeeded)).await?;
    let _processes = process::fake().with(
        STATUS,
        "enabled=yes\nstate=active\nmemory=36421632\nconnections=0\nmax_connections=450\nconnection=reverb\nhost=demo.example.com\nkey=demokey\n",
    );

    app.get("/sites/demo/realtime")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("sites/Realtime")
        .equals("can_use_realtime", true)
        .equals("realtime.enabled", true)
        .equals("realtime.state", "active")
        .equals("realtime.connections", 0)
        .equals("realtime.max_connections", 450)
        .equals("realtime.host", "demo.example.com")
        .equals("realtime.key", "demokey");

    Ok(())
}

#[laravel::test]
async fn the_realtime_page_says_when_the_server_cannot_answer(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site("demo", Some(SetupStatus::Succeeded)).await?;
    let _processes = process::fake().with(STATUS, process::result().exit_code(1));

    app.get("/sites/demo/realtime")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("realtime", Value::Null);

    Ok(())
}

#[laravel::test]
async fn realtime_turns_on_and_off(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site("demo", Some(SetupStatus::Succeeded)).await?;
    let processes = process::fake().with(
        "sudo -n /opt/cwh3/bin/cwh3-site-realtime demo on",
        "Restarted the Site.\nRealtime is on for demo.\n",
    );

    app.post("/sites/demo/realtime")
        .acting_as(&user)
        .form([("action", "on")])
        .await
        .assert_redirect_to("/sites/demo/realtime")
        .assert_session_has("status", "Realtime is on for demo.");
    app.post("/sites/demo/realtime")
        .acting_as(&user)
        .form([("action", "off")])
        .await
        .assert_redirect_to("/sites/demo/realtime");

    processes.assert_ran("sudo -n /opt/cwh3/bin/cwh3-site-realtime demo off");

    Ok(())
}

#[laravel::test]
async fn nothing_reaches_the_server_for_a_site_that_cannot_use_it(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site("demo", Some(SetupStatus::Failed)).await?;
    create!(Site {
        name: "console",
        repository: "example/console",
        domain: "console.example.com",
        port: 8001
    })
    .await?;
    let processes = process::fake();

    app.post("/sites/demo/realtime")
        .acting_as(&user)
        .form([("action", "on")])
        .await
        .assert_redirect_to("/sites/demo/realtime");
    app.post("/sites/demo/realtime")
        .acting_as(&user)
        .from("/sites/demo/realtime")
        .form([("action", "on extra")])
        .await
        .assert_redirect_back_with_errors(&["action"]);
    app.get("/sites/console/realtime")
        .acting_as(&user)
        .await
        .assert_not_found();
    app.post("/sites/console/realtime")
        .acting_as(&user)
        .form([("action", "on")])
        .await
        .assert_not_found();

    assert!(processes.ran().is_empty());

    Ok(())
}
