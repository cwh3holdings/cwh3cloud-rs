use laravel::auth::Auth;
use laravel::hash::Password;
use laravel::inertia::{self, Inertia, Page, props};
use laravel::prelude::*;
use laravel::rate_limit::{self, Limit};
use laravel::validation::{ValidRequest, invalid};

use super::{PENDING_REMEMBER, PENDING_USER_ID, two_factor_challenge};
use crate::http::handlers::dashboard;
use crate::http::middleware::PASSWORD_CONFIRMED_AT;
use crate::models::User;
use crate::support::passkeys;

#[laravel::input]
#[validate(anyone)]
pub struct Login {
    #[transform(lowercase)]
    #[validate(required, email)]
    email: String,
    #[validate(required)]
    password: Password,
    #[serde(default)]
    remember: bool,
}

#[laravel::auth::page(login)]
pub async fn create() -> Page {
    inertia::render(
        "auth/Login",
        props! { passkeysAvailable => passkeys::webauthn().is_some() },
    )
}

pub async fn store(auth: Auth<User>, session: Session, login: ValidRequest<Login>) -> laravel::Result<Redirect> {
    let limit = Limit::per_minute(5);
    let key = format!("login:{}|{}", login.email, login.request().ip());

    rate_limit::check(&key, limit).await??;

    let Some(user) = auth.validate(&login.email, &login.password).await? else {
        rate_limit::hit(&key, limit).await?;

        invalid!(email => "These credentials do not match our records.");
    };

    rate_limit::clear(&key).await?;

    if user.has_two_factor() {
        session.regenerate()?;
        session.put(PENDING_USER_ID, user.id);
        session.put(PENDING_REMEMBER, login.remember);

        return Ok(redirect!(two_factor_challenge::create));
    }

    auth.login(&user).remember(login.remember).await?;
    // The password was just entered, so pages behind a password check open without asking again.
    session.put(PASSWORD_CONFIRMED_AT, laravel::now().timestamp().as_second());

    Ok(Redirect::intended(dashboard::show, ()))
}

pub async fn destroy(auth: Auth<User>, inertia: Inertia) -> laravel::Result<Redirect> {
    auth.logout().await?;

    inertia.clear_history();

    Ok(redirect!(create))
}
