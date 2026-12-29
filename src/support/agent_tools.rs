//! The tools the Console's MCP server offers agents. An Agent Token belongs to one Site, so its
//! tools answer about that Site only. An app the owner approved in the browser (OAuth) reads every
//! Site, and names the Site in each call. None of the tools changes anything.

use std::convert::Infallible;

use laravel::prelude::*;
use laravel::process::Process;
use laravel::task;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use crate::models::{Deployment, SetupStatus, Site};
use crate::support::{
    alerts, background, caddy, domain_progress, server_updates, shared_server, site_access_log, site_database,
    site_environment, site_inspect, site_log_files, site_logs,
};

/// What the server tells an agent when it connects to one Site.
pub fn instructions(site: &Site) -> String {
    format!(
        "CWH3 Cloud hosts this Site: a {} app on a shared Ubuntu server (Postgres 16, Caddy), {INSTRUCTIONS}",
        site.kind.label()
    )
}

const INSTRUCTIONS: &str = "managed from the CWH3 Cloud Console. This server answers questions \
about this one Site only, and only reads: it can't change, deploy or set up anything.

- get-site: the Site's Domains, GitHub repository and branch, its live Release, whether it answers, \
and which optional Services (Queue, Scheduler, Realtime, Storage, CDN, Email) are set up.
- list-deployments and get-deployment: recent Deployments, and the full output of one, such as why it failed.
- read-logs: the newest entries the Site's web process, queue worker and scheduler wrote, or, for a \
Laravel PHP Site, those in its log files.
- get-requests: what the web server answered over the last hour or day, per Domain: 4xx and 5xx \
counts, failing paths and the slowest paths.
- list-failed-jobs: the newest failed queue jobs, with their job and error.
- get-migrations: which migrations have run on the live database, and which are pending.
- list-env-names: the names (never the values) of the settings in the Site's .env.
- get-database-schema: the tables and columns in the Site's database (never its rows).
- list-backups: the Site's database Backups, newest first.
- get-server-status: the Site's queue (whether its worker runs, jobs waiting and failed) and whether \
the shared server it runs on is healthy.

To change anything, such as deploying or editing the .env, ask the person you work for to do it \
from the Site's page in the Console (the console_url in get-site).";

/// What the server tells an app the owner approved in the browser, which reads every Site.
pub const SERVER_INSTRUCTIONS: &str = "CWH3 Cloud runs every Site on one shared Ubuntu server \
(Postgres 16, Caddy), managed from the CWH3 Cloud Console. The owner approved read-only access to \
every Site: this server only reads, and can't change, deploy or set up anything. A Site is a \
Laravel Rust app or a Laravel PHP app; its kind says which.

- list-sites: every Site with its kind, main Domain, live Release, last Deployment and whether it answers.
- get-certificates: every Domain with the certificate Caddy serves for it, the last error Caddy logged, and the Console's last answer when Caddy asked whether it may get one.
- get-server-status: whether the shared server is healthy: its services, memory, disk and load. \
Give a Site's name to also get its queue: whether its worker runs, jobs waiting and failed.
- get-site (with its Services), list-deployments, get-deployment, read-logs, get-requests, \
list-failed-jobs, get-migrations, list-env-names (names only, never values), get-database-schema \
(tables only, never rows) and list-backups each take the Site's name, from list-sites.

To change anything, such as deploying or editing a .env, ask the person you work for to do it \
from the Console.";

/// Which Sites a call may read.
pub enum Scope {
    /// One Site, for an Agent Token.
    Site(Box<Site>),
    /// Every Site, for an app the owner approved in the browser.
    Server,
}

/// The most log lines an agent can ask for at once.
const MAX_LOG_LINES: u64 = 2000;
/// The `file` that reads a PHP Site's journal, as a Rust Site's is read.
const JOURNAL: &str = "journal";
/// An entry of a log file is cut to this many characters, so one stack trace can't crowd out the rest.
const MAX_ENTRY_CHARS: usize = 8000;
/// A Deployment's output is cut to its last this many characters, which hold why it failed.
const MAX_OUTPUT_CHARS: usize = 20_000;

/// Every tool, as `tools/list` describes it. A `server_wide` caller reads every Site, so each
/// tool about one Site also takes that Site's name, and two more tools list them all.
pub fn definitions(server_wide: bool) -> Vec<Value> {
    let tool = |name: &str, title: &str, description: &str, mut properties: Value, required: &[&str]| {
        let mut required: Vec<&str> = required.to_vec();
        if server_wide {
            properties["site"] = json!({ "type": "string", "description": "The Site's name, from list-sites." });
            // The shared server's health needs no Site; naming one adds its queue.
            if name != "get-server-status" {
                required.insert(0, "site");
            }
        }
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

    let mut tools = vec![
        tool(
            "get-site",
            "Get the Site",
            "What the Site runs (kind: rust or php), its Domains, GitHub repository and branch, its live Release and commit, whether auto-deploy is on, whether it answers on /up on the server, since when it is in maintenance mode if it is (visitors see a maintenance page while the app runs, and its jobs wait), where each Domain is on its way to answering /up over HTTPS (stage, tone: progress, attention, error or ok, what is happening or wrong in words, status and time), its page in the Console, and which optional Services (Queue, Scheduler, Realtime, Storage, CDN, Email) are set up, with their bucket and domains, when the scheduler last ran and its exit code, and which of its packages have known security holes (security_updates, null until the first check).",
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
            "The newest entries the Site's web process, queue worker and scheduler wrote, newest first. A Rust Site writes them all to the server's journal. A PHP Site's app logs warnings and errors to one Laravel file per day, such as laravel-2026-12-22.log, with their stack traces, and PHP itself to php-fpm.log: without a file, this reads the one written to last, and it lists the files there are.",
            json!({
                "file": { "type": "string", "description": "PHP Sites only: a log file's name, from the files this tool lists, or \"journal\" for what PHP-FPM, the queue worker and the scheduler printed." },
                "level": { "type": "string", "enum": ["all", "warning", "error"], "default": "all", "description": "\"warning\" for warnings and errors, \"error\" for errors only." },
                "search": { "type": "string", "description": "Only entries containing this text, ignoring case." },
                "limit": { "type": "integer", "minimum": 1, "maximum": 200, "description": "The most entries to give, newest first. 30 from a log file if left out." },
                "lines": { "type": "integer", "minimum": 1, "maximum": MAX_LOG_LINES, "description": "How many of the journal's lines to read, 200 if left out." },
            }),
            &[],
        ),
        tool(
            "get-requests",
            "Get the requests",
            "What the Site's web server (Caddy) answered over the last hour or day, from its access log: requests per Domain split into 2xx, 3xx, 4xx and 5xx, the failing paths with their status and count, and the slowest paths. It catches broken app calls that never reach the Site's own log, such as 404s and 419s. Paths leave out query strings.",
            json!({ "period": { "type": "string", "enum": ["hour", "day"], "default": "day", "description": "The last hour or the last day." } }),
            &[],
        ),
        tool(
            "list-failed-jobs",
            "List failed jobs",
            "The Site's newest failed queue jobs, newest first, from its failed_jobs table: the job's name, its queue, when it failed, and the start of its error. Use it to find out why queued email or other jobs failed.",
            json!({ "limit": { "type": "integer", "minimum": 1, "maximum": 50, "default": 20, "description": "The most failed jobs to give, newest first. 1 to 50." } }),
            &[],
        ),
        tool(
            "get-migrations",
            "Get the migrations",
            "Which migrations have run on the Site's live database, with their batch, compared with the migrations in its live Deployment: pending ones (in the code, not run) and ones that ran but are no longer in the code. Each Deployment runs migrate --force.",
            json!({}),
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
            "list-backups",
            "List the Backups",
            "The Site's database Backups, newest first: when each was taken (UTC), its size, whether it is in S3 or still on the server, and whether a Restore took it of the database as it was just before. One is taken every night; in S3 each is kept for 30 days, and until the backups bucket is set up the newest 7 stay on the server. The owner takes and restores Backups on the Site's Backups page in the Console; this tool can't.",
            json!({}),
            &[],
        ),
        tool(
            "get-server-status",
            "Get the server's status",
            "The Site's queue (whether it is on, its state in words, the worker's systemd state, QUEUE_CONNECTION in its .env, jobs waiting and failed; the worker runs only while there are jobs, so go by state: worker inactive is normal while the queue is on), and whether the shared server it runs on is healthy: its services, memory, disk and load.",
            json!({}),
            &[],
        ),
    ];

    if server_wide {
        let server_tool = |name: &str, title: &str, description: &str| {
            json!({
                "name": name,
                "title": title,
                "description": description,
                "inputSchema": { "type": "object", "properties": {}, "required": [], "additionalProperties": false },
                "annotations": { "readOnlyHint": true, "openWorldHint": false },
            })
        };
        tools.insert(
            0,
            server_tool(
                "list-sites",
                "List the Sites",
                "Every Site with its main Domain, GitHub repository, live Release, its last Deployment's status, whether it answers on /up, and since when it is offline if it was taken offline, and since when it is in maintenance mode (visitors see a maintenance page while the app runs, and its jobs wait).",
            ),
        );
        tools.push(server_tool(
            "get-certificates",
            "Get the certificates",
            "Every Domain of every Site with the TLS certificate Caddy serves for it, when it expires, when Caddy started on one it is getting now (getting_since), the last error Caddy logged trying to get one, and the Console's last answer (last_ask) when Caddy asked whether it may get one.",
        ));
    }

    tools
}

/// Whether a tool by this name exists for this kind of caller.
pub fn exists(name: &str, server_wide: bool) -> bool {
    definitions(server_wide).iter().any(|tool| tool["name"] == name)
}

/// Runs a tool. `Err` is a message for the agent, such as a Deployment that isn't found.
pub async fn call(scope: &Scope, name: &str, arguments: &Value) -> laravel::Result<Result<Value, String>> {
    match scope {
        Scope::Site(site) => call_for_site(site, name, arguments).await,
        Scope::Server => match name {
            "list-sites" => Ok(Ok(json!({ "sites": list_sites().await? }))),
            "get-certificates" => Ok(Ok(certificates().await?)),
            "get-server-status" if arguments.get("site").is_none_or(Value::is_null) => Ok(Ok(
                json!({ "server": shared_server::health().await, "alerts": alerts::open().await }),
            )),
            _ => {
                let Some(site_name) = arguments.get("site").and_then(Value::as_str) else {
                    return Ok(Err("Give the Site's name, from list-sites.".to_owned()));
                };
                match Site::query().filter(Site::name.eq(site_name)).first().await? {
                    Some(site) => call_for_site(&site, name, arguments).await,
                    None => Ok(Err(format!(
                        "There is no Site named {site_name}. list-sites has them all."
                    ))),
                }
            }
        },
    }
}

/// Runs a tool about one Site.
async fn call_for_site(site: &Site, name: &str, arguments: &Value) -> laravel::Result<Result<Value, String>> {
    Ok(match name {
        "get-site" => Ok(get_site(site).await?),
        "list-deployments" => {
            let limit = number(arguments, "limit", 10, 50)?;
            Ok(json!({ "deployments": deployments(site, limit).await? }))
        }
        "get-deployment" => match arguments.get("id").and_then(Value::as_u64) {
            Some(id) => deployment(site, id).await?,
            None => Err("Give the Deployment's id, from list-deployments.".to_owned()),
        },
        "read-logs" => read_logs(site, arguments).await?,
        "get-requests" => match arguments.get("period") {
            None | Some(Value::Null) => requests(site, Period::Day).await?,
            Some(period) if period == "day" => requests(site, Period::Day).await?,
            Some(period) if period == "hour" => requests(site, Period::Hour).await?,
            Some(_) => Err("period must be \"hour\" or \"day\".".to_owned()),
        },
        "list-failed-jobs" => match arguments.get("limit") {
            None | Some(Value::Null) => failed_jobs(site, 20).await?,
            Some(limit) => match limit.as_u64().filter(|limit| (1..=50).contains(limit)) {
                Some(limit) => failed_jobs(site, limit).await?,
                None => Err("limit must be a whole number from 1 to 50.".to_owned()),
            },
        },
        "get-migrations" => migrations(site).await?,
        "list-env-names" => env_names(site).await?,
        "get-database-schema" => database_schema(site).await?,
        "list-backups" => backups(site).await?,
        "get-server-status" => Ok(json!({
            "site": { "queue": site_queue(site).await? },
            "server": shared_server::health().await,
            "alerts": alerts::open().await,
        })),
        _ => Err(format!("There is no tool named {name}.")),
    })
}

async fn list_sites() -> laravel::Result<Vec<Value>> {
    let sites = Site::query().order_by(Site::name).get().await?;

    // Each /up check can take up to two seconds, so they run side by side. They stay in this
    // task because the HTTP client needs the application context, which a Tokio task loses.
    let answers = task::map(&sites, sites.len().max(1), async |site| {
        Ok::<_, Infallible>(shared_server::site_response_ms(site.port).await)
    })
    .await
    .unwrap_or_else(|never| match never {});

    let mut rows = Vec::with_capacity(sites.len());
    for (site, response_ms) in sites.iter().zip(answers) {
        let last = Deployment::query()
            .filter(Deployment::site_id.eq(site.id))
            .order_by(Deployment::id.desc())
            .first()
            .await?;
        rows.push(json!({
            "name": site.name,
            "kind": site.kind,
            "main_domain": site.domain,
            "repository": site.repository,
            "branch": site.branch,
            "auto_deploy": site.auto_deploy,
            "live_release": site.live_release,
            "deployed_at": site.deployed_at,
            "offline_since": site.offline_at,
            "maintenance_since": site.maintenance_at,
            "last_deployment": last.as_ref().map(|deployment| summary(deployment, None)),
            "answers_up": response_ms.is_some(),
            "response_ms": response_ms,
        }));
    }

    Ok(rows)
}

async fn certificates() -> laravel::Result<Value> {
    let running = shared_server::unit_status("caddy.service")
        .await
        .is_some_and(|service| service.state == "active");

    Ok(json!({
        "caddy_running": running,
        "domains": caddy::domains(running).await?,
    }))
}

/// A whole-number argument, the default when it's left out, never above `max`.
fn number(arguments: &Value, key: &str, default: u64, max: u64) -> laravel::Result<u64> {
    Ok(arguments
        .get(key)
        .and_then(Value::as_u64)
        .unwrap_or(default)
        .clamp(1, max))
}

async fn get_site(site: &Site) -> laravel::Result<Value> {
    let response_ms = shared_server::site_response_ms(site.port).await;
    let over_https = domain_progress::of(site).await?;
    let services = services(site).await?;

    Ok(json!({
        "name": site.name,
        "kind": site.kind,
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
        "offline_since": site.offline_at,
        "maintenance_since": site.maintenance_at,
        "answers_up": response_ms.is_some(),
        "response_ms": response_ms,
        "domains_over_https": over_https,
        "security_updates": site.package_check.as_ref().map(|check| check.0.for_agents()),
        "console_url": format!("{}/sites/{}", laravel::config().app.url.trim_end_matches('/'), site.name),
        "services": services,
    }))
}

/// Which optional Services the Site has, as PHP's get-site gives them. The queue worker and the
/// scheduler are switched on the Shared Server, so their state is read from it.
async fn services(site: &Site) -> laravel::Result<Value> {
    let (queue, scheduler, schedule, realtime) = if site.is_console() {
        (
            "the Console has its own queue worker".to_owned(),
            "the Console checks for alerts every minute".to_owned(),
            None,
            None,
        )
    } else {
        let schedule = background::schedule(site).await?;
        (
            on_or_off(background::queue(site).await?.map(|queue| queue.enabled)),
            on_or_off(schedule.as_ref().map(|schedule| schedule.enabled)),
            schedule,
            background::realtime(site).await?,
        )
    };

    Ok(json!({
        "queue": {
            "state": queue,
            "note": "A database queue (QUEUE_CONNECTION=database). When on, a worker runs whenever there are jobs.",
        },
        "scheduler": {
            "state": scheduler,
            "last_run": schedule.as_ref().and_then(|schedule| schedule.last_run),
            "last_exit_code": schedule.as_ref().and_then(|schedule| schedule.last_exit),
            "note": "When on, the server runs the app's schedule:run as the Site at the start of every minute. last_run is when the last one started (UTC); an exit code other than 0 means a task failed, and read-logs shows why.",
        },
        "realtime": {
            "state": if site.is_console() {
                "the Console broadcasts nothing".to_owned()
            } else {
                on_or_off(realtime.as_ref().map(|realtime| realtime.enabled))
            },
            "server": realtime.as_ref().map(|realtime| &realtime.state),
            "host": realtime.as_ref().and_then(|realtime| realtime.host.as_ref()),
            "app_key": realtime.as_ref().and_then(|realtime| realtime.key.as_ref()),
            "connections": realtime.as_ref().and_then(|realtime| realtime.connections),
            "note": "Laravel Reverb, shared by every Site, for live updates. Clients connect to wss://<host>/app/<app_key>; the key isn't secret. The server stops while no Site has it on.",
        },
        "storage": {
            "state": setup_state(site.storage_status),
            "bucket": site.storage_bucket,
            "note": "A private S3 bucket of its own; files under public/ can be served by the CDN.",
        },
        "cdn": {
            "state": setup_state(site.cdn_status),
            "domain": site.cdn_domain,
            "note": "CloudFront in front of the public/ folder of the Site's bucket. Needs Storage first.",
        },
        "email": {
            "state": setup_state(site.email_status),
            "default_from_domain": site.email_domains.0.first(),
            "from_domains": site.email_domains.0,
            "note": "Sends through Amazon SES from the domains listed.",
        },
    }))
}

/// A switch read from the Shared Server, in words an agent reads easily.
fn on_or_off(enabled: Option<bool>) -> String {
    match enabled {
        Some(true) => "on",
        Some(false) => "off",
        None => "the server couldn't say just now",
    }
    .to_owned()
}

/// How far a Service's setup has got, in words an agent reads easily.
fn setup_state(status: Option<SetupStatus>) -> &'static str {
    match status {
        None => "not set up",
        Some(SetupStatus::Succeeded) => "set up",
        Some(SetupStatus::Failed) => "setup failed",
        Some(SetupStatus::Queued | SetupStatus::Running) => "setting up",
    }
}

/// The Site's queue, as PHP's get-server-status gives it. `None` for the Console, as in PHP.
async fn site_queue(site: &Site) -> laravel::Result<Value> {
    if site.is_console() {
        return Ok(Value::Null);
    }

    Ok(match background::queue(site).await? {
        Some(queue) => json!({
            "on": queue.enabled,
            "state": if queue.enabled && site.is_in_maintenance() {
                "Paused: the Site is in maintenance mode, so jobs wait until that is turned off."
            } else {
                queue.describe(server_updates::is_updating().await)
            },
            "worker": queue.worker,
            "queue_connection_in_env": queue.connection,
            "jobs_waiting": queue.waiting,
            "jobs_failed": queue.failed,
        }),
        None => json!({ "error": "The server couldn't report the queue just now." }),
    })
}

async fn backups(site: &Site) -> laravel::Result<Result<Value, String>> {
    if site.is_console() {
        return Ok(Err("The Console's Backups aren't shown.".to_owned()));
    }
    let result = Process::new(["sudo", "-n", site_database::SCRIPT, &site.name, "backups"])
        .timeout(30.seconds())
        .run()
        .await?;
    if result.failed() {
        return Ok(Err(
            "The server couldn't list the Site's Backups. Try again in a moment.".to_owned(),
        ));
    }

    let backups: Vec<Value> = site_database::backups(&result.output())
        .iter()
        .map(|backup| {
            json!({
                "name": backup.name,
                "taken_at": backup.taken_at,
                "bytes": backup.size,
                "before_restore": backup.before_restore,
                "in_s3": backup.in_s3,
            })
        })
        .collect();

    Ok(Ok(json!({ "backups": backups })))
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

/// Which entries an agent asked for.
struct LogFilter {
    level: String,
    search: String,
    limit: Option<usize>,
}

impl LogFilter {
    fn from(arguments: &Value) -> Result<Self, String> {
        let level = match &arguments["level"] {
            Value::Null => "all",
            Value::String(level) if ["all", "warning", "error"].contains(&level.as_str()) => level,
            _ => return Err("level must be \"all\", \"warning\" (warnings and errors) or \"error\".".to_owned()),
        };
        let limit = match &arguments["limit"] {
            Value::Null => None,
            limit => match limit.as_u64().filter(|limit| (1..=200).contains(limit)) {
                Some(limit) => Some(limit as usize),
                None => return Err("limit must be a whole number from 1 to 200.".to_owned()),
            },
        };

        Ok(Self {
            level: level.to_owned(),
            search: arguments["search"].as_str().unwrap_or_default().trim().to_lowercase(),
            limit,
        })
    }

    fn apply(&self, mut entries: Vec<site_logs::Entry>) -> Vec<site_logs::Entry> {
        entries.retain(|entry| {
            (self.level == "all" || site_log_files::is_at_least(entry.level, &self.level))
                && (self.search.is_empty() || entry.text.to_lowercase().contains(&self.search))
        });
        entries.truncate(self.limit.unwrap_or(usize::MAX));
        entries
    }
}

/// The journal, or, for a PHP Site unless it asks for the journal, one of its log files, as PHP's
/// read-logs gives them.
async fn read_logs(site: &Site, arguments: &Value) -> laravel::Result<Result<Value, String>> {
    let filter = match LogFilter::from(arguments) {
        Ok(filter) => filter,
        Err(message) => return Ok(Err(message)),
    };
    let file = arguments["file"].as_str().filter(|file| !file.is_empty());
    if site.is_php() && file != Some(JOURNAL) {
        return read_log_file(site, file, filter).await;
    }
    if file.is_some_and(|file| file != JOURNAL) {
        return Ok(Err(
            "This is a Rust Site, which has no log files: leave file out.".to_owned()
        ));
    }

    let lines = number(arguments, "lines", 200, MAX_LOG_LINES)?;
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

    Ok(Ok(
        json!({ "entries": filter.apply(site_logs::entries(&result.output())) }),
    ))
}

async fn read_log_file(site: &Site, name: Option<&str>, filter: LogFilter) -> laravel::Result<Result<Value, String>> {
    let Some(files) = site_log_files::list(site).await? else {
        return Ok(Err("The server didn't hand over the logs just now.".to_owned()));
    };
    // Only ever a file the server listed, never a path the agent made up.
    let file = match name {
        Some(name) => files.iter().find(|file| file.name == name),
        None => files.first(),
    };
    let listed: Vec<Value> = files
        .iter()
        .map(|file| json!({ "name": file.name, "bytes": file.size, "last_written_at": file.modified_at }))
        .collect();
    let Some(file) = file else {
        return Ok(match name {
            Some(name) if !files.is_empty() => {
                let names: Vec<&str> = files.iter().map(|file| file.name.as_str()).collect();
                Err(format!(
                    "There is no log file called {name}. The files are: {}, and journal.",
                    names.join(", ")
                ))
            }
            _ => Ok(json!({
                "files": [],
                "file": null,
                "entries": [],
                "note": "There are no log files yet. Laravel makes one the first time the Site logs something. file: \"journal\" reads what PHP-FPM, the queue worker and the scheduler printed.",
            })),
        });
    };

    let Some(entries) = site_log_files::read(site, file, site_log_files::FIRST_BYTES).await? else {
        return Ok(Err(format!(
            "The server couldn't read {}. Try again in a moment.",
            file.name
        )));
    };
    let filter = LogFilter {
        limit: filter.limit.or(Some(30)),
        ..filter
    };
    let mut entries = filter.apply(entries);
    for entry in &mut entries {
        if let Some((end, _)) = entry.text.char_indices().nth(MAX_ENTRY_CHARS) {
            entry.text.truncate(end);
            entry.text.push_str("\n[cut: the entry goes on]");
        }
    }
    let read = if file.size <= site_log_files::FIRST_BYTES {
        "the whole file".to_owned()
    } else {
        format!("the last {} bytes of the file", site_log_files::FIRST_BYTES)
    };

    Ok(Ok(
        json!({ "files": listed, "file": file.name, "read": read, "entries": entries }),
    ))
}

#[derive(Clone, Copy)]
enum Period {
    Hour,
    Day,
}

async fn requests(site: &Site, period: Period) -> laravel::Result<Result<Value, String>> {
    let result = inspect(site, &["access-log", &site_access_log::MAX_BYTES.to_string()]).await?;
    let Some(log) = result
        .successful()
        .then(|| site_access_log::parse(&result.output()))
        .flatten()
    else {
        return Ok(Err(
            "The server couldn't read the Site's access log. Try again in a moment.".to_owned(),
        ));
    };

    let (name, hours) = match period {
        Period::Hour => ("hour", 1),
        Period::Day => ("day", 24),
    };
    let since = Timestamp::now() - hours.hours();
    let requests = site_access_log::requests(&log.text);
    let summary = site_access_log::summary(&requests, since, 10);
    let is_whole_file = log.size <= site_access_log::MAX_BYTES;
    let covers_period = is_whole_file || requests.first().is_some_and(|request| request.time <= since);
    let note = if log.size == 0 {
        Some("Caddy hasn't written an access log for this Site yet.".to_owned())
    } else if !covers_period {
        Some(format!(
            "Busy period: only the requests since {} were read, the last {} bytes of the log.",
            summary.oldest_read.map(|time| time.to_string()).unwrap_or_default(),
            site_access_log::MAX_BYTES
        ))
    } else {
        None
    };

    let mut answer = json!({ "period": name, "since": since });
    if let (Some(answer), Value::Object(summary)) = (answer.as_object_mut(), json!(summary)) {
        answer.extend(summary);
    }
    answer["note"] = json!(note);

    Ok(Ok(answer))
}

async fn failed_jobs(site: &Site, limit: u64) -> laravel::Result<Result<Value, String>> {
    let result = inspect(site, &["failed-jobs", &limit.to_string()]).await?;

    Ok(
        match result
            .successful()
            .then(|| site_inspect::failed_jobs(&result.output()))
            .flatten()
        {
            Some(jobs) => {
                let note = match jobs.is_empty() {
                    true => "No failed jobs, or the Site has no failed_jobs table.",
                    false => "Errors are cut to their first 4,000 characters.",
                };
                Ok(json!({ "failed_jobs": jobs, "note": note }))
            }
            None => Err("The server couldn't read the Site's failed jobs. Try again in a moment.".to_owned()),
        },
    )
}

async fn migrations(site: &Site) -> laravel::Result<Result<Value, String>> {
    let result = inspect(site, &["migrations"]).await?;
    if result.failed() {
        return Ok(Err(
            "The server couldn't read the Site's migrations. Try again in a moment.".to_owned(),
        ));
    }
    let migrations = site_inspect::migrations(&result.output());
    let ran = migrations.ran.as_deref().unwrap_or_default();
    let pending: Vec<&String> = migrations
        .files
        .iter()
        .filter(|file| !ran.iter().any(|ran| &ran.migration == *file))
        .collect();
    let ran_without_file: Vec<&String> = ran
        .iter()
        .map(|ran| &ran.migration)
        .filter(|name| !migrations.files.contains(name))
        .collect();

    Ok(Ok(json!({
        "migrations_table": migrations.ran.is_some(),
        "ran": ran,
        "pending": pending,
        "ran_without_file": ran_without_file,
        "files_in_live_deployment": migrations.files.len(),
    })))
}

/// Runs `cwh3-site-inspect` for the Site, which only reads.
async fn inspect(site: &Site, arguments: &[&str]) -> laravel::Result<laravel::process::ProcessResult> {
    let mut command = vec!["sudo", "-n", "/opt/cwh3/bin/cwh3-site-inspect", &site.name];
    command.extend_from_slice(arguments);

    Process::new(command).timeout(90.seconds()).run().await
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
    let result = Process::new(["sudo", "-n", site_database::SCRIPT, &site.name, "schema"])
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
        for server_wide in [false, true] {
            for tool in definitions(server_wide) {
                assert_eq!(tool["annotations"]["readOnlyHint"], true, "{}", tool["name"]);
                assert!(exists(tool["name"].as_str().unwrap(), server_wide));
            }
            assert!(!exists("deploy", server_wide));
        }
    }

    #[test]
    fn only_a_server_wide_caller_lists_every_site() {
        assert!(!exists("list-sites", false));
        assert!(!exists("get-certificates", false));
        assert!(exists("list-sites", true));
        assert!(exists("get-certificates", true));
    }

    #[test]
    fn a_server_wide_caller_names_the_site() {
        let tools = definitions(true);
        let logs = tools.iter().find(|tool| tool["name"] == "read-logs").unwrap();
        assert_eq!(logs["inputSchema"]["required"][0], "site");
        let status = tools.iter().find(|tool| tool["name"] == "get-server-status").unwrap();
        assert_eq!(status["inputSchema"]["required"], json!([]));

        let site_tools = definitions(false);
        let logs = site_tools.iter().find(|tool| tool["name"] == "read-logs").unwrap();
        assert!(logs["inputSchema"]["properties"].get("site").is_none());
    }

    #[test]
    fn backups_are_listed_for_both_kinds_of_caller() {
        assert!(exists("list-backups", false));
        assert!(exists("list-backups", true));
        let tools = definitions(true);
        let backups = tools.iter().find(|tool| tool["name"] == "list-backups").unwrap();
        assert_eq!(backups["inputSchema"]["required"], json!(["site"]));
    }

    #[test]
    fn a_server_wide_caller_may_name_a_site_for_its_queue() {
        let tools = definitions(true);
        let status = tools.iter().find(|tool| tool["name"] == "get-server-status").unwrap();
        assert!(status["inputSchema"]["properties"].get("site").is_some());
        assert_eq!(status["inputSchema"]["required"], json!([]));
    }

    #[test]
    fn services_read_in_plain_words() {
        assert_eq!(setup_state(None), "not set up");
        assert_eq!(setup_state(Some(SetupStatus::Succeeded)), "set up");
        assert_eq!(setup_state(Some(SetupStatus::Failed)), "setup failed");
        assert_eq!(setup_state(Some(SetupStatus::Running)), "setting up");
        assert_eq!(on_or_off(Some(true)), "on");
        assert_eq!(on_or_off(Some(false)), "off");
        assert_eq!(on_or_off(None), "the server couldn't say just now");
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
