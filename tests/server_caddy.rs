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
        .equals("domains.1.certificate", json!(null));

    Ok(())
}
