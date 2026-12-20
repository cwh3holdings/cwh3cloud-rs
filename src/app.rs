use laravel::foundation::ApplicationBuilder;
use laravel::{Application, inertia, model};

use crate::http::middleware::HandleInertiaRequests;
use crate::models::User;
use crate::routes;

laravel::db::migrations!(fn migrations = "database/migrations");

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_migrations(migrations())
        .with_schema(laravel::db::schema!("database/schema"))
        .with_auth(|auth, _| {
            auth.session::<model::Users<User>>();
        })
        .with_routing(|routing, _| {
            routing
                .web(routes::web::routes)
                .api(routes::api::routes)
                .channels(routes::channels::routes)
                .routes(routes::mcp::routes)
                .health("/up");
        })
        .with_middleware(|middleware, config| {
            // Caddy on the same server terminates HTTPS and proxies to the Console...
            middleware.trust_proxies(["127.0.0.1", "::1"]);
            middleware.trust_hosts(trusted_hosts(&config.app.url));
            middleware.web(|web| {
                web.append(inertia::middleware(HandleInertiaRequests));
            });
        })
}

/// The hosts requests may name: the Console's own domain from `APP_URL` and its subdomains, as
/// Laravel trusts by default, and `127.0.0.1`. Caddy's on-demand TLS check
/// (`handlers::caddy_ask`) comes straight to the Console's port with that as its host, and
/// without it every check got `400 Bad Request`, so no Site Domain could get a certificate.
/// Only processes on the server reach that address: Caddy proxies a request to the Console only
/// when it names the Console's domain.
fn trusted_hosts(app_url: &str) -> Vec<String> {
    let mut hosts = vec!["127.0.0.1".to_owned()];
    if let Some(host) = webauthn_rs::prelude::Url::parse(app_url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_ascii_lowercase))
    {
        hosts.push(format!("*.{host}"));
        hosts.push(host);
    }
    hosts
}

pub fn create() -> Application {
    configure().create()
}
