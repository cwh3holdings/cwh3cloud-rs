use laravel::hash::Password;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;

use crate::http::handlers::dashboard;
use crate::http::middleware::PASSWORD_CONFIRMED_AT;
use crate::models::{Passkey, User};
use crate::support::passkeys;

#[laravel::input]
#[validate(authenticated)]
pub struct ConfirmPassword {
    #[validate(required, current_password)]
    password: Password,
}

/// The question itself, which a protected page shows in its own place until it is answered.
pub async fn page(user: &User) -> laravel::Result<Page> {
    let has_passkey = Passkey::query()
        .filter(Passkey::user_id.eq(user.id))
        .first()
        .await?
        .is_some();

    Ok(inertia::render(
        "auth/ConfirmPassword",
        props! { hasPasskey => has_passkey && passkeys::webauthn().is_some() },
    ))
}

pub async fn store(session: Session, Valid(_form): Valid<ConfirmPassword>) -> Redirect {
    session.put(PASSWORD_CONFIRMED_AT, laravel::now().timestamp().as_second());

    Redirect::intended(dashboard::show, ())
}
