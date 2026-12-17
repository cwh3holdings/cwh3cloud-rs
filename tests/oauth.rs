use app::models::{OauthClient, OauthGrant, Site, User};
use laravel::model::create;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";
const CALLBACK: &str = "https://claude.ai/api/mcp/auth_callback";
/// RFC 7636 appendix B.
const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";

async fn register(app: &Application) -> String {
    let response = app
        .post("/oauth/register")
        .json(json!({ "client_name": "Claude", "redirect_uris": [CALLBACK], "token_endpoint_auth_method": "none" }))
        .await;
    response.assert_status(201);

    response.json()["client_id"].as_str().unwrap().to_owned()
}

fn authorize_query(client_id: &str) -> String {
    format!(
        "/oauth/authorize?response_type=code&client_id={client_id}&redirect_uri={}&code_challenge={CHALLENGE}&code_challenge_method=S256&state=xyz&scope=read",
        urlencode(CALLBACK)
    )
}

fn urlencode(value: &str) -> String {
    value.replace(':', "%3A").replace('/', "%2F")
}

/// Where an answer sends the browser: a redirect, or Inertia's external visit.
fn destination(response: &TestResponse) -> String {
    response
        .header("location")
        .or_else(|| response.header("x-inertia-location"))
        .expect("the answer sends the browser somewhere")
        .to_owned()
}

fn query_value(url: &str, key: &str) -> Option<String> {
    let query = url.split_once('?')?.1;
    query.split('&').find_map(|pair| {
        let (name, value) = pair.split_once('=')?;
        (name == key).then(|| value.to_owned())
    })
}

async fn approve(app: &Application, user: &User, client_id: &str) -> String {
    let response = app
        .post("/oauth/authorize")
        .acting_as(user)
        .form([
            ("response_type", "code"),
            ("client_id", client_id),
            ("redirect_uri", CALLBACK),
            ("code_challenge", CHALLENGE),
            ("code_challenge_method", "S256"),
            ("state", "xyz"),
            ("scope", "read"),
            ("decision", "approve"),
        ])
        .await;
    let url = destination(&response);
    assert!(url.starts_with(&format!("{CALLBACK}?code=")), "{url}");
    assert_eq!(query_value(&url, "state").as_deref(), Some("xyz"));

    query_value(&url, "code").unwrap()
}

fn exchange(code: &str, client_id: &str, verifier: &str) -> Vec<(&'static str, String)> {
    vec![
        ("grant_type", "authorization_code".to_owned()),
        ("code", code.to_owned()),
        ("client_id", client_id.to_owned()),
        ("redirect_uri", CALLBACK.to_owned()),
        ("code_verifier", verifier.to_owned()),
    ]
}

#[laravel::test]
async fn the_mcp_server_says_where_to_get_a_token(app: Application) -> laravel::Result<()> {
    let ping = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" });
    let response = app.post("/mcp").json(ping).await;
    response
        .assert_unauthorized()
        .assert_header_contains("www-authenticate", "resource_metadata=")
        .assert_header_contains("www-authenticate", "/.well-known/oauth-protected-resource/mcp");

    let resource = app.get("/.well-known/oauth-protected-resource/mcp").await;
    resource.assert_ok();
    let resource = resource.json();
    assert!(resource["resource"].as_str().unwrap().ends_with("/mcp"));
    let issuer = resource["authorization_servers"][0].as_str().unwrap().to_owned();

    let server = app.get("/.well-known/oauth-authorization-server").await;
    server.assert_ok();
    let server = server.json();
    assert_eq!(server["issuer"], issuer);
    assert_eq!(server["code_challenge_methods_supported"], json!(["S256"]));
    assert!(
        server["registration_endpoint"]
            .as_str()
            .unwrap()
            .ends_with("/oauth/register")
    );

    Ok(())
}

#[laravel::test]
async fn only_claude_can_register(app: Application) -> laravel::Result<()> {
    app.post("/oauth/register")
        .json(json!({ "client_name": "Elsewhere", "redirect_uris": ["https://evil.example/cb"] }))
        .await
        .assert_status(400)
        .assert_json_path("error", "invalid_redirect_uri");
    app.post("/oauth/register")
        .json(json!({ "redirect_uris": [CALLBACK], "token_endpoint_auth_method": "client_secret_basic" }))
        .await
        .assert_status(400);
    assert!(OauthClient::query().first().await?.is_none());

    Ok(())
}

#[laravel::test]
async fn an_approved_app_reads_every_site_and_can_be_revoked(app: Application) -> laravel::Result<()> {
    let _http = laravel::http::client::fake();
    let user = User::factory().with_two_factor(SECRET).create().await?;
    create!(Site {
        name: "demo",
        repository: "example/demo",
        domain: "demo.example.com",
        port: 8101
    })
    .await?;
    let client_id = register(&app).await;

    app.get(authorize_query(&client_id))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_header("x-frame-options", "DENY")
        .assert_inertia()
        .component("oauth/Authorize")
        .equals("app.name", "Claude")
        .equals("app.returns_to", "claude.ai")
        .equals("problem", Value::Null);

    let code = approve(&app, &user, &client_id).await;

    // A wrong verifier fails, and so does the code afterwards: a code works once only.
    app.post("/oauth/token")
        .form(exchange(&code, &client_id, &"x".repeat(43)))
        .await
        .assert_status(400)
        .assert_json_path("error", "invalid_grant");
    app.post("/oauth/token")
        .form(exchange(&code, &client_id, VERIFIER))
        .await
        .assert_status(400);

    let code = approve(&app, &user, &client_id).await;
    let tokens = app
        .post("/oauth/token")
        .form(exchange(&code, &client_id, VERIFIER))
        .await;
    tokens.assert_ok().assert_header("cache-control", "no-store");
    let tokens = tokens.json();
    assert_eq!(tokens["token_type"], "Bearer");
    let access = tokens["access_token"].as_str().unwrap().to_owned();
    let refresh = tokens["refresh_token"].as_str().unwrap().to_owned();
    let grant = OauthGrant::query().first().await?.unwrap();
    assert_ne!(grant.access_token_hash, access, "only the hash is kept");

    // The same code can't be used twice.
    app.post("/oauth/token")
        .form(exchange(&code, &client_id, VERIFIER))
        .await
        .assert_status(400);

    let listed = app
        .post("/mcp")
        .token(&access)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }))
        .await;
    listed.assert_ok();
    let names: Vec<String> = listed.json()["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_owned())
        .collect();
    assert!(names.contains(&"list-sites".to_owned()), "{names:?}");

    let sites = app
        .post("/mcp")
        .token(&access)
        .json(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "list-sites", "arguments": {} } }))
        .await;
    sites.assert_ok();
    let text = sites.json()["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(text.contains("\"demo\""), "{text}");
    // The /up check runs in the request's own task, so the faked 200 counts.
    let listed: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(listed["sites"][0]["answers_up"], true, "{text}");

    // A tool about one Site needs the Site's name.
    let missing = app
        .post("/mcp")
        .token(&access)
        .json(json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "get-site", "arguments": {} } }))
        .await;
    assert_eq!(missing.json()["result"]["isError"], true);

    // Refreshing rotates both tokens; the old refresh token stops working.
    let refreshed = app
        .post("/oauth/token")
        .form([
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh.as_str()),
            ("client_id", client_id.as_str()),
        ])
        .await;
    refreshed.assert_ok();
    let new_access = refreshed.json()["access_token"].as_str().unwrap().to_owned();
    app.post("/oauth/token")
        .form([
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh.as_str()),
            ("client_id", client_id.as_str()),
        ])
        .await
        .assert_status(400)
        .assert_json_path("error", "invalid_grant");
    let ping = json!({ "jsonrpc": "2.0", "id": 4, "method": "ping" });
    app.post("/mcp")
        .token(&access)
        .json(ping.clone())
        .await
        .assert_unauthorized();
    app.post("/mcp").token(&new_access).json(ping.clone()).await.assert_ok();

    app.get("/sites/demo/agents")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("apps.0.name", "Claude");
    let grant = OauthGrant::query().first().await?.unwrap();
    app.delete(format!("/sites/demo/agents/apps/{}", grant.id))
        .acting_as(&user)
        .await
        .assert_redirect_to("/sites/demo/agents");
    app.post("/mcp")
        .token(&new_access)
        .json(ping)
        .await
        .assert_unauthorized();

    Ok(())
}

#[laravel::test]
async fn denying_or_a_bad_request_never_issues_a_code(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let client_id = register(&app).await;

    let denied = app
        .post("/oauth/authorize")
        .acting_as(&user)
        .form([
            ("response_type", "code"),
            ("client_id", client_id.as_str()),
            ("redirect_uri", CALLBACK),
            ("code_challenge", CHALLENGE),
            ("code_challenge_method", "S256"),
            ("decision", "deny"),
        ])
        .await;
    let url = destination(&denied);
    assert_eq!(query_value(&url, "error").as_deref(), Some("access_denied"));
    assert_eq!(query_value(&url, "code"), None);

    // Without PKCE the app is sent back with an error.
    app.get(format!(
        "/oauth/authorize?response_type=code&client_id={client_id}&redirect_uri={}",
        urlencode(CALLBACK)
    ))
    .acting_as(&user)
    .await
    .assert_redirect_contains("error=invalid_request");

    // An unknown return address is never followed.
    app.get(format!(
        "/oauth/authorize?response_type=code&client_id={client_id}&redirect_uri=https%3A%2F%2Fevil.example%2Fcb&code_challenge={CHALLENGE}&code_challenge_method=S256"
    ))
    .acting_as(&user)
    .await
    .assert_ok()
    .assert_inertia()
    .equals("app", Value::Null);

    // A guest is sent to sign in first.
    app.get(authorize_query(&client_id)).await.assert_redirect_to("/login");

    Ok(())
}
