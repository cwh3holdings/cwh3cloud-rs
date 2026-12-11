use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::validation::invalid;

use super::security;
use crate::models::User;
use crate::support::two_factor;

#[laravel::input]
#[validate(authenticated)]
pub struct ConfirmTwoFactor {
    #[validate(required)]
    code: String,
}

/// Starts setting up two-factor sign-in with a new secret, which counts only once confirmed...
pub async fn store(Authenticated(mut user): Authenticated<User>) -> laravel::Result<Redirect> {
    if !user.has_two_factor() {
        update!(user {
            two_factor_secret: two_factor::generate_secret(),
            two_factor_recovery_codes: None::<String>,
            two_factor_confirmed_at: None::<Timestamp>,
        })
        .await?;
    }

    Ok(redirect!(security::show))
}

pub async fn update(
    Authenticated(mut user): Authenticated<User>,
    Valid(form): Valid<ConfirmTwoFactor>,
) -> laravel::Result<Redirect> {
    let Some(secret) = user.two_factor_secret.as_ref().map(|secret| secret.to_string()) else {
        return Ok(redirect!(security::show));
    };

    if !two_factor::verify(&secret, &form.code) {
        invalid!(code => "That code isn't right. Check your authenticator app and try again.");
    }

    let codes = two_factor::generate_recovery_codes();

    update!(user {
        two_factor_recovery_codes: serde_json::to_string(&codes)?,
        two_factor_confirmed_at: laravel::now(),
    })
    .await?;

    inertia::flash("recoveryCodes", codes)?;

    Ok(redirect!(security::show))
}

pub async fn destroy(Authenticated(mut user): Authenticated<User>) -> laravel::Result<Redirect> {
    update!(user {
        two_factor_secret: None::<String>,
        two_factor_recovery_codes: None::<String>,
        two_factor_confirmed_at: None::<Timestamp>,
    })
    .await?;

    Ok(redirect!(security::show))
}
