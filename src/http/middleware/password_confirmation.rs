use laravel::auth::Authenticated;
use laravel::http::{Method, Next, middleware};
use laravel::prelude::*;

use crate::http::handlers::auth::confirm_password;
use crate::models::User;

pub const PASSWORD_CONFIRMED_AT: &str = "auth.password_confirmed_at";

const CONFIRMATION_LIFETIME_SECONDS: i64 = 3 * 60 * 60;

/// Asks for the password again before pages that show secrets, at most every 3 hours. The question
/// takes the page's place at its own address, so the Console's menus stay around it.
#[middleware]
pub async fn require_password_confirmation(
    user: Authenticated<User>,
    session: Session,
    request: Request,
    next: Next,
) -> laravel::Result<Response> {
    let confirmed_at: Option<i64> = session.get(PASSWORD_CONFIRMED_AT);
    let is_fresh =
        confirmed_at.is_some_and(|at| laravel::now().timestamp().as_second() - at < CONFIRMATION_LIFETIME_SECONDS);

    if is_fresh {
        return Ok(next.run(request).await);
    }

    // A form sent after the confirmation ran out goes back to its page, which then asks...
    if *request.method() != Method::GET {
        return Ok(Redirect::back().into_response());
    }

    session.put("url.intended", request.full_url());

    Ok(confirm_password::page(&user).await?.into_response())
}
