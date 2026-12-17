use laravel::inertia::{self, Page, props};
use laravel::prelude::*;

use crate::models::{Passkey, User};
use crate::support::{passkeys, two_factor};

pub async fn show(user: Authenticated<User>) -> laravel::Result<Page> {
    let pending_secret = match (&user.two_factor_secret, user.two_factor_confirmed_at) {
        (Some(secret), None) => Some(secret.to_string()),
        _ => None,
    };

    let qr_code = pending_secret
        .as_deref()
        .and_then(|secret| two_factor::setup_url(secret, &user.email))
        .and_then(|url| two_factor::qr_code_svg(&url));

    let passkeys = Passkey::query()
        .filter(Passkey::user_id.eq(user.id))
        .order_by(Passkey::id.desc())
        .get()
        .await?;

    Ok(inertia::render(
        "settings/Security",
        props! {
            twoFactorEnabled => user.has_two_factor(),
            setupSecret => pending_secret,
            setupQrCode => qr_code,
            recoveryCodesLeft => user.recovery_codes().len(),
            passkeys => passkeys,
            passkeysAvailable => passkeys::webauthn().is_some(),
        },
    ))
}
