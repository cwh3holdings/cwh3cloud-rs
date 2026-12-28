//! Moving a Site here from another server in the same AWS account: asking its Console for the Site,
//! and checking that this server can take it.

use std::collections::HashMap;

use laravel::http::client;
use laravel::prelude::*;
use serde::{Deserialize, Serialize};

use crate::http::handlers::domains;
use crate::http::handlers::sites::{RESERVED_NAMES, repository_problem};
use crate::models::{Site, SiteKind, SiteMove};
use crate::support::aws::Aws;
use crate::support::{github, route53, server_packages, shared_server, site_environment};

/// Where a repository gets the workflow that publishes its Builds.
const BUILD_TEMPLATE: &str = "https://github.com/cwh3holdings/cwh3cloud-rs/tree/main/templates";

/// Free disk space to keep after a Site has moved in.
const SPARE_DISK_BYTES: u64 = 2 * 1024 * 1024 * 1024;

const MB: u64 = 1024 * 1024;

/// The token the other Console gives for a Move Code, and the Site it is for.
#[derive(Debug, Deserialize)]
pub struct Connected {
    pub token: String,
    pub site: String,
}

/// Asks another Console for the Site its Move Code is for. `Err` holds the reason it refused.
///
/// The request proves which AWS account this Console belongs to with a signature that only that
/// Console can use, and that says nothing else. No key is sent.
pub async fn connect(console: &str, code: &str) -> Result<Connected, String> {
    let aws =
        Aws::from_config().ok_or("This Console has no AWS key yet, so it can't show which AWS account it's in.")?;
    let server = shared_server::console_domain().ok_or("This Console doesn't know its own domain (APP_URL).")?;
    let proof = aws.identity_proof(&[("x-cwh3-move-from", console), ("x-cwh3-move-to", &server)]);

    let response = client::post(format!("https://{console}/moves/connect"))
        .accept_json()
        .timeout(30.seconds())
        .json(serde_json::json!({
            "code": code,
            "server": server,
            "authorization": proof.authorization,
            "amz_date": proof.amz_date,
        }))
        .await
        .map_err(|_| format!("{console} couldn't be reached. Check the address."))?;
    if response.successful() {
        return response
            .json()
            .map_err(|_| format!("{console} answered, but not as a CWH3 Cloud Console."));
    }

    Err(refusal(console, &response))
}

/// The other Console's own reason, when it gave one. A Console that can't move Sites yet has no such
/// page, and answers 404 without a word about a move code.
fn refusal(console: &str, response: &client::Response) -> String {
    #[derive(Deserialize)]
    struct Reason {
        message: String,
    }

    let reason = response
        .json::<Reason>()
        .map(|reason| reason.message)
        .unwrap_or_default();
    if response.status() == 404 && !reason.contains("move code") {
        return format!("{console} can't move Sites. Check the address, or update that Console first.");
    }
    if reason.is_empty() {
        return format!("{console} answered with an error ({}).", response.status());
    }

    reason.chars().take(300).collect()
}

/// What the other Console says about the Site. It holds no secrets.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Facts {
    pub name: String,
    pub kind: SiteKind,
    pub domains: Vec<String>,
    #[serde(default)]
    pub redirect_domains: Vec<String>,
    pub repository: String,
    pub branch: String,
    /// The commit that is live there, when that Console knows it.
    pub live_commit: Option<String>,
    pub database_bytes: Option<u64>,
    #[serde(default)]
    pub server_packages: Vec<String>,
    #[serde(default)]
    pub auto_deploy: bool,
    #[serde(default)]
    pub queue_enabled: bool,
    #[serde(default)]
    pub scheduler_enabled: bool,
    #[serde(default)]
    pub realtime_enabled: bool,
    /// What the Site has in AWS, which stays where it is.
    #[serde(default)]
    pub email_domains: Vec<String>,
    pub storage_bucket: Option<String>,
    pub cdn_domain: Option<String>,
    pub cdn_certificate_arn: Option<String>,
    pub cdn_distribution_id: Option<String>,
    pub cdn_distribution_domain: Option<String>,
}

/// What the other server does with the Site's visitors while it is switched over.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OtherSide {
    /// They see that the Site is back in a minute.
    Paused,
    /// They are passed on to this server.
    Forwarding,
}

/// Where the move stands on the other Console.
#[derive(Debug)]
pub enum Answer {
    /// Nobody approved this server there yet.
    Waiting,
    Approved {
        facts: Box<Facts>,
        /// Whether the Site may be copied, with its `.env` and data.
        may_copy: bool,
        /// `None` while the Site runs there as usual.
        switch: Option<OtherSide>,
        /// Why the other Console's last step of switching failed.
        switch_error: Option<String>,
        /// Whether that Console knows how to switch a Site over at all.
        can_switch: bool,
    },
    /// It was cancelled there, or ran out.
    Ended,
    Unreachable,
}

pub async fn ask(site_move: &SiteMove) -> Answer {
    #[derive(Deserialize)]
    #[serde(tag = "status", rename_all = "snake_case")]
    enum Reply {
        Waiting,
        Approved {
            site: Box<Facts>,
            #[serde(default)]
            may_copy: bool,
            /// Missing from a Console that can't switch yet, and null while the Site runs as usual.
            #[serde(default, deserialize_with = "present")]
            switch: Option<Option<OtherSide>>,
            switch_error: Option<String>,
        },
    }

    fn present<'de, D: serde::Deserializer<'de>>(value: D) -> Result<Option<Option<OtherSide>>, D::Error> {
        Option::deserialize(value).map(Some)
    }

    let response = client::get(format!("https://{}/moves/site", site_move.from_console))
        .accept_json()
        .token(&*site_move.token)
        .timeout(30.seconds())
        .await;
    match response {
        Ok(response) if response.status() == 401 => Answer::Ended,
        Ok(response) if response.successful() => match response.json::<Reply>() {
            Ok(Reply::Waiting) => Answer::Waiting,
            Ok(Reply::Approved {
                site,
                may_copy,
                switch,
                switch_error,
            }) if site.name == site_move.site_name => Answer::Approved {
                facts: site,
                may_copy,
                can_switch: switch.is_some(),
                switch: switch.flatten(),
                switch_error,
            },
            Ok(_) | Err(_) => Answer::Unreachable,
        },
        _ => Answer::Unreachable,
    }
}

/// What the other Console hands over once its copy is ready. All of it is secret, so it has no
/// `Debug` and is never stored or logged.
#[derive(Deserialize)]
pub struct Handover {
    pub links: Links,
    pub env: String,
}

/// Download links to the copy in S3, which work for an hour.
#[derive(Deserialize)]
pub struct Links {
    pub database: String,
    pub files: String,
}

/// Asks the other Console to make a fresh copy of the Site. For the `last` one it pauses the Site
/// first, so nothing changes there any more. `Err` holds the reason it refused.
pub async fn start_handover(site_move: &SiteMove, last: bool) -> Result<(), String> {
    post(site_move, "copy", serde_json::json!({ "last": last })).await
}

/// Asks the other Console to pass the visitors that still come there on to this server.
pub async fn start_forwarding(site_move: &SiteMove, ip: &str) -> Result<(), String> {
    post(site_move, "forward", serde_json::json!({ "ip": ip })).await
}

/// Asks the other Console to put the Site back online there.
pub async fn resume(site_move: &SiteMove) -> Result<(), String> {
    post(site_move, "resume", serde_json::json!({})).await
}

async fn post(site_move: &SiteMove, action: &str, body: serde_json::Value) -> Result<(), String> {
    let console = &site_move.from_console;
    let response = client::post(format!("https://{console}/moves/{action}"))
        .accept_json()
        .token(&*site_move.token)
        .timeout(30.seconds())
        .json(body)
        .await
        .map_err(|_| format!("{console} couldn't be reached."))?;
    if response.successful() {
        return Ok(());
    }

    Err(refusal(console, &response))
}

/// The copy the other Console made, or `None` while it is being made.
pub async fn handover(site_move: &SiteMove) -> Result<Option<Handover>, String> {
    #[derive(Deserialize)]
    struct Reply {
        status: Option<String>,
        output: Option<String>,
        #[serde(flatten)]
        handover: Option<Handover>,
    }

    let console = &site_move.from_console;
    let response = client::get(format!("https://{console}/moves/copy"))
        .accept_json()
        .token(&*site_move.token)
        .timeout(90.seconds())
        .await
        .map_err(|_| format!("{console} couldn't be reached."))?;
    if !response.successful() {
        return Err(refusal(console, &response));
    }
    // Without the parser's error, which may quote what it read.
    let reply: Reply = response
        .json()
        .map_err(|_| format!("{console} answered with something this Console can't read."))?;

    match (reply.status.as_deref(), reply.handover) {
        (Some("queued" | "running"), _) => Ok(None),
        (Some("succeeded"), Some(handover)) => Ok(Some(handover)),
        _ => Err(
            format!("{console} couldn't make the copy. {}", reply.output.unwrap_or_default())
                .trim()
                .to_owned(),
        ),
    }
}

/// The Site's `.env` from the other server with this server's database settings: the Site connects
/// over the Unix socket as its own user, without a password (`cwh3-site-create`).
pub fn env_for_this_server(env: &str, site: &str) -> String {
    let mut env = site_environment::normalize(env);
    // Laravel lets either of these win over the settings below.
    for key in ["DB_URL", "DATABASE_URL"] {
        if site_environment::parse(&env).is_ok_and(|settings| settings.iter().any(|(name, _)| name == key)) {
            env = site_environment::set_value(&env, key, "");
        }
    }
    for (key, value) in [
        ("DB_CONNECTION", "pgsql"),
        ("DB_HOST", "/var/run/postgresql"),
        ("DB_PORT", "5432"),
        ("DB_DATABASE", site),
        ("DB_USERNAME", site),
        ("DB_PASSWORD", ""),
    ] {
        env = site_environment::set_value(&env, key, value);
    }

    env
}

/// Whether the Site's Domains can be switched over in Route 53, and the address they have now.
/// `Err` holds what stands in the way.
///
/// Every Domain has to have one plain A record with the same address, so putting it back is always
/// possible. An extra Domain without any record isn't in use, and is left as it is.
pub async fn old_address(aws: &Aws, facts: &Facts) -> Result<String, String> {
    let Some(main) = facts.domains.first() else {
        return Err("The Site has no Domain.".to_owned());
    };
    let address = route53::address_of(aws, main)
        .await?
        .ok_or_else(|| format!("{main} has no A record in Route 53."))?;
    for domain in facts.domains.iter().skip(1).chain(&facts.redirect_domains) {
        if let Some(other) = route53::address_of(aws, domain).await?
            && other != address
        {
            return Err(format!(
                "{domain} points at {other} and {main} at {address}. Point both at the same server first."
            ));
        }
    }

    Ok(address)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckState {
    Ok,
    /// Worth knowing, but it doesn't stop the move.
    Note,
    /// Has to be fixed before the Site can move.
    Problem,
}

/// One thing that has to be right before the Site can move here.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Check {
    pub label: &'static str,
    pub state: CheckState,
    pub detail: String,
    pub link: Option<&'static str>,
}

impl Check {
    fn new(label: &'static str, state: CheckState, detail: impl Into<String>) -> Self {
        Self {
            label,
            state,
            detail: detail.into(),
            link: None,
        }
    }
}

/// Whether this server can take the Site. Its own trial copy here doesn't stand in the way.
pub async fn checks(site_move: &SiteMove, facts: &Facts) -> laravel::Result<Vec<Check>> {
    let has_copy = site_move.trial_copy().await?.is_some();
    let mut checks = vec![
        name_check(facts, has_copy).await?,
        domains_check(facts, has_copy).await?,
    ];
    if facts.kind != SiteKind::Php {
        checks.push(Check::new(
            "Kind of app",
            CheckState::Problem,
            "Only Laravel PHP Sites can be moved so far.",
        ));
    }
    match repository_problem(&facts.repository).await {
        Some(problem) => checks.push(Check::new("GitHub repo", CheckState::Problem, problem)),
        None => {
            checks.push(Check::new(
                "GitHub repo",
                CheckState::Ok,
                format!("This Console can read {}.", facts.repository),
            ));
            checks.push(build_check(facts).await);
        }
    }
    checks.push(packages_check(facts).await);

    let health = shared_server::health().await;
    checks.push(disk_check(facts.database_bytes, health.disk.as_ref()));
    checks.push(memory_check(health.memory.as_ref()));

    Ok(checks)
}

async fn name_check(facts: &Facts, has_copy: bool) -> laravel::Result<Check> {
    if has_copy {
        return Ok(Check::new("Site name", CheckState::Ok, "Used here by its trial copy."));
    }
    let is_taken = Site::query()
        .filter(Site::name.eq(&facts.name))
        .first()
        .await?
        .is_some();

    Ok(if is_taken || RESERVED_NAMES.contains(&facts.name.as_str()) {
        Check::new(
            "Site name",
            CheckState::Problem,
            format!("This server already uses the name {}.", facts.name),
        )
    } else {
        Check::new("Site name", CheckState::Ok, format!("{} is free here.", facts.name))
    })
}

async fn domains_check(facts: &Facts, has_copy: bool) -> laravel::Result<Check> {
    if facts.domains.is_empty() {
        return Ok(Check::new("Domains", CheckState::Problem, "The Site has no Domain."));
    }
    let mut taken = Vec::new();
    for domain in facts.domains.iter().chain(&facts.redirect_domains) {
        if let Some(owner) = domains::owner(domain).await?
            && !(has_copy && owner == facts.name)
        {
            taken.push(format!("{domain} already belongs to {owner} here."));
        }
    }

    Ok(if taken.is_empty() {
        Check::new("Domains", CheckState::Ok, "None of them is used here.")
    } else {
        Check::new("Domains", CheckState::Problem, taken.join(" "))
    })
}

/// This server installs Builds from GitHub rather than building, so the code that is live on the
/// other server needs one.
async fn build_check(facts: &Facts) -> Check {
    const LABEL: &str = "Build";
    let found = async {
        let repository = github::Repository::connect(&facts.repository).await?;
        let live = match &facts.live_commit {
            Some(commit) => repository.build_of(commit, github::BUILD_ASSET, &facts.branch).await?,
            None => None,
        };
        let newest = repository.latest_build(github::BUILD_ASSET, &facts.branch).await?;
        Ok::<_, laravel::Error>((live.is_some(), newest.is_some()))
    };

    match found.await {
        Ok((true, _)) => Check::new(
            LABEL,
            CheckState::Ok,
            "GitHub Actions has built the commit that is live now.",
        ),
        Ok((false, true)) => Check::new(
            LABEL,
            CheckState::Note,
            format!(
                "There are Builds from {}, but none known to be of the commit that is live now. The newest one would \
                 be used.",
                facts.branch
            ),
        ),
        Ok((false, false)) => Check {
            link: Some(BUILD_TEMPLATE),
            ..Check::new(
                LABEL,
                CheckState::Problem,
                format!(
                    "GitHub Actions hasn't built this Site from {}. Add the Build workflow to the repo, push it and \
                     wait for its release.",
                    facts.branch
                ),
            )
        },
        Err(_) => Check::new(
            LABEL,
            CheckState::Problem,
            "GitHub couldn't be reached. Try again in a minute.",
        ),
    }
}

async fn packages_check(facts: &Facts) -> Check {
    let installed: HashMap<&str, bool> = server_packages::rows()
        .await
        .unwrap_or_default()
        .iter()
        .map(|row| (row.key, row.version.is_some()))
        .collect();
    let missing: Vec<&str> = facts
        .server_packages
        .iter()
        .map(String::as_str)
        .filter(|package| installed.get(package) != Some(&true))
        .collect();

    if missing.is_empty() {
        Check::new("Server packages", CheckState::Ok, "Nothing is missing here.")
    } else {
        Check::new(
            "Server packages",
            CheckState::Note,
            format!(
                "The other server has {}, and this one doesn't. If this Site uses it, add it under Packages first.",
                missing.join(" and ")
            ),
        )
    }
}

/// The database is held twice while it is loaded: as the copy and as the new database.
fn disk_check(database_bytes: Option<u64>, disk: Option<&shared_server::Usage>) -> Check {
    const LABEL: &str = "Disk space";
    let Some(disk) = disk else {
        return Check::new(LABEL, CheckState::Note, "The free space couldn't be read.");
    };
    let free = disk.total_bytes.saturating_sub(disk.used_bytes);
    let Some(database) = database_bytes else {
        return Check::new(
            LABEL,
            CheckState::Note,
            format!("{} MB free here. The database's size isn't known.", free / MB),
        );
    };
    let fits = free >= database.saturating_mul(2).saturating_add(SPARE_DISK_BYTES);

    Check::new(
        LABEL,
        if fits { CheckState::Ok } else { CheckState::Problem },
        format!(
            "{} MB free here. The database is {} MB.",
            free / MB,
            database.div_ceil(MB)
        ),
    )
}

/// Always a note: how much a Site needs depends on its visitors.
fn memory_check(memory: Option<&shared_server::Usage>) -> Check {
    Check::new(
        "Memory",
        CheckState::Note,
        match memory {
            Some(memory) => format!(
                "{} of {} MB in use now. A quiet PHP Site adds about 30 MB, and a busy one about 65 MB more.",
                memory.used_bytes / MB,
                memory.total_bytes / MB
            ),
            None => "The memory in use couldn't be read.".to_owned(),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_database_needs_room_twice_with_space_to_spare() {
        let disk = |free: u64| shared_server::Usage {
            used_bytes: 0,
            total_bytes: free * MB,
        };

        assert_eq!(disk_check(Some(500 * MB), Some(&disk(3048))).state, CheckState::Ok);
        assert_eq!(disk_check(Some(500 * MB), Some(&disk(3047))).state, CheckState::Problem);
        assert_eq!(disk_check(None, Some(&disk(3048))).state, CheckState::Note);
    }

    #[test]
    fn a_moved_env_gets_this_servers_database_and_keeps_the_rest() {
        let env = "APP_KEY=base64:abc=\nDB_URL=pgsql://old\nDB_CONNECTION=pgsql\nDB_HOST=127.0.0.1\n\
                   DB_USERNAME=old\nDB_PASSWORD=\"p w\"\nMAIL_MAILER=ses\r\n";

        assert_eq!(
            env_for_this_server(env, "shop"),
            "APP_KEY=base64:abc=\nDB_URL=\nDB_CONNECTION=pgsql\nDB_HOST=/var/run/postgresql\n\
             DB_USERNAME=shop\nDB_PASSWORD=\nMAIL_MAILER=ses\nDB_PORT=5432\nDB_DATABASE=shop\n"
        );
    }
}
