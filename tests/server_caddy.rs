use app::models::{Site, User};
use laravel::model::create;
use laravel::process;
use laravel::testing::prelude::*;
use serde_json::json;

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";

#[laravel::test]
async fn the_caddy_page_lists_every_domain_and_where_it_goes(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    create!(Site {
        name: "demo",
        repository: "example/demo",
        domain: "demo.example.com",
        redirect_domains: laravel::db::Json(vec!["old.example.com".to_owned()]),
        port: 8101
    })
    .await?;
    // Caddy is stopped here, so no certificate is asked for.
    let _processes = process::fake()
        .with(
            "systemctl show caddy.service *",
            "LoadState=loaded\nActiveState=inactive\nActiveEnterTimestamp=\n",
        )
        .with("caddy version", "v2.8.4 h1:abc=\n");

    app.get("/server/caddy")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("server/Caddy")
        .equals("service.state", "inactive")
        .equals("version", "v2.8.4")
        .equals("domains.0.domain", "demo.example.com")
        .equals("domains.1.redirect_to", "demo.example.com")
        .equals("domains.1.certificate", json!(null))
        .equals("domains.0.waiting_for_dns", true);

    Ok(())
}

#[laravel::test]
async fn the_caddy_page_shows_why_a_certificate_could_not_be_had(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    create!(Site {
        name: "demo",
        repository: "example/demo",
        domain: "demo.example.com",
        port: 8101
    })
    .await?;
    let _processes = process::fake()
        .with(
            "systemctl show caddy.service *",
            "LoadState=loaded\nActiveState=inactive\nActiveEnterTimestamp=\n",
        )
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-caddy-log",
            concat!(
                r#"{"level":"error","ts":1797181202.0,"logger":"tls.obtain","msg":"could not get certificate from issuer","identifier":"demo.example.com","error":"HTTP 400 urn:ietf:params:acme:error:dns - DNS problem: NXDOMAIN looking up A for demo.example.com"}"#,
                "\n"
            ),
        );

    app.get("/server/caddy")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals(
            "domains.0.last_attempt.error",
            "DNS problem: NXDOMAIN looking up A for demo.example.com",
        );

    Ok(())
}

#[laravel::test]
async fn restarting_caddy_runs_the_whitelisted_script(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let processes = process::fake().with(
        "sudo -n /opt/cwh3/bin/cwh3-caddy-restart",
        process::result()
            .error_output("The Caddy config is invalid, so Caddy wasn't restarted.\n")
            .exit_code(65),
    );

    app.post("/server/caddy/restart")
        .acting_as(&user)
        .await
        .assert_redirect_to("/server/caddy")
        .assert_session_has(
            "status",
            "Caddy couldn't be restarted. Check `journalctl -u caddy` on the server.",
        );

    processes.assert_ran("sudo -n /opt/cwh3/bin/cwh3-caddy-restart");
    Ok(())
}

fn app_on_server() -> Application {
    app::testing::configure()
        .with_envs([("SHARED_SERVER_IP", "192.0.2.10")])
        .create()
}

#[laravel::test(app = app_on_server)]
async fn the_caddy_page_says_which_domains_wait_for_their_dns(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    // An address stands in for a Domain whose DNS points at the server, since tests can't rely
    // on real DNS records.
    create!(Site {
        name: "demo",
        repository: "example/demo",
        domain: "192.0.2.10",
        redirect_domains: laravel::db::Json(vec!["198.51.100.7".to_owned()]),
        port: 8101
    })
    .await?;
    let _processes = process::fake().with(
        "systemctl show caddy.service *",
        "LoadState=loaded\nActiveState=inactive\nActiveEnterTimestamp=\n",
    );

    app.get("/server/caddy")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("server/Caddy")
        .equals("domains.0.domain", "192.0.2.10")
        .equals("domains.0.waiting_for_dns", false)
        .equals("domains.1.domain", "198.51.100.7")
        .equals("domains.1.waiting_for_dns", true);

    Ok(())
}
