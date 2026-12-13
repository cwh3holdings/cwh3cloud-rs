//! The tools the Console's MCP server offers coding agents. Each Agent Token belongs to one Site,
//! so every tool answers about that Site only, and none of them changes anything.

use laravel::prelude::*;
use laravel::process::Process;
use serde_json::{Value, json};

use crate::models::{Deployment, Site};
use crate::support::{shared_server, site_database, site_environment, site_logs};

/// What the server tells an agent when it connects.
pub const INSTRUCTIONS: &str = "CWH3 Cloud hosts this Site: a Laravel Rust app on a shared Ubuntu \
server (Postgres 16, Caddy), managed from the CWH3 Cloud Console. This server answers questions \
about this one Site only, and only reads: it can't change, deploy or set up anything.

- get-site: the Site's Domains, GitHub repository and branch, its live Release, and whether it answers.
- list-deployments and get-deployment: recent Deployments, and the full output of one, such as why it failed.
- read-logs: the newest entries the Site's web process, queue worker and scheduler wrote.
- list-env-names: the names (never the values) of the settings in the Site's .env.
- get-database-schema: the tables and columns in the Site's database (never its rows).
- get-server-status: whether the shared server the Site runs on is healthy.

To change anything, such as deploying or editing the .env, ask the person you work for to do it \
from the Site's page in the Console (the console_url in get-site).";

/// The most log lines an agent can ask for at once.
const MAX_LOG_LINES: u64 = 2000;
/// A Deployment's output is cut to its last this many characters, which hold why it failed.
const MAX_OUTPUT_CHARS: usize = 20_000;

/// Every tool, as `tools/list` describes it.
pub fn definitions() -> Vec<Value> {
    let tool = |name: &str, title: &str, description: &str, properties: Value, required: &[&str]| {
        json!({
            "name": name,
            "title": title,
            "description": description,
            "inputSchema": {
                "type": "object",
                "properties": properties,
                "required": required,
                "additionalProperties": false,
            },
            "annotations": { "readOnlyHint": true, "openWorldHint": false },
        })
    };

    vec![
        tool(
            "get-site",
            "Get the Site",
            "The Site's Domains, GitHub repository and branch, its live Release and commit, whether auto-deploy is on, whether it answers on /up, and its page in the Console.",
            json!({}),
            &[],
        ),
        tool(
            "list-deployments",
            "List Deployments",
            "The Site's most recent Deployments and Reverts, newest first, with their status and commit.",
            json!({ "limit": { "type": "integer", "minimum": 1, "maximum": 50, "description": "How many, 10 if left out." } }),
            &[],
        ),
        tool(
            "get-deployment",
            "Get a Deployment",
            "One Deployment of the Site with the output the server printed, such as why it failed.",
            json!({ "id": { "type": "integer", "description": "The Deployment's id, from list-deployments." } }),
            &["id"],
        ),
        tool(
            "read-logs",
            "Read the logs",
            "The newest entries the Site's web process, queue worker and scheduler wrote, newest first.",
            json!({ "lines": { "type": "integer", "minimum": 1, "maximum": MAX_LOG_LINES, "description": "How many journal lines to read, 200 if left out." } }),
            &[],
        ),
        tool(
            "list-env-names",
            "List the .env settings",
            "The names of the settings in the Site's .env. The values are never shown.",
            json!({}),
            &[],
        ),
        tool(
            "get-database-schema",
            "Get the database schema",
            "The tables in the Site's database with their columns and foreign keys. Rows are never shown.",
            json!({}),
            &[],
        ),
        tool(
            "get-server-status",
            "Get the server's status",
            "Whether the shared server the Site runs on is healthy: its services, memory, disk and load.",
            json!({}),
            &[],
        ),
    ]
}

/// Whether a tool by this name exists.
pub fn exists(name: &str) -> bool {
    definitions().iter().any(|tool| tool["name"] == name)
}

/// Runs a tool for a Site. `Err` is a message for the agent, such as a Deployment that isn't found.
pub async fn call(site: &Site, name: &str, arguments: &Value) -> laravel::Result<Result<Value, String>> {
    Ok(match name {
        "get-site" => Ok(get_site(site).await),
        "list-deployments" => {
            let limit = number(arguments, "limit", 10, 50)?;
            Ok(json!({ "deployments": deployments(site, limit).await? }))
        }
        "get-deployment" => match arguments.get("id").and_then(Value::as_u64) {
            Some(id) => deployment(site, id).await?,
            None => Err("Give the Deployment's id, from list-deployments.".to_owned()),
        },
        "read-logs" => {
            let lines = number(arguments, "lines", 200, MAX_LOG_LINES)?;
            read_logs(site, lines).await?
        }
        "list-env-names" => env_names(site).await?,
        "get-database-schema" => database_schema(site).await?,
        "get-server-status" => Ok(json!({ "server": shared_server::health().await })),
        _ => Err(format!("There is no tool named {name}.")),
    })
}

/// A whole-number argument, the default when it's left out, never above `max`.
fn number(arguments: &Value, key: &str, default: u64, max: u64) -> laravel::Result<u64> {
    Ok(arguments
        .get(key)
        .and_then(Value::as_u64)
        .unwrap_or(default)
        .clamp(1, max))
}

async fn get_site(site: &Site) -> Value {
    let response_ms = shared_server::site_response_ms(site.port).await;

    json!({
        "name": site.name,
        "domains": site.all_domains().collect::<Vec<_>>(),
        "main_domain": site.domain,
        "aliases": site.aliases.0,
        "redirect_domains": site.redirect_domains.0,
        "repository": site.repository,
        "branch": site.branch,
        "auto_deploy": site.auto_deploy,
        "live_release": site.live_release,
        "live_commit": site.live_commit,
        "deployed_at": site.deployed_at,
        "answers_up": response_ms.is_some(),
        "response_ms": response_ms,
        "console_url": format!("{}/sites/{}", laravel::config().app.url.trim_end_matches('/'), site.name),
    })
}

async fn deployments(site: &Site, limit: u64) -> laravel::Result<Vec<Value>> {
    let deployments = Deployment::query()
        .filter(Deployment::site_id.eq(site.id))
        .order_by(Deployment::id.desc())
        .limit(limit)
        .get()
        .await?;

    Ok(deployments.iter().map(|deployment| summary(deployment, None)).collect())
}

async fn deployment(site: &Site, id: u64) -> laravel::Result<Result<Value, String>> {
    let found = Deployment::query()
        .filter(Deployment::site_id.eq(site.id))
        .filter(Deployment::id.eq(id))
        .first()
        .await?;

    Ok(match found {
        Some(deployment) => Ok(summary(
            &deployment,
            Some(output_end(deployment.output.as_deref().unwrap_or_default())),
        )),
        None => Err(format!("This Site has no Deployment {id}.")),
    })
}

fn summary(deployment: &Deployment, output: Option<&str>) -> Value {
    let mut summary = json!({
        "id": deployment.id,
        "kind": deployment.kind,
        "trigger": deployment.trigger,
        "status": deployment.status,
        "build_tag": deployment.build_tag,
        "commit": deployment.commit,
        "release": deployment.release,
        "started_at": deployment.started_at,
        "finished_at": deployment.finished_at,
    });
    if let Some(output) = output {
        summary["output"] = json!(output);
    }

    summary
}

/// The end of a Deployment's output, at most `MAX_OUTPUT_CHARS` characters.
fn output_end(output: &str) -> &str {
    match output.char_indices().rev().nth(MAX_OUTPUT_CHARS - 1) {
        Some((start, _)) => &output[start..],
        None => output,
    }
}

async fn read_logs(site: &Site, lines: u64) -> laravel::Result<Result<Value, String>> {
    let result = Process::new([
        "sudo",
        "-n",
        "/opt/cwh3/bin/cwh3-site-logs",
        &site.name,
        &lines.to_string(),
    ])
    .timeout(30.seconds())
    .run()
    .await?;
    if result.failed() {
        return Ok(Err("The server didn't hand over the logs just now.".to_owned()));
    }

    Ok(Ok(json!({ "entries": site_logs::entries(&result.output()) })))
}

async fn env_names(site: &Site) -> laravel::Result<Result<Value, String>> {
    let result = Process::new(["sudo", "-n", "/opt/cwh3/bin/cwh3-site-env", &site.name, "show"])
        .run()
        .await?;
    if result.failed() {
        return Ok(Err("The server didn't hand over the .env just now.".to_owned()));
    }
    // Only the names leave this function: the values are secrets.
    let names: Vec<String> = site_environment::parse(&result.output())
        .map(|settings| settings.into_iter().map(|(name, _)| name).collect())
        .unwrap_or_default();

    Ok(Ok(json!({ "names": names })))
}

async fn database_schema(site: &Site) -> laravel::Result<Result<Value, String>> {
    if site.is_console() {
        return Ok(Err("The Console's database isn't shown.".to_owned()));
    }
    let result = Process::new(["sudo", "-n", "/opt/cwh3/bin/cwh3-site-database", &site.name, "schema"])
        .run()
        .await?;

    Ok(
        match result
            .successful()
            .then(|| site_database::tables(&result.output()))
            .flatten()
        {
            Some(tables) => Ok(json!({ "tables": tables })),
            None => Err("The server didn't hand over the schema just now.".to_owned()),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_only_reads() {
        for tool in definitions() {
            assert_eq!(tool["annotations"]["readOnlyHint"], true, "{}", tool["name"]);
            assert!(exists(tool["name"].as_str().unwrap()));
        }
        assert!(!exists("deploy"));
    }

    #[test]
    fn a_long_output_keeps_its_end() {
        let output = format!("{}the reason", "x".repeat(MAX_OUTPUT_CHARS));
        let end = output_end(&output);
        assert_eq!(end.chars().count(), MAX_OUTPUT_CHARS);
        assert!(end.ends_with("the reason"));
        assert_eq!(output_end("short"), "short");
    }
}
