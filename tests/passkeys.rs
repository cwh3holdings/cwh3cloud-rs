use app::models::{Passkey, User};
use laravel::testing::prelude::*;
use webauthn_authenticator_rs::WebauthnAuthenticator;
use webauthn_authenticator_rs::softpasskey::SoftPasskey;
use webauthn_rs::prelude::{CreationChallengeResponse, PublicKeyCredential, RequestChallengeResponse, Url, Uuid};

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";
const ORIGIN: &str = "https://console.example.com";

fn console() -> Application {
    app::testing::configure().with_envs([("APP_URL", ORIGIN)]).create()
}

fn confirmed() -> serde_json::Value {
    json!({ "auth": { "password_confirmed_at": laravel::now().timestamp().as_second() } })
}

fn origin() -> Url {
    Url::parse(ORIGIN).unwrap()
}

/// Answers a challenge with the soft authenticator. It can't offer its passkeys on its own, as a
/// phone or password manager does, so the test names the passkey and adds the user handle the
/// way a real authenticator would.
fn answer(device: &mut SoftPasskey, options: serde_json::Value, passkey: &Passkey, handle: Option<Uuid>) -> String {
    let mut options = options;
    let allowed = &mut options["publicKey"]["allowCredentials"];
    if allowed.as_array().is_none_or(Vec::is_empty) {
        *allowed = json!([{ "type": "public-key", "id": base64url(passkey.credential.cred_id()) }]);
    }
    let options: RequestChallengeResponse = serde_json::from_value(options).unwrap();
    let mut credential: PublicKeyCredential = device.do_authentication(origin(), options).unwrap();
    credential.response.user_handle = handle.map(|handle| handle.as_bytes().to_vec());

    serde_json::to_string(&credential).unwrap()
}

fn base64url(bytes: &[u8]) -> String {
    const LETTERS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut text = String::new();
    for chunk in bytes.chunks(3) {
        let word = chunk
            .iter()
            .enumerate()
            .fold(0u32, |word, (i, byte)| word | u32::from(*byte) << (16 - 8 * i));
        for i in 0..=chunk.len() {
            text.push(char::from(LETTERS[(word >> (18 - 6 * i) & 63) as usize]));
        }
    }
    text
}

async fn register(app: &Application, user: &User, device: &mut SoftPasskey) -> laravel::Result<Passkey> {
    let options = app
        .post("/settings/passkeys/options")
        .acting_as(user)
        .with_session(confirmed())
        .await;
    options.assert_ok();
    let parsed: CreationChallengeResponse = serde_json::from_value(options.json()).unwrap();
    let credential = device.do_registration(origin(), parsed).unwrap();

    app.post("/settings/passkeys")
        .acting_as(user)
        .with_cookies_from(&options)
        .form([
            ("name", "Laptop"),
            ("credential", serde_json::to_string(&credential).unwrap().as_str()),
        ])
        .await
        .assert_redirect_to("/settings/security")
        .assert_session_has("status", "Added the passkey “Laptop”.");

    Ok(Passkey::query()
        .filter(Passkey::user_id.eq(user.id))
        .first()
        .await?
        .expect("the passkey was saved"))
}

#[laravel::test(app = console)]
async fn a_user_adds_a_passkey(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let mut device = SoftPasskey::new(true);

    let passkey = register(&app, &user, &mut device).await?;

    assert_eq!(passkey.name, "Laptop");
    assert!(passkey.last_used_at.is_none());
    let user = User::find(user.id).await?.unwrap();
    assert!(user.passkey_handle.is_some());

    app.get("/settings/security")
        .acting_as(&user)
        .with_session(confirmed())
        .await
        .assert_inertia()
        .component("settings/Security")
        .equals("passkeysAvailable", true)
        .equals("passkeys.0.name", "Laptop");

    Ok(())
}

#[laravel::test(app = console)]
async fn adding_a_passkey_needs_the_password_confirmed(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;

    app.post("/settings/passkeys/options")
        .from("/settings/security")
        .acting_as(&user)
        .await
        .assert_redirect_to("/settings/security");

    Ok(())
}

#[laravel::test(app = console)]
async fn a_made_up_passkey_is_not_saved(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let options = app
        .post("/settings/passkeys/options")
        .acting_as(&user)
        .with_session(confirmed())
        .await;

    app.post("/settings/passkeys")
        .acting_as(&user)
        .with_cookies_from(&options)
        .from("/settings/security")
        .form([("name", "Laptop"), ("credential", "{\"id\":\"nothing\"}")])
        .await
        .assert_redirect_back_with_errors(&["credential"]);

    assert_eq!(Passkey::query().count().await?, 0);

    Ok(())
}

#[laravel::test(app = console)]
async fn a_passkey_signs_in_without_the_password_or_code(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let mut device = SoftPasskey::new(true);
    let passkey = register(&app, &user, &mut device).await?;
    let handle = Uuid::parse_str(User::find(user.id).await?.unwrap().passkey_handle.as_deref().unwrap()).unwrap();

    let options = app.post("/passkeys/login/options").await;
    options.assert_ok();
    let credential = answer(&mut device, options.json(), &passkey, Some(handle));

    app.post("/passkeys/login")
        .with_cookies_from(&options)
        .form([("credential", credential.as_str())])
        .await
        .assert_redirect_to("/")
        .assert_authenticated_as(&user);

    let passkey = Passkey::find(passkey.id).await?.unwrap();
    assert!(passkey.last_used_at.is_some());

    Ok(())
}

#[laravel::test(app = console)]
async fn a_passkey_with_another_users_handle_is_refused(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let mut device = SoftPasskey::new(true);
    let passkey = register(&app, &user, &mut device).await?;

    let options = app.post("/passkeys/login/options").await;
    let credential = answer(&mut device, options.json(), &passkey, Some(Uuid::new_v4()));

    app.post("/passkeys/login")
        .with_cookies_from(&options)
        .from("/login")
        .form([("credential", credential.as_str())])
        .await
        .assert_redirect_back_with_errors(&["credential"])
        .assert_guest();

    Ok(())
}

#[laravel::test(app = console)]
async fn an_answer_is_used_once(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let mut device = SoftPasskey::new(true);
    let passkey = register(&app, &user, &mut device).await?;
    let handle = Uuid::parse_str(User::find(user.id).await?.unwrap().passkey_handle.as_deref().unwrap()).unwrap();

    let options = app.post("/passkeys/login/options").await;
    let credential = answer(&mut device, options.json(), &passkey, Some(handle));
    let first = app
        .post("/passkeys/login")
        .with_cookies_from(&options)
        .form([("credential", credential.as_str())])
        .await;
    first.assert_authenticated_as(&user);

    app.post("/passkeys/login")
        .with_cookies_from(&options)
        .from("/login")
        .form([("credential", credential.as_str())])
        .await
        .assert_redirect_back_with_errors(&["credential"])
        .assert_guest();

    Ok(())
}

#[laravel::test(app = console)]
async fn a_passkey_confirms_the_password(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let mut device = SoftPasskey::new(true);
    let passkey = register(&app, &user, &mut device).await?;

    app.get("/settings/security")
        .acting_as(&user)
        .await
        .assert_inertia()
        .component("auth/ConfirmPassword")
        .equals("hasPasskey", true);

    let options = app.post("/passkeys/confirm/options").acting_as(&user).await;
    options.assert_ok();
    let credential = answer(&mut device, options.json(), &passkey, None);

    let confirmed = app
        .post("/passkeys/confirm")
        .acting_as(&user)
        .with_cookies_from(&options)
        .form([("credential", credential.as_str())])
        .await;
    confirmed.assert_redirect();

    app.get("/settings/security")
        .acting_as(&user)
        .with_cookies_from(&confirmed)
        .await
        .assert_ok();

    Ok(())
}

#[laravel::test(app = console)]
async fn someone_elses_passkey_cannot_be_removed(app: Application) -> laravel::Result<()> {
    let owner = User::factory().with_two_factor(SECRET).create().await?;
    let other = User::factory().with_two_factor(SECRET).create().await?;
    let mut device = SoftPasskey::new(true);
    let passkey = register(&app, &owner, &mut device).await?;

    app.delete(format!("/settings/passkeys/{}", passkey.id))
        .acting_as(&other)
        .with_session(confirmed())
        .await
        .assert_not_found();

    app.delete(format!("/settings/passkeys/{}", passkey.id))
        .acting_as(&owner)
        .with_session(confirmed())
        .await
        .assert_redirect_to("/settings/security")
        .assert_session_has("status", "Removed the passkey “Laptop”.");

    assert!(Passkey::find(passkey.id).await?.is_none());

    Ok(())
}

#[laravel::test(app = console)]
async fn password_managers_find_the_passkey_settings(app: Application) {
    app.get("/.well-known/passkey-endpoints").await.assert_ok().assert_json(
        json!({ "enroll": format!("{ORIGIN}/settings/security"), "manage": format!("{ORIGIN}/settings/security") }),
    );
}

fn plain_http_console() -> Application {
    app::testing::configure()
        .with_envs([("APP_URL", "http://console.example.com")])
        .create()
}

#[laravel::test(app = plain_http_console)]
async fn the_login_page_hides_passkeys_without_an_https_address(app: Application) {
    app.get("/login")
        .await
        .assert_inertia()
        .component("auth/Login")
        .equals("passkeysAvailable", false);
}
