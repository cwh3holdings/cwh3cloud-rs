use laravel::inertia::{self, Props, props};
use laravel::prelude::*;
use serde_json::json;

use crate::models::{Site, User};

pub struct HandleInertiaRequests;

impl inertia::Middleware for HandleInertiaRequests {
    async fn share(&self, request: &Request) -> laravel::Result<Props> {
        let user: Option<User> = request.user().await?;
        // The sidebar lists every Site, so it is shared with signed-in pages only.
        let site_names: Vec<String> = match user {
            Some(_) => Site::query().order_by(Site::name).pluck(Site::name).await?,
            None => Vec::new(),
        };

        Ok(props! {
            name => laravel::config().app.name.clone(),
            status => request.session().ok().and_then(|session| session.get::<String>("status")),
            auth => json!({ "user": user.map(|user| json!({ "name": user.name, "email": user.email })) }),
            site_names,
        })
    }

    fn error_page(&self) -> Option<&str> {
        Some("Error")
    }
}
