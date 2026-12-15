use app::models::User;
use laravel::hash;
use laravel::testing::prelude::*;
use serde_json::json;

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";

fn confirmed_password() -> serde_json::Value {
    json!({ "auth": { "password_confirmed_at": laravel::now().timestamp().as_second() } })
}

#[laravel::test]
async fn settings_opens_on_the_profile_page(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;

    app.get("/settings")
        .acting_as(&user)
        .await
        .assert_redirect_to("/settings/profile");

    app.get("/settings/profile")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_see(&user.email);

    Ok(())
}

#[laravel::test]
async fn the_profile_can_be_updated(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;

    app.put("/settings/profile")
        .acting_as(&user)
        .form([("name", "  Ada Lovelace "), ("email", "ADA@example.com")])
        .await
        .assert_redirect_to("/settings/profile")
        .assert_session_has("status", "Profile updated.");

    let user = User::find_or_fail(user.id).await?;
    assert_eq!(user.name, "Ada Lovelace");
    assert_eq!(user.email, "ada@example.com");

    Ok(())
}

#[laravel::test]
async fn the_email_must_not_belong_to_someone_else(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let other = User::factory().create().await?;

    app.put("/settings/profile")
        .from("/settings/profile")
        .acting_as(&user)
        .form([("name", user.name.as_str()), ("email", other.email.as_str())])
        .await
        .assert_redirect_back_with_errors(&["email"]);

    app.put("/settings/profile")
        .from("/settings/profile")
        .acting_as(&user)
        .form([("name", user.name.as_str()), ("email", user.email.as_str())])
        .await
        .assert_redirect_to("/settings/profile");

    Ok(())
}

#[laravel::test]
async fn the_password_can_be_changed(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.put("/settings/password")
        .acting_as(&user)
        .with_session(confirmed_password())
        .form([
            ("current_password", "password"),
            ("password", "a-new-long-password"),
            ("password_confirmation", "a-new-long-password"),
        ])
        .await
        .assert_redirect_to("/settings/security");

    let user = User::find_or_fail(user.id).await?;
    assert!(hash::check("a-new-long-password", &user.password).await);

    Ok(())
}

#[laravel::test]
async fn the_password_needs_the_current_one_and_a_match(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.put("/settings/password")
        .from("/settings/security")
        .acting_as(&user)
        .with_session(confirmed_password())
        .form([
            ("current_password", "wrong"),
            ("password", "a-new-long-password"),
            ("password_confirmation", "something-else"),
        ])
        .await
        .assert_redirect_back_with_errors(&["current_password", "password"]);

    let user = User::find_or_fail(user.id).await?;
    assert!(hash::check("password", &user.password).await);

    Ok(())
}

#[laravel::test]
async fn an_account_can_be_deleted_with_its_password(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let other = User::factory().with_two_factor(SECRET).create().await?;

    app.get("/settings/profile")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("only_account", false);

    app.delete("/settings/profile")
        .from("/settings/profile")
        .acting_as(&user)
        .form([("password", "wrong")])
        .await
        .assert_redirect_back_with_errors(&["password"]);
    assert!(User::find(user.id).await?.is_some());

    app.delete("/settings/profile")
        .acting_as(&user)
        .form([("password", "password")])
        .await
        .assert_redirect_to("/")
        .assert_guest();
    assert!(User::find(user.id).await?.is_none());
    assert!(User::find(other.id).await?.is_some());

    Ok(())
}

#[laravel::test]
async fn the_only_account_cant_be_deleted(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;

    app.get("/settings/profile")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("only_account", true);

    app.delete("/settings/profile")
        .from("/settings/profile")
        .acting_as(&user)
        .form([("password", "password")])
        .await
        .assert_redirect_back_with_errors(&["password"]);
    assert!(User::find(user.id).await?.is_some());

    Ok(())
}
