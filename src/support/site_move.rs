//! Moving a Site here from another server in the same AWS account: asking its Console for the Site,
//! and checking that this server can take it.

use std::collections::HashMap;

use laravel::http::client;
use laravel::model::update;
use laravel::prelude::*;
use serde::{Deserialize, Serialize};

use crate::http::handlers::domains;
use crate::http::handlers::sites::{RESERVED_NAMES, repository_problem};
use crate::models::{Site, SiteKind, SiteMove};
use crate::support::aws::Aws;
use crate::support::github::BuildProgress;
use crate::support::{github, route53, server_packages, shared_server, site_environment};

/// The small workflow that has GitHub publish a PHP Site's Builds, and where it goes in the repo.
const BUILD_WORKFLOW: &str = include_str!("../../templates/site-php/.github/workflows/build.yml");
/// The second name is for a repo whose `build.yml` does something else.
const BUILD_WORKFLOW_PATHS: [&str; 2] = [".github/workflows/build.yml", ".github/workflows/cwh3-build.yml"];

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
    /// The memory its processes hold there now, and the most seen since the move started.
    pub memory_bytes: Option<u64>,
    pub memory_peak_bytes: Option<u64>,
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

/// Notes when the copy the Site left on the other server is gone. That Console forgets the move with
/// it, and before that the move doesn't end there.
pub async fn note_removed_copy(site_move: &mut SiteMove) -> laravel::Result<()> {
    if site_move.is_switched() && site_move.copy_removed_at.is_none() && matches!(ask(site_move).await, Answer::Ended) {
        update!(site_move {
            copy_removed_at: Some(laravel::now())
        })
        .await?;
    }

    Ok(())
}

/// A move that isn't finished, for the page of the Site it brings here.
#[derive(Serialize)]
pub struct Unfinished {
    id: u64,
    from_console: String,
}

/// The Site's move to this server, while there is something left to do for it.
pub async fn unfinished(site: &Site) -> laravel::Result<Option<Unfinished>> {
    let newest = SiteMove::query()
        .filter(SiteMove::site_name.eq(site.name.as_str()))
        .order_by(SiteMove::id.desc())
        .first()
        .await?;
    let Some(mut site_move) = newest else {
        return Ok(None);
    };
    // A Site made here has nothing to do with a move that never switched over.
    if site.moving_from.is_none() && site_move.switched_at.is_none() {
        return Ok(None);
    }
    note_removed_copy(&mut site_move).await?;
    if site_move.copy_removed_at.is_some() && !site_move.needs_new_key(site) {
        return Ok(None);
    }

    Ok(Some(Unfinished {
        id: site_move.id,
        from_console: site_move.from_console,
    }))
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

/// The names of the settings Vite writes into the frontend while it is built, which are empty in a
/// Build unless the repo has them as variables on GitHub. One that only repeats another setting, such
/// as `VITE_APP_NAME="${APP_NAME}"`, counts too, because GitHub doesn't have that one either.
pub fn build_settings(env: &str) -> Vec<String> {
    site_environment::parse(&site_environment::normalize(env))
        .unwrap_or_default()
        .into_iter()
        .filter(|(name, value)| name.starts_with("VITE_") && !value.is_empty())
        .map(|(name, _)| name)
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckState {
    /// Something that finishes by itself, such as a Build. Nothing can be copied before then.
    Waiting,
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
    pub link: Option<CheckLink>,
    /// A file to add to the repo, when that is what the check needs.
    pub file: Option<NewFile>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CheckLink {
    pub label: &'static str,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct NewFile {
    pub path: &'static str,
    pub content: String,
}

impl Check {
    /// Whether the Site can't be copied or switched over while the check says this.
    pub fn is_blocking(&self) -> bool {
        matches!(self.state, CheckState::Problem | CheckState::Waiting)
    }

    fn new(label: &'static str, state: CheckState, detail: impl Into<String>) -> Self {
        Self {
            label,
            state,
            detail: detail.into(),
            link: None,
            file: None,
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
    checks.push(memory_check(facts, health.memory.as_ref()));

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
        // The name to add the build file under, or `None` when the repo already has it.
        let mut missing = None;
        let mut progress = BuildProgress::Missing;
        if live.is_none() && newest.is_none() {
            for path in BUILD_WORKFLOW_PATHS {
                match repository.file(path, &facts.branch).await? {
                    Some(workflow) if is_build_workflow(&workflow) => {
                        missing = None;
                        break;
                    }
                    Some(_) => {}
                    None => missing = missing.or(Some(path)),
                }
            }
            if missing.is_none() {
                progress = repository.build_progress(&facts.branch).await?;
            }
        }
        Ok::<_, laravel::Error>((live.is_some(), newest.is_some(), missing, progress))
    };

    match found.await {
        Ok((true, ..)) => Check::new(
            LABEL,
            CheckState::Ok,
            "GitHub Actions has built the commit that is live now.",
        ),
        Ok((false, true, ..)) => Check::new(
            LABEL,
            CheckState::Note,
            format!(
                "There are Builds from {}, but none known to be of the commit that is live now. The newest one would \
                 be used.",
                facts.branch
            ),
        ),
        Ok((false, false, None, progress)) => {
            let on_github = CheckLink {
                label: "See it on GitHub",
                url: format!("https://github.com/{}/actions", facts.repository),
            };
            let (state, detail, link) = match progress {
                BuildProgress::Running => (
                    CheckState::Waiting,
                    "GitHub is building the app, which takes a few minutes. This page checks by itself.".to_owned(),
                    on_github,
                ),
                BuildProgress::Failed {
                    reason,
                    has_update: true,
                } => (
                    CheckState::Problem,
                    format!(
                        "GitHub couldn't build the app. {reason} The button opens it on GitHub: press Create pull \
                         request, then Merge pull request. GitHub then builds the app again, and this page carries on \
                         by itself. The Site may also be deployed again where it runs now."
                    ),
                    CheckLink {
                        label: "Merge the update",
                        url: github::update_url(&facts.repository, &facts.branch),
                    },
                ),
                BuildProgress::Failed { reason, .. } => (
                    CheckState::Problem,
                    format!("GitHub couldn't build the app. {reason}"),
                    on_github,
                ),
                BuildProgress::Missing => (
                    CheckState::Problem,
                    format!(
                        "GitHub hasn't published a Build of the newest commit on {}. See on GitHub whether it failed. \
                         The next push to {0} builds it again.",
                        facts.branch
                    ),
                    on_github,
                ),
            };
            Check {
                link: Some(link),
                ..Check::new(LABEL, state, detail)
            }
        }
        Ok((false, false, Some(path), _)) => {
            let file = build_file(path, &facts.branch);
            Check {
                link: Some(CheckLink {
                    label: "Add the build file",
                    url: github::new_file_url(&facts.repository, &facts.branch, file.path, &file.content),
                }),
                file: Some(file),
                ..Check::new(
                    LABEL,
                    CheckState::Problem,
                    "This server runs apps that GitHub has built, so the repo needs one small file. The button opens it \
                     on GitHub, filled in: press Commit changes there, and this page carries on by itself.",
                )
            }
        }
        Err(_) => Check::new(
            LABEL,
            CheckState::Problem,
            "GitHub couldn't be reached. Try again in a minute.",
        ),
    }
}

/// Whether a workflow publishes Builds, by calling the shared one or with steps of its own.
fn is_build_workflow(workflow: &str) -> bool {
    workflow.contains("build-php-site.yml") || workflow.contains(github::BUILD_ASSET)
}

/// The build workflow for a Site that deploys from `branch`.
fn build_file(path: &'static str, branch: &str) -> NewFile {
    let branch = serde_json::Value::from(branch);

    NewFile {
        path,
        content: BUILD_WORKFLOW.replace("branches: [main]", &format!("branches: [{branch}]")),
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

    missing_packages_check(&missing)
}

fn missing_packages_check(missing: &[&str]) -> Check {
    const LABEL: &str = "Server packages";
    if missing.is_empty() {
        return Check::new(LABEL, CheckState::Ok, "Nothing is missing here.");
    }
    // One that this Console can't add would block the move for good.
    let can_add = missing.iter().any(|package| server_packages::find(package).is_some());

    Check {
        link: can_add.then(|| CheckLink {
            label: "Open Packages",
            url: "/server/packages".to_owned(),
        }),
        ..Check::new(
            LABEL,
            if can_add { CheckState::Problem } else { CheckState::Note },
            format!(
                "The other server has {}, and this one doesn't. {}",
                missing.join(" and "),
                if can_add {
                    "Add it on the Packages page, then check again."
                } else {
                    "This Console can't add it, so check that the Site doesn't use it."
                }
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

/// What a PHP Site takes here before anyone visits it: its own PHP-FPM and compiled code, which the
/// other server's Sites may share (docs/adr/0009).
const QUIET_SITE_BYTES: u64 = 30 * MB;

/// Never a problem to fix first: memory is only short when Sites are busy at the same time.
fn memory_check(facts: &Facts, memory: Option<&shared_server::Usage>) -> Check {
    const LABEL: &str = "Memory";
    let Some(memory) = memory else {
        return Check::new(LABEL, CheckState::Note, "The memory in use couldn't be read.");
    };
    let here = format!(
        "{} of {} MB is in use here.",
        memory.used_bytes / MB,
        memory.total_bytes / MB
    );
    let Some(peak) = facts.memory_peak_bytes else {
        return Check::new(
            LABEL,
            CheckState::Note,
            format!("{here} The other server couldn't say how much {} uses.", facts.name),
        );
    };
    let now = facts.memory_bytes.unwrap_or(peak);
    let most = if peak > now {
        format!(", and up to {} MB since this move started", peak.div_ceil(MB))
    } else {
        String::new()
    };
    let expected = peak.saturating_add(QUIET_SITE_BYTES);
    let fits = memory.total_bytes.saturating_sub(memory.used_bytes) >= expected;

    Check::new(
        LABEL,
        if fits { CheckState::Ok } else { CheckState::Note },
        format!(
            "{} uses {} MB on the other server now{most}. Expect about {} MB here, with the PHP of its own that each \
             Site has. {here}{}",
            facts.name,
            now.div_ceil(MB),
            expected.div_ceil(MB),
            if fits { "" } else { " That is more than is free." }
        ),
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
    fn a_missing_package_is_added_first_when_this_console_can() {
        assert_eq!(missing_packages_check(&[]).state, CheckState::Ok);

        let check = missing_packages_check(&["ffmpeg"]);
        assert_eq!(check.state, CheckState::Problem);
        assert_eq!(check.link.unwrap().url, "/server/packages");

        assert_eq!(missing_packages_check(&["imagemagick"]).state, CheckState::Note);
    }

    #[test]
    fn memory_compares_what_the_site_uses_with_what_is_free() {
        let facts = |now: Option<u64>, peak: Option<u64>| -> Facts {
            serde_json::from_value(serde_json::json!({
                "name": "shop", "kind": "php", "domains": [], "repository": "example/shop", "branch": "main",
                "memory_bytes": now.map(|megabytes| megabytes * MB), "memory_peak_bytes": peak.map(|megabytes| megabytes * MB),
            }))
            .unwrap()
        };
        let usage = shared_server::Usage {
            used_bytes: 500 * MB,
            total_bytes: 620 * MB,
        };

        let check = memory_check(&facts(Some(40), Some(90)), Some(&usage));
        assert_eq!(check.state, CheckState::Ok);
        assert!(
            check
                .detail
                .contains("uses 40 MB on the other server now, and up to 90 MB")
        );
        assert!(check.detail.contains("about 120 MB here"));
        assert_eq!(
            memory_check(&facts(Some(91), Some(91)), Some(&usage)).state,
            CheckState::Note
        );
        assert_eq!(memory_check(&facts(None, None), Some(&usage)).state, CheckState::Note);
    }

    #[test]
    fn the_build_file_opens_filled_in_for_the_sites_branch() {
        let file = build_file(BUILD_WORKFLOW_PATHS[0], "release/v2");
        assert!(is_build_workflow(&file.content));
        assert!(file.content.contains("branches: [\"release/v2\"]"));

        let url = github::new_file_url("example/shop", "release/v2", file.path, &file.content);
        assert!(url.starts_with(
            "https://github.com/example/shop/new/release/v2?filename=.github%2Fworkflows%2Fbuild.yml&value=%23%20"
        ));
        // GitHub refuses addresses over about 8,000 characters.
        assert!(url.len() < 4000, "{}", url.len());
    }

    #[test]
    fn names_the_settings_a_build_needs_from_github() {
        let env = "APP_NAME=Shop\nVITE_APP_NAME=\"${APP_NAME}\"\nVITE_EMPTY=\nVITE_MAP_KEY=abc\n";
        assert_eq!(build_settings(env), ["VITE_APP_NAME", "VITE_MAP_KEY"]);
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
