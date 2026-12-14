use app::models::{SetupStatus, Site, User};
use laravel::http::client;
use laravel::process;
use laravel::testing::prelude::*;

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";

const FORM: [(&str, &str); 4] = [
    ("name", "demo"),
    ("repository", "example/demo"),
    ("branch", "main"),
    ("domain", "Demo.Example.com"),
];

#[laravel::test]
async fn creating_a_site_runs_the_server_script_and_saves_it(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let _http = client::fake().with("api.github.com/repos/example/demo", 200);
    let processes = process::fake().with("sudo -n /opt/cwh3/bin/cwh3-site-create *", "port=8102\n");

    app.post("/sites")
        .acting_as(&user)
        .from("/sites/create")
        .form(FORM)
        .await
        .assert_redirect_to("/sites/demo");

    processes.assert_ran("sudo -n /opt/cwh3/bin/cwh3-site-create demo demo.example.com");
    let site = Site::query().filter(Site::name.eq("demo")).first_or_fail().await?;
    assert_eq!(site.port, 8102);
    assert_eq!(site.domain, "demo.example.com");
    assert_eq!(site.setup_status, Some(SetupStatus::Succeeded));
    assert!(
        site.setup_output
            .contains("The Shared Server set up the Site on port 8102.")
    );

    app.get("/sites/demo")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("sites/Show")
        .equals("site.repository", "example/demo");

    Ok(())
}

#[laravel::test]
async fn a_repository_github_cannot_find_is_rejected(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let _http = client::fake().with("api.github.com/*", 404);
    let processes = process::fake();

    app.post("/sites")
        .acting_as(&user)
        .from("/sites/create")
        .form(FORM)
        .await
        .assert_redirect_back_with_errors(&["repository"]);

    processes.assert_nothing_ran();
    assert_eq!(Site::query().count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn reserved_and_badly_formed_names_are_rejected(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let _http = client::fake();
    let processes = process::fake();

    for name in ["console", "Bad-Name", "x"] {
        app.post("/sites")
            .acting_as(&user)
            .from("/sites/create")
            .form([
                ("name", name),
                ("repository", "example/demo"),
                ("branch", "main"),
                ("domain", "demo.example.com"),
            ])
            .await
            .assert_redirect_back_with_errors(&["name"]);
    }

    processes.assert_nothing_ran();

    Ok(())
}

#[laravel::test]
async fn a_failed_server_script_keeps_the_site_with_its_log(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let _http = client::fake().with("api.github.com/*", 200);
    let _processes = process::fake().with(
        "sudo *",
        process::result()
            .error_output("'demo' is already a user on this server.\n")
            .exit_code(65),
    );

    app.post("/sites")
        .acting_as(&user)
        .from("/sites/create")
        .form(FORM)
        .await
        .assert_redirect_to("/sites/demo");

    let site = Site::query().filter(Site::name.eq("demo")).first_or_fail().await?;
    assert_eq!(site.setup_status, Some(SetupStatus::Failed));
    assert_eq!(site.port, 0);
    assert!(site.setup_output.contains("'demo' is already a user on this server."));
    assert!(site.setup_output.contains("Setting up the Site on the server failed."));

    Ok(())
}

#[laravel::test]
async fn a_failed_setup_can_be_tried_again(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let _http = client::fake().with("api.github.com/*", 200);
    let failing = process::fake().with("sudo *", process::result().exit_code(1));

    app.post("/sites")
        .acting_as(&user)
        .from("/sites/create")
        .form(FORM)
        .await;
    drop(failing);

    let processes = process::fake().with("sudo -n /opt/cwh3/bin/cwh3-site-create *", "port=8102\n");

    app.post("/sites/demo/setup")
        .acting_as(&user)
        .from("/sites/demo")
        .await
        .assert_redirect_to("/sites/demo");

    processes.assert_ran("sudo -n /opt/cwh3/bin/cwh3-site-create demo demo.example.com");
    let site = Site::query().filter(Site::name.eq("demo")).first_or_fail().await?;
    assert_eq!(site.setup_status, Some(SetupStatus::Succeeded));
    assert_eq!(site.port, 8102);

    Ok(())
}

#[laravel::test]
async fn a_finished_setup_is_not_run_again(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let _http = client::fake().with("api.github.com/*", 200);
    let _first = process::fake().with("sudo -n /opt/cwh3/bin/cwh3-site-create *", "port=8102\n");

    app.post("/sites")
        .acting_as(&user)
        .from("/sites/create")
        .form(FORM)
        .await;

    let processes = process::fake();
    app.post("/sites/demo/setup")
        .acting_as(&user)
        .from("/sites/demo")
        .await
        .assert_redirect_to("/sites/demo");

    processes.assert_nothing_ran();

    Ok(())
}
