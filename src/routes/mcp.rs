use laravel::http::middleware::Throttle;
use laravel::prelude::*;

use crate::http::handlers::{mcp, oauth};

/// The MCP server agents use to read the Sites, and the OAuth endpoints apps such as Claude use
/// to be approved for it. None of these has a session or a CSRF check: the bearer token decides
/// who is calling, and the token endpoint checks a one-time code with PKCE.
pub fn routes(route: &mut Router) {
    route
        .middleware(Throttle::per_minute(120).bucket("mcp"))
        .group(|route| {
            route.post("/mcp", mcp::handle);
            route.get("/mcp", mcp::stream);
        });

    route
        .middleware(Throttle::per_minute(60).bucket("oauth"))
        .group(|route| {
            route.get("/.well-known/oauth-protected-resource", oauth::protected_resource);
            route.get("/.well-known/oauth-protected-resource/mcp", oauth::protected_resource);
            route.get("/.well-known/oauth-authorization-server", oauth::authorization_server);
            route.post("/oauth/token", oauth::token);
        });
    route
        .middleware(Throttle::per_minute(10).bucket("oauth-register"))
        .group(|route| {
            route.post("/oauth/register", oauth::register);
        });
}
