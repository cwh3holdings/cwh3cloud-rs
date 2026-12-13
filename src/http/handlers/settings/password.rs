use laravel::auth::Auth;
use laravel::hash::Password;
use laravel::prelude::*;

use super::security;
use crate::models::User;

#[laravel::input]
#[validate(authenticated)]
pub struct UpdatePassword {
    #[validate(required, current_password)]
    current_password: Password,
    #[validate(required, password, confirmed)]
    password: Password,
}

/// Sets a new password, which also signs the user out everywhere else.
pub async fn update(
    auth: Auth<User>,
    session: Session,
    Valid(form): Valid<UpdatePassword>,
) -> laravel::Result<Redirect> {
    auth.update_password(&form.password).await?;

    session.flash(
        "status",
        "Password updated. You've been signed out everywhere else.".to_owned(),
    );

    Ok(redirect!(security::show))
}
