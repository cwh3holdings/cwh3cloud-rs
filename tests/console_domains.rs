use app::models::{SetupStatus, Site, User};
use laravel::db::Json;
use laravel::http::client;
use laravel::model::{create, update};
use laravel::process;
use laravel::testing::prelude::*;

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";

/// The Console, with the name `name` when it has one.
fn console(name: &str) -> Application {
    app::testing::configure()
        .with_envs([
            ("APP_URL", "https://console.example.com"),
            ("CONSOLE_NAME", name),
            ("AWS_ACCESS_KEY_ID", ""),
            ("AWS_SECRET_ACCESS_KEY", ""),
        ])
        .create()
}

fn named() -> Application {
    console("main-cloud")
}

fn unnamed() -> Application {
    console("")
}

/// The Console's own Site, which bootstrap.sh lists, so its setup was never recorded.
async fn site() -> laravel::Result<Site> {
    create!(Site {
        name: Site::CONSOLE,
        repository: "example/console",
        domain: "console.example.com",
        port: 8001
    })
    .await
}

async fn site_with_another_domain() -> laravel::Result<Site> {
    let mut site = site().await?;
    update!(site {
        aliases: Json(vec!["cloud.example.org".to_owned()])
    })
    .await?;
    Ok(site)
}

fn scripts(env: &str) -> process::ProcessFake {
    process::fake()
        .with("sudo -n /opt/cwh3/bin/cwh3-site-domains *", process::result())
        .with("sudo -n /opt/cwh3/bin/cwh3-site-env console show", env)
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-env console save *",
            "Saved the .env.\nThe Console restarts in a few seconds.\n",
        )
}

async fn reload() -> laravel::Result<Site> {
    Site::query().filter(Site::name.eq(Site::CONSOLE)).first_or_fail().await
}

#[laravel::test(app = unnamed)]
async fn the_console_gets_another_domain_without_being_created_or_deployed(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site().await?;
    let processes = scripts("");

    app.post("/sites/console/domains")
        .acting_as(&user)
        .form([("domain", "cloud.example.org"), ("role", "serve")])
        .await
        .assert_redirect_to("/sites/console/domains");

    processes
        .assert_ran("sudo -n /opt/cwh3/bin/cwh3-site-domains console main console.example.com serve cloud.example.org");
    let commands: Vec<String> = processes
        .ran()
        .iter()
        .map(|process| process.command().to_owned())
        .collect();
    assert!(
        !commands
            .iter()
            .any(|command| command.contains("cwh3-site-create") || command.contains("deploy")),
        "{commands:?}"
    );
    let site = reload().await?;
    assert_eq!(site.setup_status, Some(SetupStatus::Succeeded));
    assert_eq!(site.port, 8001);
    assert!(site.setup_output.ends_with("Done."));

    Ok(())
}

#[laravel::test(app = named)]
async fn a_new_main_domain_moves_the_consoles_address(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site_with_another_domain().await?;
    let http = client::fake()
        .with("https://cloud.example.org/up", 200)
        .with("api.github.com/app/hook/config", 200);
    let processes = scripts("APP_URL=https://console.example.com\nCONSOLE_NAME=main-cloud\n");

    app.put("/sites/console/main-domain")
        .acting_as(&user)
        .form([("domain", "cloud.example.org")])
        .await
        .assert_redirect_to("/sites/console/domains");

    processes
        .assert_ran("sudo -n /opt/cwh3/bin/cwh3-site-domains console main cloud.example.org serve console.example.com");
    processes.assert_ran_where(|process: &process::Invocation| {
        process
            .command()
            .starts_with("sudo -n /opt/cwh3/bin/cwh3-site-env console save ")
            && process.input() == Some(b"APP_URL=https://cloud.example.org\nCONSOLE_NAME=main-cloud\n".as_slice())
    });
    let site = reload().await?;
    assert_eq!(site.domain, "cloud.example.org");
    assert_eq!(site.aliases.0, vec!["console.example.com"]);
    assert_eq!(site.replaced_domain, None);
    assert_eq!(site.setup_status, Some(SetupStatus::Succeeded));
    http.assert_sent(|request: &client::Request| {
        request.url() == "https://api.github.com/app/hook/config"
            && String::from_utf8_lossy(request.body()).contains("https://cloud.example.org/github/webhook")
    });

    Ok(())
}

#[laravel::test(app = named)]
async fn a_webhook_github_doesnt_move_is_tried_again(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site_with_another_domain().await?;
    let _http = client::fake()
        .with("https://cloud.example.org/up", 200)
        .with("api.github.com/app/hook/config", 500);
    let processes = scripts("APP_URL=https://console.example.com\n");

    app.put("/sites/console/main-domain")
        .acting_as(&user)
        .form([("domain", "cloud.example.org")])
        .await
        .assert_redirect_to("/sites/console/domains");

    // The address moves all the same.
    assert!(
        processes
            .ran()
            .iter()
            .any(|process| process.command().contains("cwh3-site-env console save "))
    );
    let site = reload().await?;
    assert_eq!(site.setup_status, Some(SetupStatus::Failed));
    assert!(site.setup_output.contains("GitHub didn't take the new webhook address"));

    let _http = client::fake().with("api.github.com/app/hook/config", 200);
    let _processes = scripts("APP_URL=https://cloud.example.org\n");
    app.post("/sites/console/setup").acting_as(&user).await;
    let site = reload().await?;
    assert_eq!(site.setup_status, Some(SetupStatus::Succeeded));
    assert_eq!(site.replaced_domain, None);

    Ok(())
}

#[laravel::test(app = unnamed)]
async fn a_console_without_a_name_keeps_its_main_domain(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site_with_another_domain().await?;
    let processes = process::fake();

    app.get("/sites/console/domains")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("needs_name", true);
    app.put("/sites/console/main-domain")
        .acting_as(&user)
        .from("/sites/console/domains")
        .form([("domain", "cloud.example.org")])
        .await
        .assert_redirect_back_with_errors(&["domain"]);

    assert!(!processes.ran().iter().any(|process| process.command().contains("sudo")));
    assert_eq!(reload().await?.domain, "console.example.com");

    Ok(())
}
