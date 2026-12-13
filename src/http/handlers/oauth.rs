//! OAuth 2.1 for the MCP server, so an app such as Claude can be approved in the browser instead
//! of being handed an Agent Token. The app registers itself (RFC 7591), sends the owner to
//! `/oauth/authorize`, where they sign in to the Console and press Approve, and trades the code it
//! gets back, with PKCE, for a short-lived access token and a refresh token. Approved apps only
//! read, and the owner can revoke them on any Site's Agent access page.

use laravel::auth::Authenticated;
use laravel::inertia::{self, props};
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use crate::models::{OauthClient, OauthCode, OauthGrant, User};

/// The only places an approved app may be sent back to: Claude's own OAuth callback.
pub const ALLOWED_REDIRECT_URIS: [&str; 1] = ["https://claude.ai/api/mcp/auth_callback"];

/// The one scope: read every Site. `offline_access` asks for a refresh token, which is always given.
const SCOPE: &str = "read";
const KNOWN_SCOPES: [&str; 2] = ["read", "offline_access"];
const MAX_CLIENT_NAME_CHARS: usize = 100;

/// The Console's address, without a trailing slash.
fn base_url() -> String {
    laravel::config().app.url.trim_end_matches('/').to_owned()
}

/// The MCP server's address, which is the resource every token is for.
pub fn resource_url() -> String {
    format!("{}/mcp", base_url())
}

/// The answer to an MCP request without a working token: it tells the app where to get one.
pub fn unauthorized() -> Response {
    let metadata = format!("{}/.well-known/oauth-protected-resource/mcp", base_url());

    (
        StatusCode::UNAUTHORIZED,
        Json(json!({ "error": "invalid_token", "error_description": "Send an Agent Token or an OAuth access token." })),
    )
        .into_response()
        .with_header("www-authenticate", format!("Bearer resource_metadata=\"{metadata}\""))
}

/// RFC 9728: what the MCP server is and which authorization server issues its tokens.
pub async fn protected_resource() -> Json<Value> {
    Json(json!({
        "resource": resource_url(),
        "authorization_servers": [base_url()],
        "scopes_supported": [SCOPE],
        "bearer_methods_supported": ["header"],
        "resource_name": laravel::config().app.name,
    }))
}

/// RFC 8414: where to register, approve and get tokens, and what is supported.
pub async fn authorization_server() -> Json<Value> {
    let base = base_url();

    Json(json!({
        "issuer": base,
        "authorization_endpoint": format!("{base}/oauth/authorize"),
        "token_endpoint": format!("{base}/oauth/token"),
        "registration_endpoint": format!("{base}/oauth/register"),
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": ["none"],
        "scopes_supported": KNOWN_SCOPES,
        "authorization_response_iss_parameter_supported": true,
    }))
}

/// RFC 7591 dynamic client registration. Only apps that send the owner back to an allowed
/// address may register, so a code can never be sent anywhere else.
pub async fn register(request: Request) -> laravel::Result<Response> {
    let Ok(metadata) = request.json::<Value>() else {
        return Ok(registration_error("invalid_client_metadata", "The body isn't JSON."));
    };
    let redirect_uris: Vec<String> = metadata
        .get("redirect_uris")
        .and_then(Value::as_array)
        .map(|uris| uris.iter().filter_map(Value::as_str).map(str::to_owned).collect())
        .unwrap_or_default();
    if redirect_uris.is_empty()
        || !redirect_uris
            .iter()
            .all(|uri| ALLOWED_REDIRECT_URIS.contains(&uri.as_str()))
    {
        return Ok(registration_error(
            "invalid_redirect_uri",
            "This server only sends approvals back to Claude.",
        ));
    }
    let auth_method = metadata
        .get("token_endpoint_auth_method")
        .and_then(Value::as_str)
        .unwrap_or("none");
    if auth_method != "none" {
        return Ok(registration_error(
            "invalid_client_metadata",
            "Only public clients (token_endpoint_auth_method none) with PKCE are supported.",
        ));
    }
    let name = client_name(metadata.get("client_name").and_then(Value::as_str));

    forget_unused_clients().await?;
    let client = OauthClient::register(&name, redirect_uris).await?;

    Ok((
        StatusCode::CREATED,
        Json(json!({
            "client_id": client.client_id,
            "client_id_issued_at": client.created_at.as_second(),
            "client_name": client.name,
            "redirect_uris": client.redirect_uris.0,
            "grant_types": ["authorization_code", "refresh_token"],
            "response_types": ["code"],
            "token_endpoint_auth_method": "none",
            "scope": SCOPE,
        })),
    )
        .into_response()
        .with_header("cache-control", "no-store"))
}

/// The name an app gave itself, made safe to show: no control characters, and not too long.
fn client_name(name: Option<&str>) -> String {
    let cleaned: String = name
        .unwrap_or_default()
        .chars()
        .filter(|character| !character.is_control())
        .take(MAX_CLIENT_NAME_CHARS)
        .collect();
    let cleaned = cleaned.trim();

    if cleaned.is_empty() {
        "An unnamed app".to_owned()
    } else {
        cleaned.to_owned()
    }
}

/// Removes apps that registered a day ago or more and were never approved.
async fn forget_unused_clients() -> laravel::Result<()> {
    let cutoff = Timestamp::now().as_second() - OauthClient::UNUSED_FOR_SECONDS;
    let old = OauthClient::query()
        .filter(OauthClient::created_at.lt(Timestamp::from_second(cutoff)?))
        .get()
        .await?;
    for client in old {
        let approved = OauthGrant::query()
            .filter(OauthGrant::oauth_client_id.eq(client.id))
            .first()
            .await?
            .is_some();
        if !approved {
            client.delete().await?;
        }
    }

    Ok(())
}

fn registration_error(error: &str, description: &str) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({ "error": error, "error_description": description })),
    )
        .into_response()
}

/// What an app sends to `/oauth/authorize`, in the query string and again in the approval form.
#[laravel::query]
pub struct AuthorizeQuery {
    response_type: Option<String>,
    client_id: Option<String>,
    redirect_uri: Option<String>,
    code_challenge: Option<String>,
    code_challenge_method: Option<String>,
    state: Option<String>,
    scope: Option<String>,
    resource: Option<String>,
}

#[laravel::input]
pub struct AuthorizeForm {
    response_type: Option<String>,
    client_id: Option<String>,
    redirect_uri: Option<String>,
    code_challenge: Option<String>,
    code_challenge_method: Option<String>,
    state: Option<String>,
    scope: Option<String>,
    resource: Option<String>,
    decision: Option<String>,
}

/// An authorization request that checked out.
struct Approvable {
    client: OauthClient,
    redirect_uri: String,
    code_challenge: String,
    state: Option<String>,
}

/// Why an authorization request can't go ahead.
enum Refusal {
    /// The app or its return address is unknown, so the reason is shown here, never sent back.
    Shown(&'static str),
    /// The app is known, so it is sent back with an OAuth error.
    SentBack {
        redirect_uri: String,
        error: &'static str,
        state: Option<String>,
    },
}

#[allow(clippy::too_many_arguments)]
async fn check(
    response_type: Option<&str>,
    client_id: Option<&str>,
    redirect_uri: Option<&str>,
    code_challenge: Option<&str>,
    code_challenge_method: Option<&str>,
    state: Option<&str>,
    scope: Option<&str>,
    resource: Option<&str>,
) -> laravel::Result<Result<Approvable, Refusal>> {
    let Some(client) = (match client_id {
        Some(client_id) => OauthClient::find_by_client_id(client_id).await?,
        None => None,
    }) else {
        return Ok(Err(Refusal::Shown(
            "The app asking for access isn't registered with this Console.",
        )));
    };
    let Some(redirect_uri) = redirect_uri.filter(|uri| client.allows_redirect(uri)) else {
        return Ok(Err(Refusal::Shown(
            "The app asked to be sent somewhere it didn't register.",
        )));
    };
    let state = state.map(str::to_owned);
    let send_back = |error| {
        Ok(Err(Refusal::SentBack {
            redirect_uri: redirect_uri.to_owned(),
            error,
            state: state.clone(),
        }))
    };

    if response_type != Some("code") {
        return send_back("unsupported_response_type");
    }
    let Some(code_challenge) = code_challenge.filter(|challenge| is_challenge(challenge)) else {
        return send_back("invalid_request");
    };
    if code_challenge_method != Some("S256") {
        return send_back("invalid_request");
    }
    if let Some(scope) = scope
        && !scope.split_whitespace().all(|scope| KNOWN_SCOPES.contains(&scope))
    {
        return send_back("invalid_scope");
    }
    if let Some(resource) = resource
        && resource != resource_url()
    {
        return send_back("invalid_target");
    }

    Ok(Ok(Approvable {
        client,
        redirect_uri: redirect_uri.to_owned(),
        code_challenge: code_challenge.to_owned(),
        state,
    }))
}

/// An S256 challenge is 43 base64url characters.
fn is_challenge(challenge: &str) -> bool {
    challenge.len() == 43
        && challenge
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

/// The approval page. The owner is already signed in with two-factor, or was sent to sign in first.
pub async fn authorize_show(Query(query): Query<AuthorizeQuery>) -> laravel::Result<Response> {
    let checked = check(
        query.response_type.as_deref(),
        query.client_id.as_deref(),
        query.redirect_uri.as_deref(),
        query.code_challenge.as_deref(),
        query.code_challenge_method.as_deref(),
        query.state.as_deref(),
        query.scope.as_deref(),
        query.resource.as_deref(),
    )
    .await?;

    let page = match checked {
        Err(Refusal::SentBack {
            redirect_uri,
            error,
            state,
        }) => {
            return Ok(Redirect::to(back_to(&redirect_uri, &[("error", error)], state.as_deref())).into_response());
        }
        Err(Refusal::Shown(problem)) => inertia::render(
            "oauth/Authorize",
            props! {
                problem => Some(problem),
                app => Value::Null,
                request => Value::Null,
            },
        ),
        Ok(approvable) => inertia::render(
            "oauth/Authorize",
            props! {
                problem => None::<&str>,
                app => json!({
                    "name": approvable.client.name,
                    "returns_to": host(&approvable.redirect_uri),
                }),
                request => json!({
                    "response_type": "code",
                    "client_id": approvable.client.client_id,
                    "redirect_uri": approvable.redirect_uri,
                    "code_challenge": approvable.code_challenge,
                    "code_challenge_method": "S256",
                    "state": approvable.state,
                    "scope": query.scope,
                    "resource": query.resource,
                }),
            },
        ),
    };

    // The page must never load inside another site's frame, where a click could be stolen.
    Ok(page
        .into_response()
        .with_header("x-frame-options", "DENY")
        .with_header("content-security-policy", "frame-ancestors 'none'"))
}

/// The owner's answer. Approve sends the app a one-time code; Deny tells it no.
pub async fn authorize_store(user: Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let form = request.parse::<AuthorizeForm>()?;
    let checked = check(
        form.response_type.as_deref(),
        form.client_id.as_deref(),
        form.redirect_uri.as_deref(),
        form.code_challenge.as_deref(),
        form.code_challenge_method.as_deref(),
        form.state.as_deref(),
        form.scope.as_deref(),
        form.resource.as_deref(),
    )
    .await?;

    let destination = match checked {
        Err(Refusal::Shown(_)) => return Err(laravel::abort(400)),
        Err(Refusal::SentBack {
            redirect_uri,
            error,
            state,
        }) => back_to(&redirect_uri, &[("error", error)], state.as_deref()),
        Ok(approvable) if form.decision.as_deref() == Some("approve") => {
            let code = OauthCode::issue(
                &approvable.client,
                user.id,
                &approvable.code_challenge,
                &approvable.redirect_uri,
            )
            .await?;
            back_to(
                &approvable.redirect_uri,
                &[("code", &code)],
                approvable.state.as_deref(),
            )
        }
        Ok(approvable) => back_to(
            &approvable.redirect_uri,
            &[("error", "access_denied")],
            approvable.state.as_deref(),
        ),
    };

    Ok(inertia::location(destination)?.into_response())
}

/// The app's return address with the answer, its state and this server as the issuer (RFC 9207).
fn back_to(redirect_uri: &str, params: &[(&str, &str)], state: Option<&str>) -> String {
    with_answer(redirect_uri, params, state, &base_url())
}

fn with_answer(redirect_uri: &str, params: &[(&str, &str)], state: Option<&str>, issuer: &str) -> String {
    let mut pairs: Vec<(&str, &str)> = params.to_vec();
    if let Some(state) = state {
        pairs.push(("state", state));
    }
    pairs.push(("iss", issuer));
    let query: Vec<String> = pairs
        .iter()
        .map(|(key, value)| format!("{key}={}", percent_encode(value)))
        .collect();
    let separator = if redirect_uri.contains('?') { '&' } else { '?' };

    format!("{redirect_uri}{separator}{}", query.join("&"))
}

fn percent_encode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (byte as char).to_string(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

/// The host of an address, to show the owner where the app lives.
fn host(url: &str) -> String {
    url.split("://")
        .nth(1)
        .and_then(|rest| rest.split(['/', '?', '#']).next())
        .unwrap_or(url)
        .to_owned()
}

#[laravel::input]
pub struct TokenForm {
    grant_type: Option<String>,
    client_id: Option<String>,
    code: Option<String>,
    redirect_uri: Option<String>,
    code_verifier: Option<String>,
    refresh_token: Option<String>,
    resource: Option<String>,
}

/// Trades a code (with its PKCE verifier) or a refresh token for new tokens.
pub async fn token(request: Request) -> laravel::Result<Response> {
    let Ok(form) = request.parse::<TokenForm>() else {
        return Ok(token_error(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Send the form fields OAuth names.",
        ));
    };
    let client = match form.client_id.as_deref() {
        Some(client_id) => OauthClient::find_by_client_id(client_id).await?,
        None => None,
    };
    let Some(client) = client else {
        return Ok(token_error(
            StatusCode::UNAUTHORIZED,
            "invalid_client",
            "This app isn't registered.",
        ));
    };
    if let Some(resource) = form.resource.as_deref()
        && resource != resource_url()
    {
        return Ok(token_error(
            StatusCode::BAD_REQUEST,
            "invalid_target",
            "Tokens are only for this server's /mcp.",
        ));
    }

    let tokens = match form.grant_type.as_deref() {
        Some("authorization_code") => {
            let code = match form.code.as_deref() {
                Some(code) => OauthCode::redeem(code).await?,
                None => None,
            };
            let valid = code.filter(|code| {
                code.oauth_client_id == client.id
                    && form.redirect_uri.as_deref() == Some(code.redirect_uri.as_str())
                    && form
                        .code_verifier
                        .as_deref()
                        .is_some_and(|verifier| code.verifies(verifier))
            });
            match valid {
                Some(code) => Some(OauthGrant::issue(client.id, code.user_id).await?),
                None => None,
            }
        }
        Some("refresh_token") => match form.refresh_token.as_deref() {
            Some(refresh_token) => OauthGrant::exchange_refresh_token(refresh_token, client.id).await?,
            None => None,
        },
        _ => {
            return Ok(token_error(
                StatusCode::BAD_REQUEST,
                "unsupported_grant_type",
                "Use authorization_code or refresh_token.",
            ));
        }
    };
    let Some(tokens) = tokens else {
        return Ok(token_error(
            StatusCode::BAD_REQUEST,
            "invalid_grant",
            "The code or refresh token is unknown, used, expired or not this app's.",
        ));
    };

    Ok(Json(json!({
        "access_token": tokens.access_token,
        "token_type": "Bearer",
        "expires_in": OauthGrant::ACCESS_LIFETIME_SECONDS,
        "refresh_token": tokens.refresh_token,
        "scope": SCOPE,
    }))
    .into_response()
    .with_headers([("cache-control", "no-store"), ("pragma", "no-cache")]))
}

fn token_error(status: StatusCode, error: &str, description: &str) -> Response {
    (
        status,
        Json(json!({ "error": error, "error_description": description })),
    )
        .into_response()
        .with_headers([("cache-control", "no-store"), ("pragma", "no-cache")])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_goes_back_with_its_state_and_issuer() {
        let issuer = "https://console.example";
        let url = with_answer("https://app.example/cb", &[("code", "a b/c")], Some("x&y"), issuer);
        assert_eq!(
            url,
            "https://app.example/cb?code=a%20b%2Fc&state=x%26y&iss=https%3A%2F%2Fconsole.example"
        );
        let url = with_answer(
            "https://app.example/cb?keep=1",
            &[("error", "access_denied")],
            None,
            issuer,
        );
        assert!(url.starts_with("https://app.example/cb?keep=1&error=access_denied&iss="));
    }

    #[test]
    fn a_client_name_is_made_safe_to_show() {
        assert_eq!(client_name(Some("  Claude\u{7}  ")), "Claude");
        assert_eq!(client_name(None), "An unnamed app");
        assert_eq!(
            client_name(Some(&"x".repeat(500))).chars().count(),
            MAX_CLIENT_NAME_CHARS
        );
    }

    #[test]
    fn only_s256_challenges_are_taken() {
        assert!(is_challenge("E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"));
        assert!(!is_challenge("too-short"));
        assert!(!is_challenge("E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw+cM"));
    }

    #[test]
    fn the_host_is_shown() {
        assert_eq!(host("https://claude.ai/api/mcp/auth_callback"), "claude.ai");
    }
}
