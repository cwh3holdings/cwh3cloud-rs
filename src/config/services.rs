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

/// The Shared Server's public IPv4 address. Left empty, the Console uses whatever its own
/// domain resolves to.
#[derive(Debug, Clone, Section)]
pub struct SharedServer {
    #[env("SHARED_SERVER_IP")]
    pub ip: Option<String>,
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
