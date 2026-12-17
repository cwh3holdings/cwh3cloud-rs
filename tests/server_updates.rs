use app::models::User;
use laravel::process;
use laravel::testing::prelude::*;
use serde_json::Value;

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";

const UPGRADABLE: &str = "Listing...\n\
    curl/noble-updates,noble-security 8.5.0-2ubuntu10.7 amd64 [upgradable from: 8.5.0-2ubuntu10.6]\n";

#[laravel::test]
async fn the_updates_page_lists_the_waiting_ubuntu_updates(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let _processes = process::fake().with("apt list --upgradable", UPGRADABLE).with(
        "sudo -n /opt/cwh3/bin/cwh3-ubuntu-update automatic-log",
        "2026-12-16 06:12:01,334 INFO All upgrades installed\n",
    );

    // The test machine isn't a Shared Server, so nothing about earlier updates is recorded.
    app.get("/server/updates")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("server/Updates")
        .equals("packages.0.name", "curl")
        .equals("packages.0.security", true)
        .equals("last_run", Value::Null)
        .equals("ubuntu_run", Value::Null)
        .equals("automatic_log", "2026-12-16 06:12:01,334 INFO All upgrades installed\n")
        .equals("can_update", false);

    Ok(())
}

#[laravel::test]
async fn updating_the_server_starts_the_whitelisted_script(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let processes = process::fake().with(
        "sudo -n /opt/cwh3/bin/cwh3-server-update",
        process::result()
            .error_output("An update is already running.\n")
            .exit_code(75),
    );

    app.post("/server/updates")
        .acting_as(&user)
        .await
        .assert_redirect_to("/server/updates")
        .assert_session_has("status", "An update is already running.");

    processes.assert_ran("sudo -n /opt/cwh3/bin/cwh3-server-update");
    Ok(())
}

#[laravel::test]
async fn installing_ubuntu_updates_starts_the_whitelisted_script(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let processes = process::fake().with("sudo -n /opt/cwh3/bin/cwh3-ubuntu-update", "");

    app.post("/server/updates/ubuntu")
        .acting_as(&user)
        .await
        .assert_redirect_to("/server/updates")
        .assert_session_has(
            "status",
            "Ubuntu's updates have started installing. Sites keep running, and the server isn't restarted.",
        );

    processes.assert_ran("sudo -n /opt/cwh3/bin/cwh3-ubuntu-update");
    Ok(())
}

#[laravel::test]
async fn ubuntu_updates_wait_for_a_running_server_update(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let _processes = process::fake().with(
        "sudo -n /opt/cwh3/bin/cwh3-ubuntu-update",
        process::result()
            .error_output("A server update is running. Install Ubuntu's updates once it has finished.\n")
            .exit_code(75),
    );

    app.post("/server/updates/ubuntu")
        .acting_as(&user)
        .await
        .assert_redirect_to("/server/updates")
        .assert_session_has(
            "status",
            "A server update is running. Install Ubuntu's updates once it has finished.",
        );

    Ok(())
}
