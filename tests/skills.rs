use laravel::testing::prelude::*;

#[laravel::test]
async fn the_skills_page_is_public(app: Application) -> laravel::Result<()> {
    app.get("/skills")
        .await
        .assert_ok()
        .assert_see("cwh3-cloud-rust-site-setup")
        .assert_see("install.sh");

    Ok(())
}

#[laravel::test]
async fn a_skill_is_served_as_markdown(app: Application) -> laravel::Result<()> {
    app.get("/skills/cwh3-cloud-rust-site-setup/SKILL.md")
        .await
        .assert_ok()
        .assert_header("content-type", "text/markdown; charset=utf-8")
        .assert_header("x-robots-tag", "noindex")
        .assert_see("name: cwh3-cloud-rust-site-setup");

    app.get("/skills/something-else/SKILL.md").await.assert_not_found();

    Ok(())
}

#[laravel::test]
async fn the_install_script_fetches_each_skill(app: Application) -> laravel::Result<()> {
    app.get("/skills/install.sh")
        .await
        .assert_ok()
        .assert_header("content-type", "text/plain; charset=utf-8")
        .assert_see("set -eu")
        .assert_see("/skills/cwh3-cloud-rust-site-setup/SKILL.md")
        .assert_see(r#"mkdir -p "$dir/cwh3-cloud-rust-site-setup""#);

    Ok(())
}
