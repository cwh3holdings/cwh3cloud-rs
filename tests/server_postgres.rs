use app::models::{Site, User};
use laravel::model::create;
use laravel::testing::prelude::*;

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";

#[laravel::test]
async fn the_postgres_page_lists_every_database(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    create!(Site {
        name: "demo",
        repository: "example/demo",
        domain: "demo.example.com",
        port: 8101
    })
    .await?;

    // The test database stands in for the Shared Server's Postgres.
    app.get("/server/postgres")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("server/Postgres")
        .has("status.version")
        .has("status.databases.0.name")
        .equals("site_names.0", "demo");

    Ok(())
}
