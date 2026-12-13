use laravel::inertia::{self, Page, props};
use laravel::prelude::*;

use serde_json::json;

use crate::models::{AgentToken, OauthClient, OauthGrant, Site};

/// The Agent Tokens that coding agents use to read this Site from the Console's MCP server, and
/// how to connect one. A new token is shown once, right after it is made.
pub async fn show(site: Site, session: Session) -> laravel::Result<Page> {
    let tokens = AgentToken::query()
        .filter(AgentToken::site_id.eq(site.id))
        .order_by(AgentToken::id.desc())
        .get()
        .await?;
    let new_token: Option<String> = session.get("new_agent_token");
    let apps = approved_apps().await?;

    Ok(inertia::render(
        "sites/Agents",
        props! {
            tokens,
            new_token,
            apps,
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

/// The apps the owner approved in the browser, which read every Site.
async fn approved_apps() -> laravel::Result<Vec<serde_json::Value>> {
    let grants = OauthGrant::query().order_by(OauthGrant::id.desc()).get().await?;
    let mut apps = Vec::with_capacity(grants.len());
    for grant in grants {
        let name = OauthClient::find(grant.oauth_client_id)
            .await?
            .map(|client| client.name)
            .unwrap_or_default();
        apps.push(json!({
            "id": grant.id,
            "name": name,
            "approved_at": grant.created_at,
            "last_used_at": grant.last_used_at,
        }));
    }

    Ok(apps)
}

#[derive(serde::Deserialize)]
pub struct AppParams {
    grant: u64,
}

/// Revokes an app approved in the browser. It loses access to every Site at once, and must be
/// approved again to come back.
pub async fn destroy_app(site: Site, session: Session, Params(params): Params<AppParams>) -> laravel::Result<Redirect> {
    let Some(grant) = OauthGrant::find(params.grant).await? else {
        return Err(laravel::abort(404));
    };
    let name = OauthClient::find(grant.oauth_client_id)
        .await?
        .map(|client| client.name)
        .unwrap_or_else(|| "the app".to_owned());
    grant.delete().await?;
    session.flash("status", format!("Revoked {name}'s access to every Site."));

    Ok(redirect!(show, &site))
}
