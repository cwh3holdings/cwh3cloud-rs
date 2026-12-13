//! The Console's MCP server at `/mcp`, for coding agents working on a Site's repository. It speaks
//! MCP's Streamable HTTP transport without sessions or streaming: each POST carries one JSON-RPC
//! message and gets one JSON answer. The Agent Token decides the Site.

use laravel::prelude::*;
use serde_json::{Value, json};

use crate::models::{AgentToken, Site};
use crate::support::agent_tools;

/// The MCP versions this server speaks, newest first.
const PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

/// Answers one JSON-RPC message.
pub async fn handle(token: Authenticated<AgentToken>, request: Request) -> laravel::Result<Response> {
    // Browsers send an Origin; agents don't. A page on another site must not reach the server.
    if let Some(origin) = request.header("origin")
        && origin != request.origin()
    {
        return Ok((StatusCode::FORBIDDEN, "Cross-origin requests aren't allowed.").into_response());
    }
    let Ok(message) = request.json::<Value>() else {
        return Ok(error(Value::Null, PARSE_ERROR, "The body isn't JSON."));
    };
    if !message.is_object() {
        return Ok(error(
            Value::Null,
            INVALID_REQUEST,
            "Send one JSON-RPC message per request.",
        ));
    }
    let Some(method) = message.get("method").and_then(Value::as_str) else {
        // A response to a request the server never sends.
        return Ok(StatusCode::ACCEPTED.into_response());
    };
    let Some(id) = message.get("id").cloned() else {
        // Notifications, such as notifications/initialized, need no answer.
        return Ok(StatusCode::ACCEPTED.into_response());
    };
    let params = message.get("params").cloned().unwrap_or(Value::Null);

    match method {
        "initialize" => Ok(result(id, initialize(&params))),
        "ping" => Ok(result(id, json!({}))),
        "tools/list" => Ok(result(id, json!({ "tools": agent_tools::definitions() }))),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return Ok(error(id, INVALID_PARAMS, "Name the tool to call."));
            };
            if !agent_tools::exists(name) {
                return Ok(error(id, INVALID_PARAMS, &format!("There is no tool named {name}.")));
            }
            let Some(site) = Site::find(token.site_id).await? else {
                return Ok(error(id, INVALID_REQUEST, "This token's Site no longer exists."));
            };
            let arguments = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            let answer = agent_tools::call(&site, name, &arguments).await?;

            Ok(result(id, tool_result(answer)))
        }
        _ => Ok(error(
            id,
            METHOD_NOT_FOUND,
            &format!("This server has no method {method}."),
        )),
    }
}

/// MCP's Streamable HTTP lets clients open a stream with GET; this server has nothing to stream.
pub async fn stream() -> Response {
    (StatusCode::METHOD_NOT_ALLOWED, [("allow", "POST")], "").into_response()
}

fn initialize(params: &Value) -> Value {
    let asked = params.get("protocolVersion").and_then(Value::as_str);
    let version = PROTOCOL_VERSIONS
        .into_iter()
        .find(|version| Some(*version) == asked)
        .unwrap_or(PROTOCOL_VERSIONS[0]);

    json!({
        "protocolVersion": version,
        "capabilities": { "tools": { "listChanged": false } },
        "serverInfo": { "name": "CWH3 Cloud", "version": env!("CARGO_PKG_VERSION") },
        "instructions": agent_tools::INSTRUCTIONS,
    })
}

fn tool_result(answer: Result<Value, String>) -> Value {
    match answer {
        Ok(value) => json!({
            "content": [{ "type": "text", "text": value.to_string() }],
            "structuredContent": value,
            "isError": false,
        }),
        Err(message) => json!({
            "content": [{ "type": "text", "text": message }],
            "isError": true,
        }),
    }
}

fn result(id: Value, result: Value) -> Response {
    Json(json!({ "jsonrpc": "2.0", "id": id, "result": result })).into_response()
}

fn error(id: Value, code: i64, message: &str) -> Response {
    Json(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })).into_response()
}
