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
    let mcp_url = format!("{}/mcp", laravel::config().app.url.trim_end_matches('/'));
    let token_variable = token_variable(&site);
    let mcp_json = mcp_json(&mcp_url, &token_variable);

    Ok(inertia::render(
        "sites/Agents",
        props! {
            tokens,
            new_token,
            apps,
            mcp_url,
            token_variable,
            mcp_json,
            site,
        },
    ))
}

/// The environment variable the Site's `.mcp.json` reads its token from. It is named after the
/// Site, so one computer can hold a token for each Site. Site names are lowercase letters, digits
/// and underscores, so the name is always a valid variable name.
pub fn token_variable(site: &Site) -> String {
    format!("CWH3_CLOUD_{}_TOKEN", site.name.to_ascii_uppercase())
}

/// The `.mcp.json` for the Site's repo. It holds no secret, only the name of the variable the
/// token is read from, so it can be committed.
pub fn mcp_json(mcp_url: &str, token_variable: &str) -> String {
    let config = json!({
        "mcpServers": {
            "cwh3-cloud": {
                "type": "http",
                "url": mcp_url,
                "headers": { "Authorization": format!("Bearer ${{{token_variable}}}") },
            },
        },
    });
    let mut out = Vec::new();
    let mut serializer =
        serde_json::Serializer::with_formatter(&mut out, serde_json::ser::PrettyFormatter::with_indent(b"    "));
    serde::Serialize::serialize(&config, &mut serializer).expect("a JSON value always serializes");

    format!("{}\n", String::from_utf8(out).expect("JSON is UTF-8"))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mcp_json_reads_the_token_from_the_variable_and_holds_no_secret() {
        let json = mcp_json("https://console.example.com/mcp", "CWH3_CLOUD_DEMO_TOKEN");
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        let server = &parsed["mcpServers"]["cwh3-cloud"];

        assert_eq!(server["type"], "http");
        assert_eq!(server["url"], "https://console.example.com/mcp");
        assert_eq!(server["headers"]["Authorization"], "Bearer ${CWH3_CLOUD_DEMO_TOKEN}");
        assert!(json.ends_with("}\n"));
    }
}
