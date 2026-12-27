use laravel::config::Section;

#[derive(Debug, Clone, Section)]
pub struct Sentry {
    #[env("SENTRY_DSN")]
    pub dsn: Option<String>,
}

/// The Console's own AWS key, for adding DNS records for Sites' Domains in Route 53. Left
/// empty, the Console skips AWS and Domains need their DNS records added by hand.
#[derive(Debug, Clone, Section)]
pub struct Aws {
    #[env("AWS_ACCESS_KEY_ID")]
    pub key: Option<String>,
    #[env("AWS_SECRET_ACCESS_KEY")]
    pub secret: Option<String>,
}

/// How to reach the Shared Server. Left empty, the IP address is whatever the Console's own
/// domain resolves to. The SSH user and key are only shown on the dashboard, in the command
/// that logs into the server; the Console itself never uses them.
#[derive(Debug, Clone, Section)]
pub struct SharedServer {
    /// What marks the Console's things in AWS as its own (`support::console_name`).
    #[env("CONSOLE_NAME")]
    pub console_name: Option<String>,
    #[env("SHARED_SERVER_IP")]
    pub ip: Option<String>,
    #[env("SHARED_SERVER_SSH_USER", default = "ubuntu")]
    pub ssh_user: String,
    #[env("SHARED_SERVER_SSH_KEY", default = "~/.ssh/cwh3cloud.pem")]
    pub ssh_key: String,
    /// The CPU use, in percent, the server's plan can keep up for good, for the CPU alert.
    /// See <https://docs.aws.amazon.com/lightsail/latest/userguide/baseline-cpu-performance.html>.
    #[env("SHARED_SERVER_CPU_BASELINE", default = 10)]
    pub cpu_baseline: u32,
}

/// Where the alert checks keep what they found. It is a file, not a table, so that they still work
/// while Postgres is down.
#[derive(Debug, Clone, Section)]
pub struct Alerts {
    #[env("ALERTS_STATE_PATH", default = "storage/app/alerts.json")]
    pub state_path: String,
}

/// The Console's GitHub App, which reads Site repos' Builds and tells the Console about each push.
/// Left empty, Sites can't be created or deployed.
#[derive(Debug, Clone, Section)]
pub struct GitHub {
    #[env("GITHUB_APP_CLIENT_ID")]
    pub client_id: Option<String>,
    #[env("GITHUB_APP_PRIVATE_KEY_PATH")]
    pub private_key_path: Option<String>,
    #[env("GITHUB_WEBHOOK_SECRET")]
    pub webhook_secret: Option<String>,
}
