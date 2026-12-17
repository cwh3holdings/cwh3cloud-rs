//! Passkey (WebAuthn) sign-in. The relying party is the Console's own domain, from `APP_URL`, so
//! a passkey made for one Console never works on another.

use laravel::model::update;
use webauthn_rs::prelude::{Url, Uuid, Webauthn, WebauthnBuilder};

use crate::models::User;
use crate::support::aws::hex;

/// The challenge a browser is answering is kept in the session under this key until it answers.
pub const REGISTRATION_STATE: &str = "passkeys.registration";
pub const LOGIN_STATE: &str = "passkeys.login";
pub const CONFIRM_STATE: &str = "passkeys.confirm";

/// The WebAuthn verifier for this Console, or `None` when `APP_URL` has no usable https (or local
/// http) address.
pub fn webauthn() -> Option<Webauthn> {
    let origin = Url::parse(laravel::config().app.url.trim_end_matches('/')).ok()?;
    let id = origin.host_str()?.to_ascii_lowercase();
    // Browsers only offer passkeys to https pages, apart from a Console on this computer.
    if origin.scheme() != "https" && !(origin.scheme() == "http" && id == "localhost") {
        return None;
    }
    WebauthnBuilder::new(&id, &origin)
        .ok()?
        .rp_name(&laravel::config().app.name)
        .build()
        .ok()
}

/// The credential id as it is stored in the `passkeys` table.
pub fn credential_key(id: &[u8]) -> String {
    hex(id)
}

/// The user's passkey handle, made and saved the first time it is needed.
pub async fn handle_for(user: &mut User) -> laravel::Result<Uuid> {
    if let Some(handle) = user
        .passkey_handle
        .as_deref()
        .and_then(|handle| Uuid::parse_str(handle).ok())
    {
        return Ok(handle);
    }
    let handle = Uuid::new_v4();
    update!(user {
        passkey_handle: Some(handle.to_string())
    })
    .await?;

    Ok(handle)
}
