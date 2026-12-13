use laravel::inertia::{self, Page, props};
use laravel::prelude::*;

use crate::models::{AgentToken, Site};

/// The Agent Tokens that coding agents use to read this Site from the Console's MCP server, and
/// how to connect one. A new token is shown once, right after it is made.
pub async fn show(site: Site, session: Session) -> laravel::Result<Page> {
    let tokens = AgentToken::query()
        .filter(AgentToken::site_id.eq(site.id))
        .order_by(AgentToken::id.desc())
        .get()
        .await?;
    let new_token: Option<String> = session.get("new_agent_token");

    Ok(inertia::render(
        "sites/Agents",
        props! {
            tokens,
            new_token,
            mcp_url => format!("{}/mcp", laravel::config().app.url.trim_end_matches('/')),
            site,
        },
    ))
}

#[laravel::input]
#[validate(authenticated)]
pub struct CreateToken {
    #[validate(required, max_length(100))]
    name: String,
}

/// Makes a token and shows it once.
pub async fn store(site: Site, session: Session, Valid(form): Valid<CreateToken>) -> laravel::Result<Redirect> {
    let (token, _) = AgentToken::issue(&site, form.name.trim()).await?;
    session.flash("new_agent_token", token);
    session.flash(
        "status",
        format!(
            "Made the token “{}”. Copy it now: it isn't shown again.",
            form.name.trim()
        ),
    );

    Ok(redirect!(show, &site))
}

#[derive(serde::Deserialize)]
pub struct TokenParams {
    token: u64,
}

/// Revokes a token. Agents using it lose access at once.
pub async fn destroy(site: Site, session: Session, Params(params): Params<TokenParams>) -> laravel::Result<Redirect> {
    let found = AgentToken::query()
        .filter(AgentToken::site_id.eq(site.id))
        .filter(AgentToken::id.eq(params.token))
        .first()
        .await?;
    let Some(found) = found else {
        return Err(laravel::abort(404));
    };
    let name = found.name.clone();
    found.delete().await?;
    session.flash("status", format!("Revoked the token “{name}”."));

    Ok(redirect!(show, &site))
}
