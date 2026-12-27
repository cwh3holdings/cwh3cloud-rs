use app::models::User;
use laravel::testing::prelude::*;

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";

#[laravel::test]
async fn the_memory_page_shows_the_servers_memory(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;

    // The test machine's own /proc/meminfo stands in for the Shared Server's.
    app.get("/server/memory")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("server/Memory")
        .has("overview.total")
        .has("services")
        .equals("range", "24h")
        .has("recording.state")
        .has("slices.359");

    Ok(())
}

#[laravel::test]
async fn guests_cant_see_the_memory_page(app: Application) -> laravel::Result<()> {
    app.get("/server/memory").await.assert_redirect_to("/login");

    Ok(())
}
