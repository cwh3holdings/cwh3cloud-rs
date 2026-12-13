use app::models::{Site, SiteCommand, SiteCommandStatus, User};
use laravel::db::Json;
use laravel::model::create;
use laravel::process;
use laravel::testing::prelude::*;

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";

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
async fn a_command_runs_as_the_sites_user_with_its_arguments_as_typed(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    demo_site().await?;
    let processes = process::fake().with("sudo -n /opt/cwh3/bin/cwh3-site-command demo *", "User created.\n");

    app.post("/sites/demo/commands")
        .acting_as(&user)
        .form([("command", "users:create 'Ada Lovelace' --admin")])
        .await
        .assert_redirect_to("/sites/demo/commands");

    processes.assert_ran_where(|process| {
        process.arguments().iter().filter_map(|argument| argument.to_str()).eq([
            "-n",
            "/opt/cwh3/bin/cwh3-site-command",
            "demo",
            "users:create",
            "Ada Lovelace",
            "--admin",
        ])
    });
    let command = SiteCommand::query().first_or_fail().await?;
    assert_eq!(command.command, "users:create 'Ada Lovelace' --admin");
    assert_eq!(command.status, SiteCommandStatus::Succeeded);
    assert_eq!(command.output.as_deref(), Some("User created.\n"));
    assert_eq!(command.exit_code, Some(0));

    Ok(())
}

#[laravel::test]
async fn a_failing_command_keeps_its_output_and_exit_code(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    demo_site().await?;
    let _processes = process::fake().with(
        "sudo *",
        process::result()
            .output("Migrating…\n")
            .error_output("relation already exists\n")
            .exit_code(1),
    );

    app.post("/sites/demo/commands")
        .acting_as(&user)
        .form([("command", "migrate")])
        .await
        .assert_redirect_to("/sites/demo/commands");

    let command = SiteCommand::query().first_or_fail().await?;
    assert_eq!(command.status, SiteCommandStatus::Failed);
    assert_eq!(command.output.as_deref(), Some("Migrating…\nrelation already exists\n"));
    assert_eq!(command.exit_code, Some(1));

    Ok(())
}

#[laravel::test]
async fn only_a_command_name_can_start_the_line(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    demo_site().await?;
    let processes = process::fake();

    for line in ["--help", "serve", "migrate 'unclosed", ""] {
        app.post("/sites/demo/commands")
            .acting_as(&user)
            .from("/sites/demo/commands")
            .form([("command", line)])
            .await
            .assert_redirect_back_with_errors(&["command"]);
    }

    assert!(processes.ran().is_empty());
    assert_eq!(SiteCommand::query().count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn the_page_lists_the_history_and_on_request_the_sites_commands(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let site = demo_site().await?;
    let arguments = Json(vec!["migrate:status".to_owned()]);
    create!(SiteCommand {
        site_id: site.id,
        command: "migrate:status",
        arguments: arguments,
        status: SiteCommandStatus::Running,
    })
    .await?;
    let processes = process::fake().with(
        "sudo -n /opt/cwh3/bin/cwh3-site-command demo list",
        "Commands:\n  migrate   Run the pending migrations\n\n posts\n  posts:publish  Publish a post\n",
    );

    app.get("/sites/demo/commands")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("sites/Commands")
        .equals("history.0.command", "migrate:status")
        .equals("is_busy", true)
        .equals("listed", false);
    assert!(processes.ran().is_empty());

    app.get("/sites/demo/commands?list=true")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("available.0.commands.0.name", "migrate")
        .equals("available.1.namespace", "posts")
        .equals("available.1.commands.0.name", "posts:publish");

    Ok(())
}

#[laravel::test]
async fn the_consoles_commands_arent_run_from_the_page(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    create!(Site {
        name: "console",
        repository: "example/console",
        domain: "console.example.com",
        port: 8001
    })
    .await?;
    let processes = process::fake();

    app.get("/sites/console/commands")
        .acting_as(&user)
        .await
        .assert_not_found();
    app.post("/sites/console/commands")
        .acting_as(&user)
        .form([("command", "migrate")])
        .await
        .assert_not_found();

    assert!(processes.ran().is_empty());

    Ok(())
}
