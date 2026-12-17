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
async fn the_database_page_shows_its_size_owner_and_tables(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site("demo").await?;
    let _processes = process::fake().with(
        "sudo -n /opt/cwh3/bin/cwh3-site-database demo schema",
        r#"[{"name":"posts","columns":[{"name":"id","type":"bigint","nullable":false,"primary":true}],"foreign_keys":[]}]"#,
    );

    // No database is called demo in the test Postgres.
    app.get("/sites/demo/database")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("sites/Database")
        .equals("database", Value::Null)
        .equals("tables.0.name", "posts")
        .equals("tables.0.columns.0.type", "bigint")
        .missing("backups");

    Ok(())
}

#[laravel::test]
async fn the_database_page_shows_the_database_postgres_has_for_the_site(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    // The test database stands in for the Site's.
    let name: String = laravel::db::query!("SELECT current_database() AS name")
        .select_one()
        .await?
        .expect("a row")
        .try_get("name")?;
    site(&name).await?;
    let _processes = process::fake().with(&format!("sudo -n /opt/cwh3/bin/cwh3-site-database {name} schema"), "[]");

    app.get(format!("/sites/{name}/database"))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("database.name", &name)
        .has("database.owner")
        .has("database.size")
        .has("database.connections")
        .equals("tables", Value::Array(vec![]));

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
        .equals("tables", Value::Null);

    Ok(())
}

#[laravel::test]
async fn the_consoles_database_page_reads_its_own_tables(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site("console").await?;
    let processes = process::fake();
    laravel::db::query!(
        "CREATE SCHEMA audit_page_test;
         CREATE TABLE audit_page_test.entries (id bigserial PRIMARY KEY, site_id bigint REFERENCES sites (id))"
    )
    .unprepared()
    .await?;

    // The test database stands in for the Console's own, so its tables include sites. A table
    // outside public is named schema.table, and types are Postgres's own names.
    let response = app.get("/sites/console/database").acting_as(&user).await;
    laravel::db::query!("DROP SCHEMA audit_page_test CASCADE")
        .unprepared()
        .await?;
    response
        .assert_ok()
        .assert_inertia()
        .component("sites/Database")
        .satisfies("tables", |tables: Vec<Value>| {
            tables.iter().any(|table| table["name"] == "sites")
                && tables.iter().any(|table| {
                    table["name"] == "audit_page_test.entries"
                        && table["columns"][0]["type"] == "int8"
                        && table["columns"][0]["primary"] == true
                        && table["foreign_keys"][0]["foreign_table"] == "sites"
                })
        });

    processes.assert_nothing_ran();

    Ok(())
}

#[laravel::test]
async fn the_backups_page_lists_the_backups(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site("demo").await?;
    let _processes = process::fake()
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-database demo backups",
            "20261213T030412Z 52311 s3\n20261212T030400Z-before-restore 51007 server\n",
        )
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-database demo info",
            "size=8540963\nconnections=2\nbackups_in=s3\n",
        );

    app.get("/sites/demo/backups")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("sites/Backups")
        .equals("backups_in_s3", true)
        .equals("backups.0.name", "20261213T030412Z")
        .equals("backups.0.taken_at", "2026-12-13T03:04:12Z")
        .equals("backups.0.before_restore", false)
        .equals("backups.0.in_s3", true)
        .equals("backups.1.before_restore", true)
        .equals("backups.1.in_s3", false);

    Ok(())
}

#[laravel::test]
async fn the_backups_page_says_when_it_could_not_list_them(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site("demo").await?;
    let _processes = process::fake()
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-database demo backups",
            process::result().exit_code(1),
        )
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-database demo info",
            process::result().exit_code(1),
        );

    app.get("/sites/demo/backups")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("backups", Value::Null)
        .equals("backups_in_s3", Value::Null);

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

    app.post("/sites/demo/backups")
        .acting_as(&user)
        .await
        .assert_redirect_to("/sites/demo/backups");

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

    app.post("/sites/demo/backups/restore")
        .acting_as(&user)
        .form([("backup", "20261213T030412Z")])
        .await
        .assert_redirect_to("/sites/demo/backups");

    processes.assert_ran("sudo -n /opt/cwh3/bin/cwh3-site-database demo restore 20261213T030412Z");

    Ok(())
}

#[laravel::test]
async fn restore_refuses_a_name_that_isnt_a_backup(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site("demo").await?;
    let processes = process::fake();

    app.post("/sites/demo/backups/restore")
        .acting_as(&user)
        .form([("backup", "../../etc/passwd")])
        .await
        .assert_invalid_messages(&[("backup", "That isn't one of this Site's backups.")]);

    processes.assert_nothing_ran();

    Ok(())
}

#[laravel::test]
async fn the_console_has_no_backups_page(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site("console").await?;
    let processes = process::fake();

    app.get("/sites/console/backups")
        .acting_as(&user)
        .await
        .assert_not_found();
    app.post("/sites/console/backups")
        .acting_as(&user)
        .await
        .assert_not_found();
    app.post("/sites/console/backups/restore")
        .acting_as(&user)
        .form([("backup", "20261213T030412Z")])
        .await
        .assert_not_found();

    assert!(processes.ran().is_empty());

    Ok(())
}

#[laravel::test]
async fn the_site_page_shows_the_database_name_size_and_connections(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    // The test database stands in for the Site's.
    let name: String = laravel::db::query!("SELECT current_database() AS name")
        .select_one()
        .await?
        .expect("a row")
        .try_get("name")?;
    site(&name).await?;
    let _processes = process::fake();

    app.get(format!("/sites/{name}"))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("sites/Show")
        .equals("database.name", name.as_str())
        .satisfies("database.size", |size: Option<u64>| size.is_some_and(|size| size > 0))
        .satisfies("database.connections", |connections: u64| connections >= 1);

    Ok(())
}
