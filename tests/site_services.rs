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
