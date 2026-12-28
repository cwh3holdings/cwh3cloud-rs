use laravel::http::{Method, Next, middleware};
use laravel::prelude::*;

use crate::models::Site;

/// Turns away changes that would make a trial copy act as the real Site, which still runs on
/// another server: running its jobs a second time, or changing its DNS or what it has in AWS.
/// Pages still open.
#[middleware]
pub async fn require_moved_in_site(session: Session, request: Request, next: Next) -> laravel::Result<Response> {
    if *request.method() != Method::GET
        && let Some(name) = request.path().trim_start_matches('/').split('/').nth(1)
        && let Some(site) = Site::first_where(Site::name.eq(name)).await?
        && let Some(console) = &site.moving_from
    {
        session.flash(
            "status",
            format!(
                "This is a trial copy of {}, which still runs on {console}. This can't be changed until it has moved here.",
                site.name
            ),
        );
        return Ok(Redirect::back().into_response());
    }

    Ok(next.run(request).await)
}
