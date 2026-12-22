use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;

use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel::http::client;
use serde_json::json;

/// The secret the tests' GitHub App signs its webhook deliveries with.
pub const GITHUB_WEBHOOK_SECRET: &str = "test-webhook-secret";

/// Create a fresh application for tests, reading `.env.testing` or `.env` with the overrides below.
pub fn create() -> Application {
    configure().create()
}

pub fn configure() -> ApplicationBuilder {
    crate::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("APP_ENV", "testing"),
            ("APP_DEBUG", "true"),
            ("BCRYPT_ROUNDS", "4"),
            ("BROADCAST_CONNECTION", "discard"),
            ("CACHE_STORE", "memory"),
            ("FEATURE_STORE", "memory"),
            ("GITHUB_APP_CLIENT_ID", "Iv1.test"),
            ("GITHUB_APP_PRIVATE_KEY_PATH", github_app_key()),
            ("GITHUB_WEBHOOK_SECRET", GITHUB_WEBHOOK_SECRET),
            ("INERTIA_SSR", "false"),
            ("MAIL_MAILER", "log"),
            ("OTEL_SDK_DISABLED", "true"),
            ("QUEUE_CONNECTION", "sync"),
            ("SEARCH_ENGINE", "database"),
            ("SESSION_DRIVER", "memory"),
            ("SMS_SENDER", "log"),
            ("WORKFLOW_STORE", "memory"),
        ])
        .refresh_database()
}

/// Fakes the GitHub App's own API calls: it is installed on every repository and hands out
/// tokens. Add a test's own responses after these.
pub fn fake_github() -> client::HttpFake {
    client::fake()
        .with("api.github.com/repos/*/installation", json!({ "id": 1 }))
        .with(
            "api.github.com/app/installations/*/access_tokens",
            json!({ "token": "ghs_test" }),
        )
        .with(
            "api.github.com/app",
            json!({ "html_url": "https://github.com/apps/test-console" }),
        )
}

/// GitHub as the Create a Site form sees it, with the repository holding a Laravel PHP app, a Laravel
/// Rust app, both or neither.
pub fn fake_repository(has_php: bool, has_rust: bool) -> client::HttpFake {
    let file = |is_there: bool, content: &str| {
        if is_there {
            client::response().body(content.to_owned())
        } else {
            client::response().status(404)
        }
    };

    fake_github()
        .with(
            "api.github.com/repos/*/contents/composer.json*",
            file(has_php, r#"{"require":{"laravel/framework":"^13.0"}}"#),
        )
        .with(
            "api.github.com/repos/*/contents/Cargo.toml*",
            file(has_rust, "[dependencies]\nlaravel-rust = \"=0.3.0\"\n"),
        )
}

/// A throwaway private key for the tests' GitHub App, in the PKCS#1 form GitHub hands out, made with
/// OpenSSL the first time it's needed so no key is ever kept in the repository.
pub fn github_app_key() -> &'static str {
    static PATH: OnceLock<String> = OnceLock::new();
    PATH.get_or_init(|| {
        let path = std::env::temp_dir().join("cwh3-console-test-github-app-pkcs1.pem");
        if !path.exists() {
            // Written beside it first, so test binaries running at once never read half a key.
            let partial = PathBuf::from(format!("{}.{}", path.display(), std::process::id()));
            let status = Command::new("openssl")
                .args(["genrsa", "-traditional", "-out"])
                .arg(&partial)
                .arg("2048")
                .status()
                .expect("Running openssl to make the tests' GitHub App key failed.");
            assert!(status.success(), "openssl couldn't make the tests' GitHub App key.");
            std::fs::rename(&partial, &path).expect("Saving the tests' GitHub App key failed.");
        }
        path.display().to_string()
    })
}

/// The `X-Hub-Signature-256` header GitHub would send with `payload`, signed with the tests' secret.
pub fn github_signature(payload: &[u8]) -> String {
    use crate::support::aws::{hex, hmac};

    format!("sha256={}", hex(&hmac(GITHUB_WEBHOOK_SECRET.as_bytes(), payload)))
}
