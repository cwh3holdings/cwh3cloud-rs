//! Moving a Site here from another server in the same AWS account: asking its Console for the Site,
//! and checking that this server can take it.

use std::collections::HashMap;

use laravel::http::client;
use laravel::prelude::*;
use serde::{Deserialize, Serialize};

use crate::http::handlers::domains;
use crate::http::handlers::sites::{RESERVED_NAMES, repository_problem};
use crate::models::{Site, SiteMove};
use crate::support::aws::Aws;
use crate::support::{github, server_packages, shared_server};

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
    pub kind: crate::models::SiteKind,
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
}

/// Where the move stands on the other Console.
#[derive(Debug)]
pub enum Answer {
    /// Nobody approved this server there yet.
    Waiting,
    Approved(Box<Facts>),
    /// It was cancelled there, or ran out.
    Ended,
    Unreachable,
}

pub async fn ask(site_move: &SiteMove) -> Answer {
    #[derive(Deserialize)]
    #[serde(tag = "status", rename_all = "snake_case")]
    enum Reply {
        Waiting,
        Approved { site: Box<Facts> },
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
            Ok(Reply::Approved { site }) if site.name == site_move.site_name => Answer::Approved(site),
            Ok(_) | Err(_) => Answer::Unreachable,
        },
        _ => Answer::Unreachable,
    }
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

/// Whether this server can take the Site.
pub async fn checks(facts: &Facts) -> laravel::Result<Vec<Check>> {
    let mut checks = vec![name_check(facts).await?, domains_check(facts).await?];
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

async fn name_check(facts: &Facts) -> laravel::Result<Check> {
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

async fn domains_check(facts: &Facts) -> laravel::Result<Check> {
    let mut taken = Vec::new();
    for domain in facts.domains.iter().chain(&facts.redirect_domains) {
        if let Some(owner) = domains::owner(domain).await? {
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
}
