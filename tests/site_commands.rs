use app::models::{Site, SiteCommand, SiteCommandStatus, SiteKind, User};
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
            "-",
        ]) && process.input() == Some(b"users:create\0Ada Lovelace\0--admin\0".as_slice())
    });
    let command = SiteCommand::query().first_or_fail().await?;
    assert_eq!(command.command, "users:create 'Ada Lovelace' --admin");
    assert_eq!(command.status, SiteCommandStatus::Succeeded);
    assert_eq!(command.output.as_deref(), Some("User created.\n"));
    assert_eq!(command.exit_code, Some(0));

    Ok(())
}

#[laravel::test]
async fn a_password_is_hidden_everywhere_but_on_stdin(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    demo_site().await?;
    let processes = process::fake().with(
        "sudo -n /opt/cwh3/bin/cwh3-site-command demo -",
        "Created admin with password hunter22.\n",
    );

    app.post("/sites/demo/commands")
        .acting_as(&user)
        .form([("command", "admins:create 'Ada Lovelace' --password=hunter22")])
        .await
        .assert_redirect_to("/sites/demo/commands");

    processes.assert_ran_where(|process| {
        process.input() == Some(b"admins:create\0Ada Lovelace\0--password=hunter22\0".as_slice())
            && process
                .arguments()
                .iter()
                .all(|argument| argument.to_str() != Some("--password=hunter22"))
    });
    let command = SiteCommand::query().first_or_fail().await?;
    assert_eq!(command.command, "admins:create 'Ada Lovelace' --password=********");
    assert_eq!(
        command.output.as_deref(),
        Some("Created admin with password ********.\n")
    );
    let stored = laravel::db::query!("SELECT arguments FROM site_commands")
        .scalar::<String>()
        .await?
        .unwrap_or_default();
    assert!(!stored.is_empty());
    assert!(!stored.contains("hunter22"));
    let jobs = laravel::db::query!("SELECT COUNT(*) FROM jobs WHERE payload LIKE '%hunter22%'")
        .scalar::<i64>()
        .await?;
    assert_eq!(jobs, Some(0));

    app.get("/sites/demo/commands")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_dont_see("hunter22");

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

    for line in ["--help", "serve", "migrate 'unclosed", "", "users:create <NAME>"] {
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
    create!(SiteCommand {
        site_id: site.id,
        command: "migrate:status",
        arguments: Some(vec!["migrate:status".to_owned()]),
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
        .equals("available.1.commands.0.name", "posts:publish")
        // The History's refresh while a command runs doesn't list the commands again.
        .reload_only(&["history", "is_busy"])
        .await
        .missing("available");
    assert_eq!(processes.ran().len(), 1);

    Ok(())
}

#[laravel::test]
async fn a_php_site_runs_and_lists_artisan_commands(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    create!(Site {
        name: "shop",
        kind: SiteKind::Php,
        repository: "example/shop",
        domain: "shop.example.com",
        port: 8102
    })
    .await?;
    let processes = process::fake()
        .with("sudo -n /opt/cwh3/bin/cwh3-site-command shop -", "Invited ada@example.com\n")
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-command shop list *json*",
            r#"{"application":{},"commands":[{"name":"migrate","description":"Run the migrations","hidden":false},{"name":"users:invite","description":"Invite someone","hidden":false}]}"#,
        )
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-command shop --app-commands",
            "\n[\"users:invite\"]\n",
        )
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-command shop help users:invite *json*",
            r#"{"name":"users:invite","description":"Invite someone","usage":["users:invite [--admin] [--] <email>"],"definition":{"arguments":{"email":{"name":"email","is_required":true,"description":"Their address"}},"options":{"admin":{"name":"--admin","shortcut":"","accept_value":false,"description":"Make them an admin","default":false}}}}"#,
        );

    app.post("/sites/shop/commands")
        .acting_as(&user)
        .form([("command", "users:invite ada@example.com --admin")])
        .await
        .assert_redirect_to("/sites/shop/commands");
    processes
        .assert_ran_where(|process| process.input() == Some(b"users:invite\0ada@example.com\0--admin\0".as_slice()));

    app.get("/sites/shop/commands?list=true&help=users:invite")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("history.0.output", "Invited ada@example.com\n")
        .equals("available.0.namespace", "This app's own commands")
        .equals("available.0.commands.0.name", "users:invite")
        .equals("available.1.commands.0.name", "migrate")
        .reload_only(&["command_help"])
        .await
        .equals("command_help.help.arguments.0.name", "<email>")
        .equals("command_help.help.options.0.flag", "--admin");

    Ok(())
}

#[laravel::test]
async fn a_commands_options_load_only_when_asked_for(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    demo_site().await?;
    let processes = process::fake().with(
        "sudo -n /opt/cwh3/bin/cwh3-site-command demo help migrate",
        "Run the pending migrations\n\nUsage: app migrate [OPTIONS]\n\nOptions:\n      --step <STEP>\n          How many to run\n\n  -q, --quiet\n          Show errors only\n",
    );

    let page = app
        .get("/sites/demo/commands?help=migrate")
        .acting_as(&user)
        .await
        .assert_inertia();
    page.missing("command_help");
    assert!(processes.ran().is_empty());

    page.reload_only(&["command_help"])
        .await
        .equals("command_help.name", "migrate")
        .equals("command_help.help.usage", "migrate [OPTIONS]")
        .equals("command_help.help.options.0.flag", "--step")
        .equals("command_help.help.options.0.value", "STEP")
        .equals("command_help.help.options.1.short", "-q");
    assert_eq!(processes.ran().len(), 1);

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
