use laravel::auth::Auth;
use laravel::inertia::{self, props};
use laravel::model::update;
use laravel::prelude::*;
use laravel::rate_limit::{self, Limit};
use laravel::validation::invalid;

use super::{PENDING_REMEMBER, PENDING_USER_ID, session as login};
use crate::http::handlers::dashboard;
use crate::http::middleware::PASSWORD_CONFIRMED_AT;
use crate::models::User;
use crate::support::two_factor;

#[laravel::input]
#[validate(anyone)]
pub struct Challenge {
    code: Option<String>,
    recovery_code: Option<String>,
}

pub async fn create(session: Session) -> laravel::Result<Response> {
    if !session.has(PENDING_USER_ID) {
        return Ok(redirect!(login::create).into_response());
    }

    Ok(inertia::render("auth/TwoFactorChallenge", props! {}).into_response())
}

pub async fn store(
    auth: Auth<User>,
    session: Session,
    Valid(challenge): Valid<Challenge>,
) -> laravel::Result<Redirect> {
    let Some(mut user) = pending_user(&session).await? else {
        return Ok(redirect!(login::create));
    };

    let limit = Limit::per_minute(5);
    let key = format!("two-factor:{}", user.id);

    rate_limit::check(&key, limit).await??;

    let code = challenge.code.as_deref().map(str::trim).unwrap_or_default();
    let recovery_code = challenge.recovery_code.as_deref().map(str::trim).unwrap_or_default();

    if !code.is_empty() {
        let secret = user
            .two_factor_secret
            .as_ref()
            .map(|secret| secret.to_string())
            .unwrap_or_default();

        if !two_factor::verify(&secret, code) {
            rate_limit::hit(&key, limit).await?;

            invalid!(code => "That code isn't right. Check your authenticator app and try again.");
        }
    } else if !recovery_code.is_empty() {
        let mut codes = user.recovery_codes();

        let Some(position) = codes.iter().position(|unused| unused == recovery_code) else {
            rate_limit::hit(&key, limit).await?;

            invalid!(recovery_code => "That recovery code isn't right, or it has been used.");
        };

        codes.remove(position);

        update!(user {
            two_factor_recovery_codes: serde_json::to_string(&codes)?
        })
        .await?;
    } else {
        invalid!(code => "Enter the code from your authenticator app.");
    }

    rate_limit::clear(&key).await?;

    let remember: bool = session.pull(PENDING_REMEMBER).unwrap_or(false);
    session.forget(PENDING_USER_ID);

    auth.login(&user).remember(remember).await?;
    // The password was just entered, so pages behind a password check open without asking again.
    session.put(PASSWORD_CONFIRMED_AT, laravel::now().timestamp().as_second());

    Ok(Redirect::intended(dashboard::show, ()))
}

async fn pending_user(session: &Session) -> laravel::Result<Option<User>> {
    let Some(id) = session.get::<u64>(PENDING_USER_ID) else {
        return Ok(None);
    };

    User::find(id).await
}
