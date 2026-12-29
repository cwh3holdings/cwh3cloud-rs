pub mod agents;
pub mod alert_settings;
pub mod alerts;
pub mod auth;
pub mod auto_deploy;
pub mod backups;
pub mod caddy_ask;
pub mod cdn;
pub mod certificates;
pub mod commands;
pub mod console_name;
pub mod console_queue;
pub mod dashboard;
pub mod database;
pub mod database_data;
pub mod deployments;
pub mod domains;
pub mod email;
pub mod environment;
pub mod github_app;
pub mod github_webhook;
pub mod logs;
pub mod main_domain;
pub mod maintenance;
pub mod mcp;
pub mod oauth;
pub mod passkeys;
pub mod queue;
pub mod realtime;
pub mod scheduler;
pub mod security_updates;
pub mod server_caddy;
pub mod server_cpu;
pub mod server_memory;
pub mod server_packages;
pub mod server_postgres;
pub mod server_restart;
pub mod server_updates;
pub mod settings;
pub mod site_moves;
pub mod site_removals;
pub mod sites;
pub mod skills;
pub mod storage;

/// What a server script said: its last line of output when it worked, or the
/// fallback and its last line of errors when it didn't.
fn script_message(result: &laravel::process::ProcessResult, fallback: &str) -> String {
    let last_line = |text: &str| text.trim().lines().last().unwrap_or_default().to_owned();
    if result.successful() {
        return last_line(&result.output());
    }
    let reason = last_line(&result.error_output());
    tracing::error!(command = %result.command(), %reason, "server script failed");

    format!("{fallback} {reason}").trim_end().to_owned()
}
