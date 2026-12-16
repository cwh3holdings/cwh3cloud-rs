use app::models::{SetupStatus, Site, User};
use laravel::http::client;
use laravel::process;
use laravel::testing::prelude::*;
use serde_json::json;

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
async fn a_repository_the_github_app_cannot_see_is_rejected(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let _http = client::fake()
        .with("api.github.com/repos/example/demo/installation", 404)
        .with(
            "api.github.com/app",
            json!({ "html_url": "https://github.com/apps/test-console" }),
        );
    let processes = process::fake();

    app.post("/sites")
        .acting_as(&user)
        .from("/sites/create")
        .form(FORM)
        .await
        .assert_redirect_back_with_errors(&["repository"])
        .assert_invalid_messages(&[(
            "repository",
            "Give it access at https://github.com/apps/test-console/installations/new",
        )]);

    processes.assert_nothing_ran();
    assert_eq!(Site::query().count().await?, 0);

    Ok(())
}

fn app_without_github() -> Application {
    app::testing::configure()
        .with_envs([("GITHUB_APP_CLIENT_ID", "")])
        .create()
}

#[laravel::test(app = app_without_github)]
async fn no_site_is_created_until_the_github_app_is_set_up(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let http = client::fake();
    let processes = process::fake();

    app.post("/sites")
        .acting_as(&user)
        .from("/sites/create")
        .form(FORM)
        .await
        .assert_redirect_back_with_errors(&["repository"])
        .assert_invalid_messages(&[("repository", "The GitHub App is not set up yet")]);

    http.assert_nothing_sent();
    processes.assert_nothing_ran();

    // A Site that's already there can't be deployed until it is.
    laravel::model::create!(Site {
        name: "demo",
        repository: "example/demo",
        domain: "demo.example.com",
        port: 8101
    })
    .await?;
    app.get("/sites/demo")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("github_is_configured", false);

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

#[laravel::test]
async fn a_renamed_repository_can_be_entered_on_the_site_page(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let site = Site::factory().create().await?;
    let _http = app::testing::fake_github();

    app.put(format!("/sites/{}/repository", site.name))
        .acting_as(&user)
        .from(&format!("/sites/{}", site.name))
        .form([("repository", "example/renamed")])
        .await
        .assert_redirect_to(format!("/sites/{}", site.name));

    let site = Site::find_or_fail(site.id).await?;
    assert_eq!(site.repository, "example/renamed");

    Ok(())
}

#[laravel::test]
async fn a_repository_the_github_app_cannot_read_is_not_switched_to(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let site = Site::factory().create().await?;
    let _http = client::fake()
        .with("api.github.com/repos/example/elsewhere/installation", 404)
        .with(
            "api.github.com/app",
            json!({ "html_url": "https://github.com/apps/test-console" }),
        );

    app.put(format!("/sites/{}/repository", site.name))
        .acting_as(&user)
        .from(&format!("/sites/{}", site.name))
        .form([("repository", "example/elsewhere")])
        .await
        .assert_redirect_back_with_errors(&["repository"]);

    let unchanged = Site::find_or_fail(site.id).await?;
    assert_eq!(unchanged.repository, site.repository);

    Ok(())
}
