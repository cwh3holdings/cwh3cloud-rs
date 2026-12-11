use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;

use super::security;
use crate::models::User;
use crate::support::two_factor;

/// Replaces every recovery code, so ones written down earlier stop working...
pub async fn store(Authenticated(mut user): Authenticated<User>) -> laravel::Result<Redirect> {
    if !user.has_two_factor() {
        return Ok(redirect!(security::show));
    }

    let codes = two_factor::generate_recovery_codes();

    update!(user {
        two_factor_recovery_codes: serde_json::to_string(&codes)?
    })
    .await?;

    inertia::flash("recoveryCodes", codes)?;

    Ok(redirect!(security::show))
}
