use app::models::User;
use laravel::testing::prelude::*;
use totp_rs::{Builder, Secret};

fn code_for(secret: &str) -> String {
    Builder::new()
        .with_secret(Secret::try_from_base32(secret).unwrap())
        .build()
        .unwrap()
        .generate_current()
        .to_string()
}

fn confirmed_password() -> serde_json::Value {
    json!({ "auth": { "password_confirmed_at": laravel::now().timestamp().as_second() } })
}

#[laravel::test]
async fn the_security_page_asks_for_the_password_first(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.get("/settings/security")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_session_has("url.intended", "http://localhost/settings/security")
        .assert_inertia()
        .component("auth/ConfirmPassword")
        .url("/settings/security");

    Ok(())
}

#[laravel::test]
async fn a_form_sent_after_the_confirmation_ran_out_goes_back_to_its_page(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.post("/settings/two-factor")
        .from("/settings/security")
        .acting_as(&user)
        .await
        .assert_redirect_to("/settings/security");
    assert!(!User::find(user.id).await?.unwrap().has_two_factor());

    Ok(())
}

#[laravel::test]
async fn confirming_the_password_opens_the_page(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.post("/confirm-password")
        .acting_as(&user)
        .with_session(json!({ "url": { "intended": "http://localhost/settings/security" } }))
        .form([("password", "password")])
        .await
        .assert_redirect_to("http://localhost/settings/security")
        .assert_session_present("auth.password_confirmed_at");

    Ok(())
}

#[laravel::test]
async fn a_wrong_password_is_not_confirmed(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.post("/confirm-password")
        .from("/settings/security")
        .acting_as(&user)
        .form([("password", "wrong")])
        .await
        .assert_redirect_back_with_errors(&["password"])
        .assert_session_missing("auth.password_confirmed_at");

    Ok(())
}

#[laravel::test]
async fn setting_up_two_factor_shows_a_qr_code(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.post("/settings/two-factor")
        .acting_as(&user)
        .with_session(confirmed_password())
        .await
        .assert_redirect_to("/settings/security");

    let user = User::find_or_fail(user.id).await?;
    assert!(user.two_factor_secret.is_some());
    assert!(!user.has_two_factor());

    app.get("/settings/security")
        .acting_as(&user)
        .with_session(confirmed_password())
        .await
        .assert_ok()
        .assert_inertia()
        .component("settings/Security")
        .equals("twoFactorEnabled", false)
        .has("setupSecret")
        .has("setupQrCode");

    Ok(())
}

#[laravel::test]
async fn a_correct_code_turns_two_factor_on(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.post("/settings/two-factor")
        .acting_as(&user)
        .with_session(confirmed_password())
        .await;

    let user = User::find_or_fail(user.id).await?;
    let secret = user.two_factor_secret.as_ref().unwrap().to_string();

    app.put("/settings/two-factor")
        .acting_as(&user)
        .with_session(confirmed_password())
        .form([("code", code_for(&secret).as_str())])
        .await
        .assert_redirect_to("/settings/security");

    let user = User::find_or_fail(user.id).await?;
    assert!(user.has_two_factor());
    assert_eq!(user.recovery_codes().len(), 8);

    Ok(())
}

#[laravel::test]
async fn a_wrong_code_leaves_two_factor_off(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.post("/settings/two-factor")
        .acting_as(&user)
        .with_session(confirmed_password())
        .await;

    let user = User::find_or_fail(user.id).await?;

    app.put("/settings/two-factor")
        .from("/settings/security")
        .acting_as(&user)
        .with_session(confirmed_password())
        .form([("code", "000000")])
        .await
        .assert_redirect_back_with_errors(&["code"]);

    assert!(!User::find_or_fail(user.id).await?.has_two_factor());

    Ok(())
}
