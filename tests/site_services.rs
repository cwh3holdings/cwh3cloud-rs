use app::models::{Site, User};
use laravel::http::client;
use laravel::model::{create, update};
use laravel::process;
use laravel::testing::prelude::*;
use serde_json::json;

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";

async fn deployed_site() -> laravel::Result<Site> {
    let mut site = create!(Site {
        name: "demo",
        repository: "example/demo",
        domain: "demo.example.com",
        port: 8101
    })
    .await?;
    update!(site {
        live_release: Some("20261216000000".to_owned())
    })
    .await?;
    Ok(site)
}

fn systemctl_show(app: &str, worker: &str) -> String {
    format!("Id=cwh3-site-demo.service\n{app}\n\nId=cwh3-site-demo-worker.service\n{worker}\n")
}

#[laravel::test]
async fn the_dashboard_says_when_systemd_gave_up_on_a_sites_app(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    deployed_site().await?;
    let _http = client::fake().with("*", 200);
    let _processes = process::fake().with(
        "systemctl show cwh3-site-demo.service cwh3-site-demo-worker.service *",
        systemctl_show(
            "ActiveState=failed\nSubState=failed\nUnitFileState=enabled\nResult=start-limit-hit",
            "ActiveState=inactive\nSubState=dead\nUnitFileState=disabled\nResult=success",
        ),
    );

    app.get("/")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("sites.0.services.app", "failed")
        .equals("sites.0.services.worker", "off");

    Ok(())
}

#[laravel::test]
async fn the_site_page_says_when_its_queue_worker_is_down(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    deployed_site().await?;
    let _http = client::fake().with("*", 200);
    let _processes = process::fake().with(
        "systemctl show cwh3-site-demo.service cwh3-site-demo-worker.service *",
        systemctl_show(
            "ActiveState=active\nSubState=running\nUnitFileState=enabled\nResult=success",
            "ActiveState=inactive\nSubState=dead\nUnitFileState=enabled\nResult=success",
        ),
    );

    app.get("/sites/demo")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("sites/Show")
        .equals("services.app", "running")
        .equals("services.worker", "stopped");

    Ok(())
}

#[laravel::test]
async fn a_queue_worker_waiting_for_jobs_is_not_down(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    deployed_site().await?;
    let _http = client::fake().with("*", 200);
    let _processes = process::fake().with(
        "systemctl show cwh3-site-demo.service cwh3-site-demo-worker.service cwh3-queue-watcher.service *",
        systemctl_show(
            "ActiveState=active\nSubState=running\nUnitFileState=enabled\nResult=success",
            "ActiveState=inactive\nSubState=dead\nUnitFileState=enabled\nResult=success\n\n\
             Id=cwh3-queue-watcher.service\nActiveState=active\nSubState=running\nUnitFileState=enabled",
        ),
    );

    app.get("/")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("sites.0.services.worker", "idle");

    Ok(())
}

#[laravel::test]
async fn a_site_with_nothing_deployed_has_nothing_to_run(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    create!(Site {
        name: "demo",
        repository: "example/demo",
        domain: "demo.example.com",
        port: 8101
    })
    .await?;
    let _http = client::fake().with("*", 200);
    let processes = process::fake();

    app.get("/sites/demo")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("services", json!(null));
    processes.assert_not_ran("systemctl show cwh3-site-demo.service *");

    Ok(())
}

#[laravel::test]
async fn the_site_page_lists_its_services_as_php_does(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let mut site = deployed_site().await?;
    update!(site {
        setup_status: Some(app::models::SetupStatus::Succeeded),
        storage_status: Some(app::models::SetupStatus::Succeeded),
        storage_bucket: Some("cwh3-demo".to_owned())
    })
    .await?;
    let _http = client::fake().with("*", 200);
    let _processes = process::fake()
        .with(
            "systemctl show cwh3-site-demo.service cwh3-site-demo-worker.service *",
            systemctl_show(
                "ActiveState=active\nSubState=running\nUnitFileState=enabled\nResult=success",
                "ActiveState=active\nSubState=running\nUnitFileState=enabled\nResult=success",
            ),
        )
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-queue demo status",
            "enabled=yes\nworker=active\n",
        )
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-schedule demo status",
            "enabled=no\nstate=inactive\n",
        )
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-realtime demo status",
            "enabled=yes\nstate=active\n",
        )
        .with("systemctl is-active --quiet caddy", "")
        .with("systemctl is-active --quiet postgresql", "");

    app.get("/sites/demo")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("sites/Show")
        // The test server has no Caddy entry for the Site.
        .equals("service_rows.0.label", "Web server (Caddy)")
        .equals("service_rows.0.state", "No entry")
        .equals("service_rows.1.label", "App (its own service)")
        .equals("service_rows.1.state", "Running")
        .equals("service_rows.2.label", "Database (Postgres)")
        .equals("service_rows.2.state", "Not found")
        .equals("service_rows.2.detail", "No database called demo.")
        .equals("service_rows.3.label", "Queue")
        .equals("service_rows.3.state", "On")
        .equals("service_rows.3.href", "/sites/demo/queue")
        .equals("service_rows.4.label", "Scheduler")
        .equals("service_rows.4.state", "Off")
        .equals("service_rows.4.detail", "Optional Service")
        .equals("service_rows.5.label", "Realtime (Reverb)")
        .equals("service_rows.5.state", "On")
        .equals("service_rows.5.href", "/sites/demo/realtime")
        .equals("service_rows.6.label", "Storage (S3)")
        .equals("service_rows.6.state", "Setup done")
        .equals("service_rows.6.detail", "Bucket cwh3-demo")
        .equals("service_rows.7.label", "CDN (CloudFront)")
        .equals("service_rows.7.detail", "Optional Service")
        .equals("service_rows.7.href", "/sites/demo/cdn")
        .equals("service_rows.8.label", "Email (SES)")
        .equals("service_rows.8.state", "Not set up");

    Ok(())
}

#[laravel::test]
async fn the_services_card_shows_the_sites_database_and_hides_pages_until_setup(
    app: Application,
) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    // The test database stands in for the Site's.
    let name: String = laravel::db::query!("SELECT current_database() AS name")
        .select_one()
        .await?
        .expect("a row")
        .try_get("name")?;
    create!(Site {
        name: name.as_str(),
        repository: "example/demo",
        domain: "demo.example.com",
        port: 8101
    })
    .await?;
    let _http = client::fake().with("*", 200);
    let _processes = process::fake();

    app.get(format!("/sites/{name}"))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("service_rows.1.state", "Not deployed")
        .equals("service_rows.2.label", "Database (Postgres)")
        .equals("service_rows.2.state", "Running")
        .satisfies("service_rows.2.detail", |detail: String| {
            detail.ends_with("connection") || detail.ends_with("connections")
        })
        .missing("service_rows.3.href")
        .equals("service_rows.7.detail", "Optional Service, after Storage")
        .missing("service_rows.7.href");

    Ok(())
}
