use laravel::inertia::{self, Props, props};
use laravel::prelude::*;
use serde_json::json;

use crate::models::{Site, User};
use crate::support::{alerts, server_updates};

pub struct HandleInertiaRequests;

impl inertia::Middleware for HandleInertiaRequests {
    async fn share(&self, request: &Request) -> laravel::Result<Props> {
        let user: Option<User> = request.user().await?;
        // The sidebar lists every Site, so it is shared with signed-in pages only.
        let sites: Vec<Site> = match user {
            Some(_) => Site::query().order_by(Site::name).get().await?,
            None => Vec::new(),
        };
        let site_names: Vec<&str> = sites.iter().map(|site| site.name.as_str()).collect();
        // The main Domain lets the sidebar show the Site's own favicon. A Domain whose DNS record
        // isn't there yet is left out: the browser would look it up, and this person's computer
        // would then remember that it doesn't exist after it does.
        let sidebar_sites: Vec<_> = sites
            .iter()
            .map(|site| {
                let domain = if site.waits_for_dns_record(&site.domain) {
                    ""
                } else {
                    &site.domain
                };
                json!({ "name": site.name, "domain": domain })
            })
            .collect();

        // Always sent, so pages that refresh part of themselves see an update start and end.
        let server_updating = user.is_some() && server_updates::is_updating().await;

        let alert_status = match user {
            Some(_) => Some(alerts::status().await?),
            None => None,
        };

        Ok(props! {
            name => laravel::config().app.name.clone(),
            status => request.session().ok().and_then(|session| session.get::<String>("status")),
            auth => json!({ "user": user.map(|user| json!({ "name": user.name, "email": user.email })) }),
            site_names,
            sidebar_sites,
            alert_status => inertia::always(alert_status),
            server_updating => inertia::always(server_updating),
        })
    }

    fn error_page(&self) -> Option<&str> {
        Some("Error")
    }
}
