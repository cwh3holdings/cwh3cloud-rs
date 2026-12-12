use laravel::http::client;
use laravel::inertia::{self, Page, props};
use laravel::model::create;
use laravel::prelude::*;
use laravel::process;
use laravel::validation::invalid;

use crate::models::Site;
use crate::support::shared_server;

/// Names the Shared Server keeps for itself, as in `server/lib/cwh3-site.sh`.
const RESERVED_NAMES: [&str; 10] = [
    "root", "postgres", "caddy", "www-data", "ubuntu", "admin", "console", "cwh3", "nobody", "sites",
];

#[laravel::input]
#[validate(authenticated)]
pub struct StoreSite {
    #[transform(lowercase)]
    #[validate(
        required,
        regex(r"\A[a-z][a-z0-9_]{1,30}\z")
            .message("Use 2 to 31 lowercase letters, numbers or underscores, starting with a letter."),
        unique(Site::name)
    )]
    name: String,
    #[validate(
        required,
        regex(r"\A[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+\z").message("Use owner/name, like example/my-app.")
    )]
    repository: String,
    #[validate(required, regex(r"\A[A-Za-z0-9._/-]{1,100}\z"))]
    branch: String,
    #[transform(lowercase)]
    #[validate(
        required,
        regex(r"\A([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,}\z")
            .message("Enter a domain like app.example.com, without https://."),
        unique(Site::domain)
    )]
    domain: String,
}

pub async fn create() -> Page {
    inertia::render("sites/Create", props! {})
}

pub async fn store(Valid(form): Valid<StoreSite>) -> laravel::Result<Redirect> {
    if RESERVED_NAMES.contains(&form.name.as_str()) {
        invalid!(name => "That name is used by the Shared Server. Pick another one.");
    }

    // Until the GitHub App is connected, Builds can only be downloaded from public repositories.
    let repository = client::get(format!("https://api.github.com/repos/{}", form.repository))
        .header("user-agent", "cwh3-console")
        .await;
    match repository {
        Ok(response) if response.status().is_success() => {}
        Ok(_) => invalid!(repository => "GitHub can't find that repository. For now it must be public."),
        Err(_) => invalid!(repository => "GitHub couldn't be reached. Try again in a minute."),
    }

    let result = process::run(["sudo", "-n", "/opt/cwh3/bin/cwh3-site-create", &form.name, &form.domain]).await?;
    let port = result.successful().then(|| parse_port(&result.output())).flatten();
    let Some(port) = port else {
        let reason = result.error_output().trim().lines().last().unwrap_or("").to_owned();
        tracing::error!(site = %form.name, %reason, "cwh3-site-create failed");
        invalid!(name => format!("The Shared Server couldn't create the Site. {reason}"));
    };

    let site = create!(Site {
        name: form.name,
        repository: form.repository,
        branch: form.branch,
        domain: form.domain,
        port,
    })
    .await?;

    Ok(redirect!(show, &site))
}

pub async fn show(site: Site) -> Page {
    inertia::render(
        "sites/Show",
        props! { site, server_ip => shared_server::public_ipv4().await },
    )
}

/// `cwh3-site-create` ends its output with `port=8101`.
fn parse_port(output: &str) -> Option<i32> {
    output
        .lines()
        .rev()
        .find_map(|line| line.trim().strip_prefix("port="))
        .and_then(|port| port.parse().ok())
}

#[cfg(test)]
mod tests {
    use super::parse_port;

    #[test]
    fn reads_the_port_the_script_printed() {
        assert_eq!(parse_port("Creating demo\nport=8102\n"), Some(8102));
        assert_eq!(parse_port("nothing useful"), None);
    }
}
