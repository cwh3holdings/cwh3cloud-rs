use app::models::{Site, User};
use laravel::model::create;
use laravel::process;
use laravel::testing::prelude::*;
use serde_json::Value;

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";

async fn site(name: &str) -> laravel::Result<Site> {
    create!(Site {
        name: name,
        repository: format!("example/{name}"),
        domain: format!("{name}.example.com"),
        port: 8101
    })
    .await
}

#[laravel::test]
async fn the_database_page_shows_its_size_tables_and_backups(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site("demo").await?;
    let _processes = process::fake()
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-database demo info",
            "size=8540963\nconnections=2\nbackups_in=s3\n",
        )
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-database demo schema",
            r#"[{"name":"posts","columns":[{"name":"id","type":"bigint","nullable":false,"primary":true}],"foreign_keys":[]}]"#,
        )
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-database demo backups",
            "20261213T030412Z 52311 s3\n20261212T030400Z-before-restore 51007 server\n",
        );

    app.get("/sites/demo/database")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("sites/Database")
        .equals("info.size", 8_540_963)
        .equals("tables.0.name", "posts")
        .equals("tables.0.columns.0.type", "bigint")
        .equals("backups.0.name", "20261213T030412Z")
        .equals("backups.0.taken_at", "2026-12-13T03:04:12Z")
        .equals("backups.0.before_restore", false)
        .equals("info.backups_in_s3", true)
        .equals("backups.0.in_s3", true)
        .equals("backups.1.before_restore", true)
        .equals("backups.1.in_s3", false);

    Ok(())
}

#[laravel::test]
async fn the_database_page_says_what_it_could_not_read(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site("demo").await?;
    let _processes = process::fake().with(
        "sudo -n /opt/cwh3/bin/cwh3-site-database demo *",
        process::result()
            .error_output("There is no Site called 'demo'.\n")
            .exit_code(65),
    );

    app.get("/sites/demo/database")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("info", Value::Null)
        .equals("tables", Value::Null)
        .equals("backups", Value::Null);

    Ok(())
}

#[laravel::test]
async fn back_up_now_runs_the_backup(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site("demo").await?;
    let processes = process::fake().with(
        "sudo -n /opt/cwh3/bin/cwh3-site-database demo backup",
        "Backed up demo (20261213T183000Z).\n",
    );

    app.post("/sites/demo/database/backups")
        .acting_as(&user)
        .await
        .assert_redirect_to("/sites/demo/database");

    processes.assert_ran("sudo -n /opt/cwh3/bin/cwh3-site-database demo backup");

    Ok(())
}

#[laravel::test]
async fn restore_runs_the_restore_for_that_backup(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site("demo").await?;
    let processes = process::fake().with(
        "sudo -n /opt/cwh3/bin/cwh3-site-database demo restore 20261213T030412Z",
        "Restored demo from 20261213T030412Z.\n",
    );

    app.post("/sites/demo/database/restore")
        .acting_as(&user)
        .form([("backup", "20261213T030412Z")])
        .await
        .assert_redirect_to("/sites/demo/database");

    processes.assert_ran("sudo -n /opt/cwh3/bin/cwh3-site-database demo restore 20261213T030412Z");

    Ok(())
}

#[laravel::test]
async fn restore_refuses_a_name_that_isnt_a_backup(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site("demo").await?;
    let processes = process::fake();

    app.post("/sites/demo/database/restore")
        .acting_as(&user)
        .form([("backup", "../../etc/passwd")])
        .await
        .assert_invalid_messages(&[("backup", "That isn't one of this Site's backups.")]);

    processes.assert_nothing_ran();

    Ok(())
}

#[laravel::test]
async fn the_console_has_no_database_page(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site("console").await?;
    let processes = process::fake();

    app.get("/sites/console/database")
        .acting_as(&user)
        .await
        .assert_not_found();
    app.post("/sites/console/database/backups")
        .acting_as(&user)
        .await
        .assert_not_found();
    app.post("/sites/console/database/restore")
        .acting_as(&user)
        .form([("backup", "20261213T030412Z")])
        .await
        .assert_not_found();

    assert!(processes.ran().is_empty());

    Ok(())
}
