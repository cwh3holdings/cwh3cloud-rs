use laravel::prelude::*;

use crate::http::handlers::caddy_ask;

pub fn routes(route: &mut Router) {
    // Caddy asks this before it gets a Domain a certificate: GET /api/caddy/ask?domain=...
    route.get("/caddy/ask", caddy_ask::ask);
}
