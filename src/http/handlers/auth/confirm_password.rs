use laravel::hash::Password;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;

use crate::http::handlers::dashboard;
use crate::http::middleware::PASSWORD_CONFIRMED_AT;

#[laravel::input]
#[validate(authenticated)]
pub struct ConfirmPassword {
    #[validate(required, current_password)]
    password: Password,
}

pub async fn show() -> Page {
    inertia::render("auth/ConfirmPassword", props! {})
}

pub async fn store(session: Session, Valid(_form): Valid<ConfirmPassword>) -> Redirect {
    session.put(PASSWORD_CONFIRMED_AT, laravel::now().timestamp().as_second());

    Redirect::intended(dashboard::show, ())
}
