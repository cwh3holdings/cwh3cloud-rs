use app::models::{Site, User};
use laravel::model::create;
use laravel::process::{self, Invocation};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";
const QUERY: &str = "sudo -n /opt/cwh3/bin/cwh3-site-database demo query *";

fn confirmed_password() -> Value {
    json!({ "auth": { "password_confirmed_at": laravel::now().timestamp().as_second() } })
}

async fn site(name: &str) -> laravel::Result<Site> {
    create!(Site {
        name: name,
        repository: format!("example/{name}"),
        domain: format!("{name}.example.com"),
        port: 8101
    })
    .await
}

/// The SQL the Console sent the script, and how it asked for it to run.
fn sent(process: &Invocation) -> (String, Vec<String>) {
    let sql = String::from_utf8(process.input().unwrap_or_default().to_vec()).unwrap_or_default();
    let arguments = process
        .arguments()
        .iter()
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect();

    (sql, arguments)
}

#[laravel::test]
async fn the_data_page_asks_for_the_password_first(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site("demo").await?;
    let processes = process::fake();

    app.get("/sites/demo/database/data")
        .acting_as(&user)
        .await
        .assert_inertia()
        .component("auth/ConfirmPassword");
    app.post("/sites/demo/database/queries")
        .from("/sites/demo/database/data")
        .acting_as(&user)
        .json(json!({ "sql": "SELECT 1" }))
        .await
        .assert_redirect_to("/sites/demo/database/data");

    processes.assert_nothing_ran();

    Ok(())
}

#[laravel::test]
async fn the_data_page_lists_the_tables(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site("demo").await?;
    let _processes = process::fake().with(
        "sudo -n /opt/cwh3/bin/cwh3-site-database demo schema",
        r#"[{"name":"posts","columns":[{"name":"id","type":"int8","nullable":false,"primary":true}],"foreign_keys":[]}]"#,
    );

    app.get("/sites/demo/database/data")
        .acting_as(&user)
        .with_session(confirmed_password())
        .await
        .assert_ok()
        .assert_inertia()
        .component("sites/Data")
        .equals("tables.0.name", "posts")
        .equals("tables.0.columns.0.primary", true);

    Ok(())
}

#[laravel::test]
async fn the_consoles_own_rows_are_never_shown(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site("console").await?;
    let processes = process::fake();

    app.get("/sites/console/database/data")
        .acting_as(&user)
        .with_session(confirmed_password())
        .await
        .assert_not_found();
    app.post("/sites/console/database/queries")
        .acting_as(&user)
        .with_session(confirmed_password())
        .json(json!({ "sql": "SELECT * FROM users" }))
        .await
        .assert_not_found();

    processes.assert_nothing_ran();

    Ok(())
}

#[laravel::test]
async fn a_query_only_reads_and_returns_its_rows(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site("demo").await?;
    let processes = process::fake().with(QUERY, "id,title\n\"1\",\"Hello\"\n\"2\",\n");

    app.post("/sites/demo/database/queries")
        .acting_as(&user)
        .with_session(confirmed_password())
        .json(json!({ "sql": "SELECT id, title FROM posts; -- both" }))
        .await
        .assert_ok()
        .assert_json_path("kind", "rows")
        .assert_json_path("columns", json!(["id", "title"]))
        .assert_json_path("rows", json!([["1", "Hello"], ["2", null]]))
        .assert_json_path("truncated", false)
        .assert_json_path("backed_up_as", Value::Null)
        .assert_json_path("source_table", "posts");

    processes.assert_ran_where(|process| {
        sent(process)
            == (
                "SELECT id, title FROM posts".to_owned(),
                [
                    "-n",
                    "/opt/cwh3/bin/cwh3-site-database",
                    "demo",
                    "query",
                    "read",
                    "rows",
                ]
                .map(String::from)
                .to_vec(),
            )
    });

    Ok(())
}

#[laravel::test]
async fn a_change_is_refused_until_it_is_asked_for(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site("demo").await?;
    let processes = process::fake()
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-database demo query read run",
            process::result()
                .error_output("ERROR:  25006: cannot execute UPDATE in a read-only transaction\nLOCATION:  PreventCommandIfReadOnly, utility.c:414\n")
                .exit_code(3),
        )
        .with("sudo -n /opt/cwh3/bin/cwh3-site-database demo query write run", "UPDATE 1\n");
    let sql = "UPDATE posts SET title = 'Hi' WHERE id = 1";

    app.post("/sites/demo/database/queries")
        .acting_as(&user)
        .with_session(confirmed_password())
        .json(json!({ "sql": sql }))
        .await
        .assert_ok()
        .assert_json_path("kind", "failed")
        .assert_json_path("changes_data", true)
        .assert_json_path("message", "ERROR: cannot execute UPDATE in a read-only transaction");

    app.post("/sites/demo/database/queries")
        .acting_as(&user)
        .with_session(confirmed_password())
        .json(json!({ "sql": sql, "change": true }))
        .await
        .assert_ok()
        .assert_json_path("kind", "done")
        .assert_json_path("message", "UPDATE 1")
        .assert_json_path("source_table", Value::Null);

    processes.assert_not_ran("sudo -n /opt/cwh3/bin/cwh3-site-database demo backup");

    Ok(())
}

#[laravel::test]
async fn a_drop_needs_the_sites_name_and_is_backed_up_first(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site("demo").await?;
    let processes = process::fake()
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-database demo backup",
            "Backed up demo (20261221T201500Z).\n",
        )
        .with(QUERY, "DROP TABLE\n");

    for confirm in [None, Some("other")] {
        app.post("/sites/demo/database/queries")
            .acting_as(&user)
            .with_session(confirmed_password())
            .json(json!({ "sql": "DROP TABLE posts", "change": true, "confirm": confirm }))
            .await
            .assert_unprocessable()
            .assert_json_path("errors.confirm.0", "Type demo to run it.");
    }
    processes.assert_nothing_ran();

    app.post("/sites/demo/database/queries")
        .acting_as(&user)
        .with_session(confirmed_password())
        .json(json!({ "sql": "DROP TABLE posts", "change": true, "confirm": "demo" }))
        .await
        .assert_ok()
        .assert_json_path("kind", "done")
        .assert_json_path("drastic", true)
        .assert_json_path("backed_up_as", "20261221T201500Z");

    processes.assert_ran_in_order([
        "sudo -n /opt/cwh3/bin/cwh3-site-database demo backup",
        "sudo -n /opt/cwh3/bin/cwh3-site-database demo query write run",
    ]);

    Ok(())
}

#[laravel::test]
async fn a_drastic_change_doesnt_run_when_the_backup_fails(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site("demo").await?;
    let processes = process::fake().with(
        "sudo -n /opt/cwh3/bin/cwh3-site-database demo backup",
        process::result()
            .error_output("Not enough free disk to back up demo.\n")
            .exit_code(1),
    );

    app.post("/sites/demo/database/queries")
        .acting_as(&user)
        .with_session(confirmed_password())
        .json(json!({ "sql": "DELETE FROM posts", "change": true, "confirm": "demo" }))
        .await
        .assert_ok()
        .assert_json_path("kind", "failed")
        .assert_json_path(
            "message",
            "The database couldn't be backed up first, so the statement didn't run. Not enough free disk to back up demo.",
        );

    processes.assert_not_ran(QUERY);

    Ok(())
}

#[laravel::test]
async fn only_one_statement_runs_at_a_time(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site("demo").await?;
    let processes = process::fake();

    app.post("/sites/demo/database/queries")
        .acting_as(&user)
        .with_session(confirmed_password())
        .json(json!({ "sql": "SELECT 1; DELETE FROM posts" }))
        .await
        .assert_unprocessable()
        .assert_json_path("errors.sql.0", "Run one statement at a time.");

    processes.assert_nothing_ran();

    Ok(())
}
