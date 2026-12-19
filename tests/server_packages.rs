use app::models::User;
use laravel::process;
use laravel::testing::prelude::*;
use serde_json::Value;

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";

#[laravel::test]
async fn the_packages_page_shows_which_optional_packages_are_installed(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let _processes = process::fake().with(
        "dpkg-query *",
        process::result()
            .output("nodejs ii 26.15.1-1nodesource1\n")
            .error_output("dpkg-query: no packages found matching ffmpeg\n")
            .exit_code(1),
    );

    app.get("/server/packages")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("server/Packages")
        .equals("packages.0.key", "node")
        .equals("packages.0.version", "26.15.1-1nodesource1")
        .equals("packages.1.key", "ffmpeg")
        .equals("packages.1.version", Value::Null)
        .equals("last_change", Value::Null);

    Ok(())
}

#[laravel::test]
async fn adding_a_package_starts_the_whitelisted_script(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let processes = process::fake().with("sudo -n /opt/cwh3/bin/cwh3-server-packages *", "");

    app.post("/server/packages/ffmpeg")
        .acting_as(&user)
        .await
        .assert_redirect_to("/server/packages")
        .assert_session_has(
            "status",
            "FFmpeg is being added. Sites can use it once this page says it's installed.",
        );

    processes.assert_ran("sudo -n /opt/cwh3/bin/cwh3-server-packages add ffmpeg");
    Ok(())
}

#[laravel::test]
async fn removing_a_package_starts_the_whitelisted_script(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let processes = process::fake().with("sudo -n /opt/cwh3/bin/cwh3-server-packages *", "");

    app.delete("/server/packages/node")
        .acting_as(&user)
        .await
        .assert_redirect_to("/server/packages")
        .assert_session_has("status", "Node.js is being removed.");

    processes.assert_ran("sudo -n /opt/cwh3/bin/cwh3-server-packages remove node");
    Ok(())
}

#[laravel::test]
async fn a_package_waits_for_a_running_update(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let _processes = process::fake().with(
        "sudo -n /opt/cwh3/bin/cwh3-server-packages *",
        process::result()
            .error_output("Ubuntu's updates are installing. Try again once they have finished.\n")
            .exit_code(75),
    );

    app.post("/server/packages/node")
        .acting_as(&user)
        .await
        .assert_redirect_to("/server/packages")
        .assert_session_has(
            "status",
            "Ubuntu's updates are installing. Try again once they have finished.",
        );

    Ok(())
}

#[laravel::test]
async fn only_the_listed_packages_can_be_added(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let processes = process::fake();

    app.post("/server/packages/python3")
        .acting_as(&user)
        .await
        .assert_not_found();

    processes.assert_nothing_ran();
    Ok(())
}
