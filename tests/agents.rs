use app::models::{AgentToken, Deployment, DeploymentKind, DeploymentStatus, Site, SiteKind, User};
use laravel::model::create;
use laravel::process;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";

async fn site(name: &str, port: i32) -> laravel::Result<Site> {
    create!(Site {
        name: name,
        repository: format!("example/{name}"),
        domain: format!("{name}.example.com"),
        port: port,
    })
    .await
}

fn call(id: u64, tool: &str, arguments: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": tool, "arguments": arguments } })
}

#[laravel::test]
async fn a_new_token_is_shown_once_and_can_be_revoked(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let demo = site("demo", 8101).await?;

    app.post("/sites/demo/agents")
        .acting_as(&user)
        .form([("name", "Laptop")])
        .await
        .assert_redirect_to("/sites/demo/agents");

    let token = AgentToken::query().first().await?.unwrap();
    assert_eq!((token.site_id, token.name.as_str()), (demo.id, "Laptop"));
    assert_eq!(token.token_hash.len(), 64, "only the hash is kept");

    app.get("/sites/demo/agents")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("sites/Agents")
        .equals("tokens.0.name", "Laptop")
        .equals("new_token", Value::Null)
        .equals("token_variable", "CWH3_CLOUD_DEMO_TOKEN")
        .equals(
            "mcp_json",
            app::http::handlers::agents::mcp_json(
                &format!("{}/mcp", laravel::config().app.url.trim_end_matches('/')),
                "CWH3_CLOUD_DEMO_TOKEN",
            ),
        );

    app.delete(format!("/sites/demo/agents/{}", token.id))
        .acting_as(&user)
        .await
        .assert_redirect_to("/sites/demo/agents");
    assert!(AgentToken::query().first().await?.is_none());

    Ok(())
}

#[laravel::test]
async fn the_mcp_server_needs_a_valid_token(app: Application) -> laravel::Result<()> {
    let demo = site("demo", 8101).await?;
    AgentToken::issue(&demo, "Laptop").await?;
    let ping = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" });

    app.post("/mcp").json(ping.clone()).await.assert_unauthorized();
    app.post("/mcp")
        .token("cwh3_not-a-real-token")
        .json(ping)
        .await
        .assert_unauthorized();

    Ok(())
}

#[laravel::test]
async fn an_agent_connects_and_lists_the_read_only_tools(app: Application) -> laravel::Result<()> {
    let demo = site("demo", 8101).await?;
    let (token, _) = AgentToken::issue(&demo, "Laptop").await?;

    app.post("/mcp")
        .token(&token)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } } }))
        .await
        .assert_ok()
        .assert_json_path("result.protocolVersion", "2025-03-26")
        .assert_json_path("result.serverInfo.name", "CWH3 Cloud");

    app.post("/mcp")
        .token(&token)
        .json(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
        .await
        .assert_status(202);

    app.post("/mcp")
        .token(&token)
        .json(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }))
        .await
        .assert_ok()
        .assert_json_path("result.tools.0.name", "get-site")
        .assert_json_path("result.tools.0.annotations.readOnlyHint", true);

    app.post("/mcp")
        .token(&token)
        .json(json!({ "jsonrpc": "2.0", "id": 3, "method": "resources/list" }))
        .await
        .assert_json_path("error.code", -32601);

    app.get("/mcp").token(&token).await.assert_status(405);
    app.post("/mcp")
        .token(&token)
        .header("origin", "https://elsewhere.example.com")
        .json(json!({ "jsonrpc": "2.0", "id": 4, "method": "ping" }))
        .await
        .assert_forbidden();

    let used = AgentToken::query().first().await?.unwrap();
    assert!(used.last_used_at.is_some());

    Ok(())
}

#[laravel::test]
async fn tools_answer_about_the_tokens_site_only(app: Application) -> laravel::Result<()> {
    let _http = laravel::http::client::fake();
    let demo = site("demo", 8101).await?;
    let other = site("other", 8102).await?;
    let (token, _) = AgentToken::issue(&demo, "Laptop").await?;
    let theirs = create!(Deployment {
        site_id: other.id,
        kind: DeploymentKind::Deploy,
        status: DeploymentStatus::Failed,
        output: "secret failure",
    })
    .await?;
    let _processes = process::fake().with(
        "sudo -n /opt/cwh3/bin/cwh3-site-env demo show",
        "APP_KEY=base64:not-for-agents\nDB_PASSWORD=hunter2\n",
    );

    app.post("/mcp")
        .token(&token)
        .json(call(1, "get-site", json!({})))
        .await
        .assert_ok()
        .assert_json_path("result.structuredContent.name", "demo")
        .assert_json_path("result.isError", false);

    app.post("/mcp")
        .token(&token)
        .json(call(2, "get-deployment", json!({ "id": theirs.id })))
        .await
        .assert_json_path("result.isError", true)
        .assert_dont_see("secret failure");

    app.post("/mcp")
        .token(&token)
        .json(call(3, "list-env-names", json!({})))
        .await
        .assert_json_path("result.structuredContent.names", json!(["APP_KEY", "DB_PASSWORD"]))
        .assert_dont_see("hunter2")
        .assert_dont_see("not-for-agents");

    app.post("/mcp")
        .token(&token)
        .json(call(4, "deploy", json!({})))
        .await
        .assert_json_path("error.code", -32602);

    Ok(())
}

#[laravel::test]
async fn agents_read_failed_jobs_migrations_and_requests(app: Application) -> laravel::Result<()> {
    let demo = site("demo", 8101).await?;
    let (token, _) = AgentToken::issue(&demo, "Laptop").await?;
    let now = laravel::time::Timestamp::now().as_second() as f64;
    let request = |seconds_ago: f64, uri: &str, status: u16| {
        json!({ "ts": now - seconds_ago, "request": { "method": "GET", "host": "demo.example.com", "uri": uri }, "duration": 0.25, "status": status })
            .to_string()
    };
    let log = format!(
        "size=900 modified=1765800000\n{}\n{}\n{}\n",
        request(7200.0, "/old", 500),
        request(60.0, "/missing?token=secret", 404),
        request(30.0, "/", 200),
    );
    let _processes = process::fake()
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-inspect demo failed-jobs 5",
            r#"[{"id":3,"queue":"default","failed_at":"2026-12-15T10:00:00","job":"app::jobs::SendWelcome","error":"connection refused"}]"#,
        )
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-inspect demo migrations",
            "ran\t1\t0001_01_01_000000_create_users_table\nran\t1\t2026_01_01_000000_dropped\nfile\t0001_01_01_000000_create_users_table\nfile\t2026_12_15_000000_create_posts_table\n",
        )
        .with("sudo -n /opt/cwh3/bin/cwh3-site-inspect demo access-log 4194304", log);

    app.post("/mcp")
        .token(&token)
        .json(call(1, "list-failed-jobs", json!({ "limit": 5 })))
        .await
        .assert_json_path("result.structuredContent.failed_jobs.0.job", "app::jobs::SendWelcome")
        .assert_json_path("result.structuredContent.failed_jobs.0.error", "connection refused");

    app.post("/mcp")
        .token(&token)
        .json(call(2, "list-failed-jobs", json!({ "limit": 51 })))
        .await
        .assert_json_path("result.isError", true);

    app.post("/mcp")
        .token(&token)
        .json(call(3, "get-migrations", json!({})))
        .await
        .assert_json_path("result.structuredContent.migrations_table", true)
        .assert_json_path(
            "result.structuredContent.pending",
            json!(["2026_12_15_000000_create_posts_table"]),
        )
        .assert_json_path(
            "result.structuredContent.ran_without_file",
            json!(["2026_01_01_000000_dropped"]),
        )
        .assert_json_path("result.structuredContent.files_in_live_deployment", 2);

    app.post("/mcp")
        .token(&token)
        .json(call(4, "get-requests", json!({ "period": "hour" })))
        .await
        .assert_json_path("result.structuredContent.period", "hour")
        .assert_json_path("result.structuredContent.requests", 2)
        .assert_json_path("result.structuredContent.domains.0.status_4xx", 1)
        .assert_json_path("result.structuredContent.errors.0.path", "/missing")
        .assert_json_path("result.structuredContent.note", Value::Null)
        .assert_dont_see("secret");

    app.post("/mcp")
        .token(&token)
        .json(call(5, "get-requests", json!({ "period": "week" })))
        .await
        .assert_json_path("result.isError", true);

    Ok(())
}

#[laravel::test]
async fn agents_read_services_the_queue_and_backups(app: Application) -> laravel::Result<()> {
    let _http = laravel::http::client::fake();
    let demo = site("demo", 8101).await?;
    let (token, _) = AgentToken::issue(&demo, "Laptop").await?;
    let _processes = process::fake()
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-queue demo status",
            "enabled=yes\nworker=active\nmemory=1024\nconnection=database\nwaiting=3\nfailed=1\n",
        )
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-schedule demo status",
            "enabled=no\nstate=inactive\nlast_run=1797181200\nlast_exit=1\n",
        )
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-realtime demo status",
            "enabled=yes\nstate=active\nconnections=4\nhost=demo.example.com\nkey=demokey\n",
        )
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-database demo backups",
            "20261214T030000Z 2048 s3\n20261213T120000Z-before-restore 1024 server\n",
        );

    app.post("/mcp")
        .token(&token)
        .json(call(1, "get-site", json!({})))
        .await
        .assert_json_path("result.structuredContent.services.queue.state", "on")
        .assert_json_path("result.structuredContent.services.scheduler.state", "off")
        .assert_json_path(
            "result.structuredContent.services.scheduler.last_run",
            "2026-12-13T17:00:00Z",
        )
        .assert_json_path("result.structuredContent.services.scheduler.last_exit_code", 1)
        .assert_json_path("result.structuredContent.services.realtime.state", "on")
        .assert_json_path("result.structuredContent.services.realtime.connections", 4)
        .assert_json_path("result.structuredContent.services.realtime.app_key", "demokey")
        .assert_json_path("result.structuredContent.services.storage.state", "not set up")
        .assert_json_path("result.structuredContent.services.email.from_domains", json!([]));

    app.post("/mcp")
        .token(&token)
        .json(call(2, "get-server-status", json!({})))
        .await
        .assert_json_path("result.structuredContent.site.queue.on", true)
        .assert_json_path("result.structuredContent.site.queue.worker", "active")
        .assert_json_path(
            "result.structuredContent.site.queue.state",
            "Healthy: running jobs now.",
        )
        .assert_json_path(
            "result.structuredContent.site.queue.queue_connection_in_env",
            "database",
        )
        .assert_json_path("result.structuredContent.site.queue.jobs_waiting", 3)
        .assert_json_path("result.structuredContent.site.queue.jobs_failed", 1);

    app.post("/mcp")
        .token(&token)
        .json(call(3, "list-backups", json!({})))
        .await
        .assert_json_path("result.isError", false)
        .assert_json_path("result.structuredContent.backups.0.name", "20261214T030000Z")
        .assert_json_path("result.structuredContent.backups.0.bytes", 2048)
        .assert_json_path("result.structuredContent.backups.0.in_s3", true)
        .assert_json_path("result.structuredContent.backups.1.before_restore", true);

    Ok(())
}

async fn php_site() -> laravel::Result<Site> {
    create!(Site {
        name: "shop",
        kind: SiteKind::Php,
        repository: "example/shop",
        domain: "shop.example.com",
        port: 8102,
    })
    .await
}

#[laravel::test]
async fn an_agent_is_told_what_the_site_runs(app: Application) -> laravel::Result<()> {
    let initialize = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} });

    for (site, words) in [
        (site("demo", 8101).await?, "a Laravel Rust app"),
        (php_site().await?, "a Laravel PHP app"),
    ] {
        let (token, _) = AgentToken::issue(&site, "Laptop").await?;
        app.post("/mcp")
            .token(&token)
            .json(initialize.clone())
            .await
            .assert_ok()
            .assert_see(words);
    }

    Ok(())
}

#[laravel::test]
async fn an_agent_reads_a_php_sites_log_files(app: Application) -> laravel::Result<()> {
    let (token, _) = AgentToken::issue(&php_site().await?, "Laptop").await?;
    let processes = process::fake()
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-logs shop files",
            "200\t1797181300\tlaravel-2026-12-13.log\n285\t1797181200\tphp-fpm.log\n",
        )
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-logs shop file laravel-2026-12-13.log 262144",
            concat!(
                "[2026-12-13 17:00:00] production.INFO: Payment started\n",
                "[2026-12-13 17:00:01] production.WARNING: Payment slow\n",
                "[2026-12-13 17:00:02] production.CRITICAL: Payment failed {\"order\":42}\n#0 x.php\n",
            ),
        )
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-logs shop 200",
            r#"{"__REALTIME_TIMESTAMP":"1797181200000000","MESSAGE":"[NOTICE] fpm is running, pid 7","PRIORITY":"5","_PID":"7"}"#,
        );

    app.post("/mcp")
        .token(&token)
        .json(call(1, "read-logs", json!({})))
        .await
        .assert_ok()
        .assert_json_path("result.structuredContent.file", "laravel-2026-12-13.log")
        .assert_json_path("result.structuredContent.read", "the whole file")
        .assert_json_path("result.structuredContent.files.1.name", "php-fpm.log")
        .assert_json_path("result.structuredContent.entries.0.level", "critical")
        .assert_json_path(
            "result.structuredContent.entries.0.text",
            "[2026-12-13 17:00:02] production.CRITICAL: Payment failed {\"order\":42}\n#0 x.php",
        )
        .assert_json_path("result.structuredContent.entries.2.level", "info");

    app.post("/mcp")
        .token(&token)
        .json(call(
            2,
            "read-logs",
            json!({ "level": "warning", "search": "PAYMENT", "limit": 1 }),
        ))
        .await
        .assert_ok()
        .assert_json_path("result.structuredContent.entries.0.level", "critical")
        .assert_dont_see("Payment slow");

    app.post("/mcp")
        .token(&token)
        .json(call(3, "read-logs", json!({ "file": "journal" })))
        .await
        .assert_ok()
        .assert_json_path("result.structuredContent.entries.0.summary", "fpm is running, pid 7");

    for arguments in [
        json!({ "file": "../../.env" }),
        json!({ "level": "loud" }),
        json!({ "limit": 0 }),
    ] {
        app.post("/mcp")
            .token(&token)
            .json(call(4, "read-logs", arguments))
            .await
            .assert_ok()
            .assert_json_path("result.isError", true);
    }
    assert!(!processes.ran().iter().any(|process| process.command().contains(".env")));

    Ok(())
}

#[laravel::test]
async fn a_rust_site_has_no_log_files_to_ask_for(app: Application) -> laravel::Result<()> {
    let (token, _) = AgentToken::issue(&site("demo", 8101).await?, "Laptop").await?;
    let processes = process::fake();

    app.post("/mcp")
        .token(&token)
        .json(call(1, "read-logs", json!({ "file": "laravel.log" })))
        .await
        .assert_ok()
        .assert_json_path("result.isError", true);

    assert!(processes.ran().is_empty());

    Ok(())
}
