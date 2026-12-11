use laravel::auth::Authenticated;
use laravel::http::{Next, middleware};
use laravel::prelude::*;

use crate::http::handlers::settings::security;
use crate::models::User;

/// Sends a signed-in user who hasn't set up two-factor sign-in to the page that sets it up...
#[middleware]
pub async fn require_two_factor(user: Authenticated<User>, request: Request, next: Next) -> laravel::Result<Response> {
    if !user.has_two_factor() {
        return Ok(redirect!(security::show).into_response());
    }

    Ok(next.run(request).await)
}
