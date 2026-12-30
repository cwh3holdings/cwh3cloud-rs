use laravel::inertia::{self, Page, props};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::process::Process;
use laravel::validation::invalid;

use serde::Serialize;

use crate::jobs::SetUpSite;
use crate::models::{Deployment, DeploymentKind, DeploymentStatus, SetupStatus, Site, SiteKind};
use crate::support::{
    domain_progress, github, newest_build, postgres, site_kind, site_move, site_service_rows, site_services,
};

/// Names the Shared Server keeps for itself, as in `server/lib/cwh3-site.sh`.
pub(crate) const RESERVED_NAMES: [&str; 10] = [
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
    /// What the page showed that the repository holds, or, when the repository can't tell, what
    /// the person chose.
    kind: Option<SiteKind>,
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

    if let Some(owner) = super::domains::owner(&form.domain).await? {
        invalid!(domain => format!("{} already belongs to {owner}.", form.domain));
    }

    // Checks that the GitHub App can read the repository, so the first Deployment won't fail on it.
    check_repository(&form.repository).await?;
    let kind = kind_of(&form).await?;

    // The port comes from cwh3-site-create, which SetUpSite runs.
    let mut site = create!(Site {
        name: form.name,
        kind,
        repository: form.repository,
        branch: form.branch,
        domain: form.domain,
        port: 0,
    })
    .await?;
    SetUpSite::queue(&mut site).await?;

    Ok(redirect!(show, &site))
}

#[laravel::input]
#[validate(authenticated, form = "connect")]
pub struct ConnectSite {
    #[transform(lowercase)]
    #[validate(
        required,
        regex(r"\A[a-z][a-z0-9_]{1,30}\z")
            .message("Use 2 to 31 lowercase letters, numbers or underscores, starting with a letter."),
        unique(Site::name).message("The Console already has a Site with that name.")
    )]
    name: String,
    #[validate(
        required,
        regex(r"\A[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+\z").message("Use owner/name, like example/my-app.")
    )]
    repository: String,
    #[validate(required, regex(r"\A[A-Za-z0-9._/-]{1,100}\z"))]
    branch: String,
}

/// Adds a Site that was created on the Shared Server by hand, with the Domains, port and live
/// Release the server has for it, then runs the same setup as a new Site, which keeps what is
/// already there and doesn't deploy a Site that is already running.
pub async fn connect(Valid(form): Valid<ConnectSite>) -> laravel::Result<Redirect> {
    if RESERVED_NAMES.contains(&form.name.as_str()) {
        invalid!(name => "That name is used by the Shared Server. Pick another one.");
    }

    let result = Process::new(["sudo", "-n", "/opt/cwh3/bin/cwh3-site-inspect", &form.name, "site"])
        .timeout(30.seconds())
        .run()
        .await?;
    if result.exit_code() == Some(65) {
        invalid!(name => format!("The Shared Server has no Site called {}.", form.name));
    }
    let Some(found) = result
        .successful()
        .then(|| ServerSite::parse(&result.output()))
        .flatten()
    else {
        invalid!(name => "The Shared Server couldn't say what it has for this Site. Try again in a minute.");
    };

    for domain in found.domains() {
        if let Some(owner) = super::domains::owner(domain).await? {
            invalid!(name => format!("{domain} already belongs to {owner} in the Console."));
        }
    }

    check_repository(&form.repository).await?;

    let mut site = create!(Site {
        name: form.name,
        kind: found.kind,
        repository: form.repository,
        branch: form.branch,
        domain: found.domain,
        aliases: laravel::db::Json(found.serve),
        redirect_domains: laravel::db::Json(found.redirect),
        port: found.port,
        live_release: found.release,
    })
    .await?;
    SetUpSite::queue(&mut site).await?;

    Ok(redirect!(show, &site))
}

/// What `cwh3-site-inspect NAME site` prints about a Site on the Shared Server.
#[derive(Debug, PartialEq)]
pub(crate) struct ServerSite {
    port: i32,
    kind: SiteKind,
    domain: String,
    serve: Vec<String>,
    redirect: Vec<String>,
    release: Option<String>,
}

impl ServerSite {
    /// `None` unless the output has a port and a main Domain.
    pub(crate) fn parse(output: &str) -> Option<Self> {
        let (mut port, mut domain, mut serve, mut redirect, mut release) = (None, None, vec![], vec![], None);
        let mut kind = SiteKind::Rust;
        for line in output.lines() {
            match line.trim().split_once('=') {
                Some(("port", value)) => port = value.parse().ok(),
                Some(("kind", "php")) => kind = SiteKind::Php,
                Some(("domain", value)) => domain = Some(value.to_owned()),
                Some(("serve", value)) => serve.push(value.to_owned()),
                Some(("redirect", value)) => redirect.push(value.to_owned()),
                Some(("release", value)) => release = Some(value.to_owned()),
                _ => {}
            }
        }
        Some(Self {
            port: port?,
            kind,
            domain: domain?,
            serve,
            redirect,
            release,
        })
    }

    fn domains(&self) -> impl Iterator<Item = &String> {
        std::iter::once(&self.domain).chain(&self.serve).chain(&self.redirect)
    }
}

const GITHUB_UNREACHABLE: &str = "GitHub couldn't be reached. Try again in a minute.";

/// Stops the form unless the Console's GitHub App can read the repository, since Deployments read
/// its Builds through the App.
async fn check_repository(repository: &str) -> laravel::Result<()> {
    if let Some(problem) = repository_problem(repository).await {
        invalid!(repository => problem);
    }

    Ok(())
}

/// Why the Console can't read the repository through its GitHub App, or `None` when it can.
pub(crate) async fn repository_problem(repository: &str) -> Option<String> {
    if !github::is_configured() {
        return Some("The GitHub App is not set up yet, so the Console can't deploy from GitHub.".to_owned());
    }
    match github::can_read(repository).await {
        Ok(true) => None,
        Ok(false) => Some(match github::install_url().await {
            Ok(url) => format!(
                "The Console's GitHub App can't see this repository yet. Give it access at {url}, then try again."
            ),
            Err(_) => {
                "The Console's GitHub App can't see this repository yet. Give it access, then try again.".to_owned()
            }
        }),
        Err(_) => Some(GITHUB_UNREACHABLE.to_owned()),
    }
}

/// What the new Site runs. The repository decides; the person only chooses when it can't tell.
/// Since it can't be changed later, the form stops when the repository now holds something else
/// than the page showed.
async fn kind_of(form: &StoreSite) -> laravel::Result<SiteKind> {
    let Ok(detected) = site_kind::detect(&form.repository, &form.branch).await else {
        invalid!(repository => GITHUB_UNREACHABLE);
    };
    match (detected.kind(), form.kind) {
        (Some(kind), Some(shown)) if kind == shown => Ok(kind),
        (Some(kind), _) => invalid!(kind => format!(
            "This repository holds a {} app. If that's right, press Create Site again.",
            kind.label()
        )),
        (None, Some(chosen)) => Ok(chosen),
        (None, None) => invalid!(kind => format!(
            "{} Choose it below.",
            detected.question(&form.branch).unwrap_or_default()
        )),
    }
}

#[laravel::query]
pub struct DetectKind {
    #[validate(required, regex(r"\A[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+\z"))]
    repository: String,
    #[validate(required, regex(r"\A[A-Za-z0-9._/-]{1,100}\z"))]
    branch: String,
}

/// What the Create a Site page shows about a repository before anything is made: what a Site from
/// it runs, why the page has to ask, or why the repository can't be read.
#[derive(Serialize)]
struct RepositoryCheck {
    kind: Option<SiteKind>,
    question: Option<String>,
    problem: Option<String>,
}

pub async fn detect_kind(Query(form): Query<DetectKind>) -> laravel::Result<Response> {
    let mut check = RepositoryCheck {
        kind: None,
        question: None,
        problem: repository_problem(&form.repository).await,
    };
    if check.problem.is_none() {
        match site_kind::detect(&form.repository, &form.branch).await {
            Ok(detected) => {
                check.kind = detected.kind();
                check.question = detected.question(&form.branch);
            }
            Err(_) => check.problem = Some(GITHUB_UNREACHABLE.to_owned()),
        }
    }

    Ok(Json(check).into_response())
}

#[laravel::input]
#[validate(authenticated)]
pub struct ChangeRepository {
    #[validate(
        required,
        regex(r"\A[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+\z").message("Use owner/name, like example/my-app.")
    )]
    repository: String,
}

/// Points the Site at another repository, such as after the repository was renamed or moved on
/// GitHub. The next Deployment uses that repository's Builds; nothing already live changes.
pub async fn update_repository(
    mut site: Site,
    session: Session,
    Valid(form): Valid<ChangeRepository>,
) -> laravel::Result<Redirect> {
    if site.is_console() {
        return Err(laravel::abort(404));
    }
    if form.repository == site.repository {
        invalid!(repository => format!("This Site already deploys from {}.", site.repository));
    }
    if site.is_busy().await? {
        invalid!(repository => "Wait for the current setup, Deployment or Revert to finish.");
    }
    check_repository(&form.repository).await?;

    update!(site {
        repository: form.repository
    })
    .await?;
    session.flash(
        "status",
        format!(
            "This Site now deploys from {}. The next Deployment uses its Builds.",
            site.repository
        ),
    );

    Ok(redirect!(show, &site))
}

/// The Shared Server keeps this many Releases of each Site, so only they can be reverted to.
const RELEASES_KEPT: usize = 5;

#[derive(Serialize)]
struct DeploymentRow {
    #[serde(flatten)]
    deployment: Deployment,
    can_revert: bool,
}

/// How many Deployments the page lists at first, and how many more each **More** adds.
const DEPLOYMENTS_LISTED: u64 = 5;

#[laravel::query]
pub struct ShowSite {
    /// How many Deployments to list, which **More** raises.
    deployments: Option<u64>,
}

pub async fn show(mut site: Site, Query(query): Query<ShowSite>) -> laravel::Result<Page> {
    site.sync_console_release().await?;
    let limit = query
        .deployments
        .unwrap_or(DEPLOYMENTS_LISTED)
        .clamp(DEPLOYMENTS_LISTED, 1000);
    // One more than is listed, to know whether there are more.
    let mut deployments = Deployment::query()
        .filter(Deployment::site_id.eq(site.id))
        .order_by(Deployment::id.desc())
        .limit(limit + 1)
        .get()
        .await?;
    let has_more_deployments = deployments.len() as u64 > limit;
    deployments.truncate(limit as usize);

    // Looked up apart from the list, which may be too short to hold them all.
    let succeeded = Deployment::query()
        .filter(Deployment::site_id.eq(site.id))
        .filter(Deployment::kind.eq(DeploymentKind::Deploy))
        .filter(Deployment::status.eq(DeploymentStatus::Succeeded))
        .order_by(Deployment::id.desc())
        .limit(20)
        .get()
        .await?;
    let mut kept_releases: Vec<&str> = Vec::new();
    for release in succeeded.iter().filter_map(|deployment| deployment.release.as_deref()) {
        if kept_releases.len() < RELEASES_KEPT && !kept_releases.contains(&release) {
            kept_releases.push(release);
        }
    }
    let row = |deployment: &Deployment| {
        let release = deployment.release.as_deref();
        let can_revert = deployment.kind == DeploymentKind::Deploy
            && deployment.status == DeploymentStatus::Succeeded
            && release.is_some_and(|release| kept_releases.contains(&release))
            && release != site.live_release.as_deref();
        DeploymentRow {
            deployment: deployment.clone(),
            can_revert,
        }
    };
    let rows: Vec<DeploymentRow> = deployments.iter().map(row).collect();

    // The live Deployment, when it is older than the ones listed.
    let is_live = |deployment: &&Deployment| {
        deployment.kind == DeploymentKind::Deploy
            && deployment.release.is_some()
            && deployment.release == site.live_release
    };
    let older_live_deployment = if deployments.iter().any(|deployment| is_live(&deployment)) {
        None
    } else {
        succeeded.iter().find(is_live).map(row)
    };
    let is_busy = site.is_busy().await?;
    let services = site_services::of(&site).await;
    let database = postgres::database(&site.name).await;
    let service_rows = site_service_rows::of(&site, services, database.as_ref()).await?;

    let deployed_site = site.clone();
    let moved_site = site.clone();

    Ok(inertia::render(
        "sites/Show",
        props! {
            // Asks GitHub, so the page doesn't wait for it.
            newest_build_is_live => inertia::defer(async move || newest_build::is_live(&deployed_site).await),
            // May ask the Console it comes from, so nothing else waits for it.
            unfinished_move => inertia::defer(async move || site_move::unfinished(&moved_site).await).group("move"),
            domain_statuses => domain_progress::of(&site).await?,
            services,
            service_rows,
            database,
            is_console => site.is_console(),
            unsafe_packages => site.package_check.as_ref().map(|check| check.0.serious().count()),
            site,
            deployments => rows,
            has_more_deployments,
            older_live_deployment,
            is_busy,
            github_is_configured => github::is_configured(),
        },
    ))
}

/// Runs a failed setup again, or finishes the setup of a Site made before the Console recorded
/// setups. Every step of it is safe to repeat, and a Site with Deployments isn't deployed again.
pub async fn retry_setup(mut site: Site, session: Session) -> laravel::Result<Redirect> {
    if site.setup_status != Some(SetupStatus::Failed) && !site.setup_was_never_recorded() {
        session.flash("status", "The Site's setup isn't waiting to be tried again.".to_owned());
        return Ok(redirect!(show, &site));
    }
    SetUpSite::queue(&mut site).await?;

    Ok(redirect!(show, &site))
}

#[cfg(test)]
mod tests {
    use super::{ServerSite, SiteKind};

    #[test]
    fn reads_what_the_server_has_for_a_site() {
        let site = ServerSite::parse(
            "port=8104\ndomain=demo.example.com\nserve=www.demo.example.com\nredirect=old.example.com\nrelease=20261217T010000Z-abc\n",
        )
        .unwrap();

        assert_eq!(site.port, 8104);
        assert_eq!(site.domain, "demo.example.com");
        assert_eq!(site.serve, ["www.demo.example.com"]);
        assert_eq!(site.redirect, ["old.example.com"]);
        assert_eq!(site.release.as_deref(), Some("20261217T010000Z-abc"));
        assert_eq!(site.kind, SiteKind::Rust);
    }

    #[test]
    fn reads_what_a_site_on_the_server_runs() {
        let site = ServerSite::parse("port=8104\nkind=php\ndomain=demo.example.com\n").unwrap();

        assert_eq!(site.kind, SiteKind::Php);
    }

    #[test]
    fn needs_a_port_and_a_main_domain() {
        assert_eq!(ServerSite::parse("domain=demo.example.com\n"), None);
        assert_eq!(ServerSite::parse("port=8104\n"), None);
        assert!(
            ServerSite::parse("port=8104\ndomain=demo.example.com\n")
                .unwrap()
                .release
                .is_none()
        );
    }
}
