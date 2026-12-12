use app::models::{Site, User};
use laravel::testing::prelude::*;

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";

#[laravel::test]
async fn the_dashboard_lists_sites_and_the_shared_server(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    Site::factory().create().await?;
    Site::factory().create().await?;

    app.get("/")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Dashboard")
        .has_count("sites", 2)
        .has_count("site_names", 2)
        .equals("sites.0.response_ms", serde_json::Value::Null)
        .has("server.services")
        .has("server.restart_required");

    Ok(())
}

#[laravel::test]
async fn the_appearance_settings_page_opens(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;

    app.get("/settings/appearance")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("settings/Appearance");

    Ok(())
}
