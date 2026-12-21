use app::models::User;
use laravel::testing::prelude::*;

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";

#[laravel::test]
async fn the_cpu_page_offers_ranges_and_falls_back_to_a_day(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;

    // The test machine has no CPU history, so every slice is empty.
    app.get("/server/cpu?range=7d")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("server/Cpu")
        .equals("range", "7d")
        .has("cpus")
        .has("recording.state")
        .has("slices.359");

    app.get("/server/cpu?range=1y")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("range", "24h");

    Ok(())
}
