//! Passkeys: adding and removing them in the security settings, signing in with one, and using
//! one in place of the password where the Console asks for it again.
//!
//! Each ceremony has two steps. The browser first asks for options, which carry a one-time
//! challenge the session keeps; then it sends what the passkey signed, as JSON in `credential`.

use laravel::auth::Auth;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::rate_limit::{self, Limit};
use laravel::time::Timestamp;
use laravel::validation::{ValidRequest, invalid};
use serde::Serialize;
use webauthn_rs::prelude::{
    DiscoverableAuthentication, PasskeyAuthentication, PasskeyRegistration, PublicKeyCredential,
    RegisterPublicKeyCredential,
};

use crate::http::handlers::dashboard;
use crate::http::handlers::settings::security;
use crate::http::middleware::PASSWORD_CONFIRMED_AT;
use crate::models::{Passkey, User};
use crate::support::passkeys::{self, CONFIRM_STATE, LOGIN_STATE, REGISTRATION_STATE, credential_key};

/// Shown when the Console's `APP_URL` can't serve as the passkeys' domain.
const NOT_SET_UP: &str = "Passkeys need the Console's APP_URL to be its https address.";
/// Shown for any passkey that doesn't check out, without saying why, so a guess learns nothing.
const NOT_ACCEPTED: &str = "That passkey wasn't accepted. Try again, or use your password.";

#[laravel::input]
#[validate(authenticated)]
pub struct AddPasskey {
    #[validate(required, max_length(100))]
    name: String,
    #[validate(required, max_length(20000))]
    credential: String,
}

#[laravel::input]
#[validate(anyone)]
pub struct UsePasskey {
    #[validate(required, max_length(20000))]
    credential: String,
}

#[derive(serde::Deserialize)]
pub struct PasskeyParams {
    passkey: u64,
}

fn json(value: &impl Serialize) -> laravel::Result<Response> {
    Ok(serde_json::to_string(value)?.with_header("content-type", "application/json"))
}

fn unavailable() -> laravel::Error {
    laravel::abort(503)
}

/// The options the browser needs to make a new passkey. Passkeys the user already has on the
/// same device are excluded, so the device says so instead of making a second one.
pub async fn registration_options(
    Authenticated(mut user): Authenticated<User>,
    session: Session,
) -> laravel::Result<Response> {
    let Some(webauthn) = passkeys::webauthn() else {
        return Err(unavailable());
    };
    let handle = passkeys::handle_for(&mut user).await?;
    let existing = Passkey::query().filter(Passkey::user_id.eq(user.id)).get().await?;
    let exclude = existing
        .iter()
        .map(|passkey| passkey.credential.cred_id().clone())
        .collect();

    let (options, state) = webauthn
        .start_passkey_registration(handle, &user.email, &user.name, Some(exclude))
        .map_err(|_| unavailable())?;
    session.put(REGISTRATION_STATE, serde_json::to_string(&state)?);

    json(&options)
}

/// Saves the passkey the browser just made.
pub async fn store(
    Authenticated(user): Authenticated<User>,
    session: Session,
    Valid(form): Valid<AddPasskey>,
) -> laravel::Result<Redirect> {
    let Some(webauthn) = passkeys::webauthn() else {
        invalid!(credential => NOT_SET_UP);
    };
    let state: Option<String> = session.pull(REGISTRATION_STATE);
    let state = state.and_then(|state| serde_json::from_str::<PasskeyRegistration>(&state).ok());
    let credential = serde_json::from_str::<RegisterPublicKeyCredential>(&form.credential).ok();
    let (Some(state), Some(credential)) = (state, credential) else {
        invalid!(credential => "The passkey wasn't saved. Try adding it again.");
    };
    let Ok(passkey) = webauthn.finish_passkey_registration(&credential, &state) else {
        invalid!(credential => "The passkey wasn't saved. Try adding it again.");
    };
    let key = credential_key(passkey.cred_id());
    if Passkey::query()
        .filter(Passkey::credential_id.eq(key.clone()))
        .first()
        .await?
        .is_some()
    {
        invalid!(credential => "That passkey is already added.");
    }

    create!(Passkey {
        user_id: user.id,
        name: form.name.trim(),
        credential_id: key,
        credential: laravel::db::Json(passkey),
    })
    .await?;
    session.flash("status", format!("Added the passkey “{}”.", form.name.trim()));

    Ok(redirect!(security::show))
}

/// Removes one of the user's passkeys. It stops working at once.
pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    session: Session,
    Params(params): Params<PasskeyParams>,
) -> laravel::Result<Redirect> {
    let found = Passkey::query()
        .filter(Passkey::user_id.eq(user.id))
        .filter(Passkey::id.eq(params.passkey))
        .first()
        .await?;
    let Some(found) = found else {
        return Err(laravel::abort(404));
    };
    let name = found.name.clone();
    found.delete().await?;
    session.flash("status", format!("Removed the passkey “{name}”."));

    Ok(redirect!(security::show))
}

/// The options for signing in. Any passkey made for this Console may answer, so the person
/// doesn't type their email first.
pub async fn login_options(session: Session) -> laravel::Result<Response> {
    let Some(webauthn) = passkeys::webauthn() else {
        return Err(unavailable());
    };
    let (options, state) = webauthn
        .start_discoverable_authentication()
        .map_err(|_| unavailable())?;
    session.put(LOGIN_STATE, serde_json::to_string(&state)?);

    json(&options)
}

/// Signs in with a passkey. A passkey already proves two things (the device, and the face,
/// fingerprint or PIN that unlocks it), so it stands in for both the password and the
/// two-factor code, and the sign-in is remembered.
pub async fn login(auth: Auth<User>, session: Session, input: ValidRequest<UsePasskey>) -> laravel::Result<Redirect> {
    let Some(webauthn) = passkeys::webauthn() else {
        invalid!(credential => NOT_SET_UP);
    };
    let limit = Limit::per_minute(10);
    let key = format!("passkeys:{}", input.request().ip());
    rate_limit::check(&key, limit).await??;

    let state: Option<String> = session.pull(LOGIN_STATE);
    let state = state.and_then(|state| serde_json::from_str::<DiscoverableAuthentication>(&state).ok());
    let credential = serde_json::from_str::<PublicKeyCredential>(&input.credential).ok();
    let (Some(state), Some(credential)) = (state, credential) else {
        rate_limit::hit(&key, limit).await?;
        invalid!(credential => NOT_ACCEPTED);
    };

    let Some((mut passkey, user)) = verify_discoverable(&webauthn, &credential, state).await? else {
        rate_limit::hit(&key, limit).await?;
        invalid!(credential => NOT_ACCEPTED);
    };
    rate_limit::clear(&key).await?;
    mark_used(&mut passkey).await?;

    session.regenerate()?;
    auth.login(&user).remember(true).await?;
    // A passkey sign-in is as fresh as a typed password, so password checks don't ask again.
    session.put(PASSWORD_CONFIRMED_AT, laravel::now().timestamp().as_second());

    Ok(Redirect::intended(dashboard::show, ()))
}

/// The options for confirming it's still the signed-in user, limited to their own passkeys.
pub async fn confirm_options(Authenticated(user): Authenticated<User>, session: Session) -> laravel::Result<Response> {
    let Some(webauthn) = passkeys::webauthn() else {
        return Err(unavailable());
    };
    let existing = Passkey::query().filter(Passkey::user_id.eq(user.id)).get().await?;
    if existing.is_empty() {
        return Err(laravel::abort(404));
    }
    let credentials: Vec<_> = existing.iter().map(|passkey| (*passkey.credential).clone()).collect();
    let (options, state) = webauthn
        .start_passkey_authentication(&credentials)
        .map_err(|_| unavailable())?;
    session.put(CONFIRM_STATE, serde_json::to_string(&state)?);

    json(&options)
}

/// Confirms with a passkey where the Console would otherwise ask for the password again.
pub async fn confirm(
    Authenticated(user): Authenticated<User>,
    session: Session,
    Valid(form): Valid<UsePasskey>,
) -> laravel::Result<Redirect> {
    let Some(webauthn) = passkeys::webauthn() else {
        invalid!(credential => NOT_SET_UP);
    };
    let state: Option<String> = session.pull(CONFIRM_STATE);
    let state = state.and_then(|state| serde_json::from_str::<PasskeyAuthentication>(&state).ok());
    let credential = serde_json::from_str::<PublicKeyCredential>(&form.credential).ok();
    let (Some(state), Some(credential)) = (state, credential) else {
        invalid!(credential => NOT_ACCEPTED);
    };
    let Ok(result) = webauthn.finish_passkey_authentication(&credential, &state) else {
        invalid!(credential => NOT_ACCEPTED);
    };
    let found = Passkey::query()
        .filter(Passkey::user_id.eq(user.id))
        .filter(Passkey::credential_id.eq(credential_key(result.cred_id())))
        .first()
        .await?;
    let Some(mut passkey) = found else {
        invalid!(credential => NOT_ACCEPTED);
    };
    passkey.credential.update_credential(&result);
    mark_used(&mut passkey).await?;

    session.put(PASSWORD_CONFIRMED_AT, laravel::now().timestamp().as_second());

    Ok(Redirect::intended(dashboard::show, ()))
}

/// Where password managers look for the page that adds and manages passkeys.
pub async fn well_known() -> laravel::Result<Response> {
    let page = laravel::url::route(security::show, ())?;
    json(&serde_json::json!({ "enroll": page, "manage": page }))
}

/// The saved passkey and its user, when the credential is a valid sign-in by one of them.
async fn verify_discoverable(
    webauthn: &webauthn_rs::Webauthn,
    credential: &PublicKeyCredential,
    state: DiscoverableAuthentication,
) -> laravel::Result<Option<(Passkey, User)>> {
    let Ok((handle, credential_id)) = webauthn.identify_discoverable_authentication(credential) else {
        return Ok(None);
    };
    let Some(mut passkey) = Passkey::query()
        .filter(Passkey::credential_id.eq(credential_key(credential_id)))
        .first()
        .await?
    else {
        return Ok(None);
    };
    let Some(user) = User::find(passkey.user_id).await? else {
        return Ok(None);
    };
    if user.passkey_handle.as_deref() != Some(handle.to_string().as_str()) {
        return Ok(None);
    }
    let Ok(result) = webauthn.finish_discoverable_authentication_v2(credential, state, &*passkey.credential) else {
        return Ok(None);
    };
    passkey.credential.update_credential(&result);

    Ok(Some((passkey, user)))
}

/// Saves the passkey's new signature counter and when it was used.
async fn mark_used(passkey: &mut Passkey) -> laravel::Result<()> {
    let credential = passkey.credential.clone();
    update!(passkey {
        credential: credential,
        last_used_at: Some(Timestamp::now())
    })
    .await?;

    Ok(())
}
