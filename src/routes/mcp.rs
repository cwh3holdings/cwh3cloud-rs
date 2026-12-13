use laravel::auth::Authenticate;
use laravel::http::middleware::Throttle;
use laravel::prelude::*;

use crate::http::guards::AgentTokens;
use crate::http::handlers::mcp;

/// The MCP server coding agents use to read one Site's state. It has no session and no CSRF
/// check: the Agent Token in the Authorization header decides which Site.
pub fn routes(route: &mut Router) {
    route
        .middleware(Authenticate::via::<AgentTokens>())
        .middleware(Throttle::per_minute(120).bucket("mcp"))
        .group(|route| {
            route.post("/mcp", mcp::handle);
            route.get("/mcp", mcp::stream);
        });
}
