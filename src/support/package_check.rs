//! Watches the packages each Site uses for known security holes, and works out how its owner can fix
//! them from the Site's Security updates page.
//!
//! It reads the lock file of the commit that is live from GitHub, so it notices a hole that becomes
//! known long after the last Build. The Console's GitHub access is read-only, so it can't change
//! anything: a workflow in the Site's repo prepares the update on a branch, and the owner merges it.

use laravel::db::Json;
use laravel::model::update;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::models::{Site, SiteKind};
use crate::support::github::{self, Repository};
use crate::support::package_advisories::{self, UnsafePackage};

const HOUR: i64 = 3600;
const CHECK_EVERY: i64 = 6 * HOUR;
const RETRY_AFTER: i64 = HOUR;

/// The small workflow that has GitHub prepare updates, the same for every Site, and where it goes.
const UPDATE_WORKFLOW: &str = include_str!("../../templates/site/.github/workflows/cwh3-security-updates.yml");
const UPDATE_WORKFLOW_PATH: &str = ".github/workflows/cwh3-security-updates.yml";

/// What the last look at a Site's packages found. Times are in seconds.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PackageCheck {
    /// When the packages were last really checked.
    pub checked_at: Option<i64>,
    pub tried_at: i64,
    /// The live commit at the time.
    pub commit: Option<String>,
    /// Why the last try didn't work, until one does. `packages` is then what an earlier one found.
    pub error: Option<String>,
    pub failing_since: Option<i64>,
    /// Those with holes, worst first.
    pub packages: Vec<UnsafePackage>,
    /// How to fix them, when there are any.
    pub fix: Option<Fix>,
}

/// The next step to a Site without the holes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "step", rename_all = "snake_case")]
pub enum Fix {
    /// The repo needs the workflow that prepares updates.
    AddWorkflow { url: String, path: String, content: String },
    /// The workflow is there, but no update: it hasn't run yet, or the app itself has to change.
    Wait { url: String },
    /// An update is ready. `left` are the packages it doesn't fix.
    Merge { url: String, left: Vec<String> },
    /// The Site's branch is fixed already, so it only has to go live.
    Deploy { url: String },
    /// The repo is somebody else's, as the Console's is on most servers.
    Upstream,
}

impl PackageCheck {
    pub fn serious(&self) -> impl Iterator<Item = &UnsafePackage> {
        self.packages.iter().filter(|package| package.is_serious())
    }

    fn is_due(&self, site: &Site, now: i64) -> bool {
        let wait = if self.error.is_some() { RETRY_AFTER } else { CHECK_EVERY };
        now - self.tried_at >= wait || self.tried_at > now || (self.error.is_none() && self.commit != site.live_commit)
    }

    /// What an agent working in the Site's repo needs.
    pub fn for_agents(&self) -> Value {
        json!({
            "checked_at": self.checked_at.and_then(|at| Timestamp::from_second(at).ok()),
            "error": self.error,
            "unsafe_packages": self.packages,
        })
    }
}

/// Whether the Site's packages are watched: not while nothing of it runs here, nor for a trial copy,
/// whose real Site is on another server.
pub fn is_watched(site: &Site) -> bool {
    site.live_release.is_some()
        && !site.is_offline()
        && !site.is_trial_copy()
        && (site.is_console() || github::is_configured())
}

/// Checks the Site that has waited longest, if any is due, and gives the latest result for each Site.
/// One at a time, so the alerts, which run every minute, aren't held up.
pub async fn run_next(sites: &[Site], now: i64) -> Vec<(String, PackageCheck)> {
    let watched: Vec<&Site> = sites.iter().filter(|site| is_watched(site)).collect();
    let check = |site: &Site| site.package_check.as_ref().map(|check| check.0.clone());
    let mut checks: Vec<(String, PackageCheck)> = watched
        .iter()
        .filter_map(|site| Some((site.name.clone(), check(site)?)))
        .collect();

    let next = watched
        .into_iter()
        .filter(|site| check(site).is_none_or(|check| check.is_due(site, now)))
        .min_by_key(|site| check(site).map(|check| check.tried_at));
    if let Some(site) = next {
        let mut site = site.clone();
        match run(&mut site).await {
            Ok(check) => {
                checks.retain(|(name, _)| *name != site.name);
                checks.push((site.name, check));
            }
            Err(error) => tracing::warn!(site = %site.name, %error, "the Site's package check couldn't be saved"),
        }
    }
    checks
}

/// Checks the Site's packages now and saves what it found.
pub async fn run(site: &mut Site) -> laravel::Result<PackageCheck> {
    let now = Timestamp::now().as_second();
    let previous = site.package_check.take().map(|check| check.0).unwrap_or_default();
    let commit = site.live_commit.clone();

    let check = match look(site).await {
        Ok((packages, fix)) => PackageCheck {
            checked_at: Some(now),
            tried_at: now,
            commit,
            error: None,
            failing_since: None,
            packages,
            fix,
        },
        Err(error) => {
            tracing::warn!(site = %site.name, %error, "the Site's packages couldn't be checked for security holes");
            PackageCheck {
                tried_at: now,
                error: Some(error.to_string()),
                failing_since: previous.failing_since.or(Some(now)),
                ..previous
            }
        }
    };
    update!(site {
        package_check: Some(Json(check.clone()))
    })
    .await?;

    Ok(check)
}

async fn look(site: &Site) -> laravel::Result<(Vec<UnsafePackage>, Option<Fix>)> {
    let (repository, is_own) = repository(site).await?;
    let live = site.live_commit.as_deref().filter(|commit| !commit.is_empty());
    let at_live = match live {
        // A commit that was since removed from GitHub is as good as its branch.
        Some(commit) => packages_at(&repository, site.kind, commit).await?,
        None => None,
    };
    let on_branch = match &at_live {
        Some(packages) if packages.is_empty() => return Ok((Vec::new(), None)),
        _ => packages_at(&repository, site.kind, &site.branch).await?,
    };
    let Some(on_branch) = on_branch else {
        return Err(laravel::Error::msg(format!(
            "There is no {} on {} of {}, so its packages can't be checked. Commit that file.",
            package_advisories::lock_file(site.kind),
            site.branch,
            site.repository
        )));
    };
    let packages = at_live.unwrap_or_else(|| on_branch.clone());
    if packages.is_empty() {
        return Ok((packages, None));
    }

    // Serious ones come first: an update that fixes them is worth merging whatever else it leaves.
    let count = |packages: &[UnsafePackage]| {
        let serious = packages.iter().filter(|package| package.is_serious()).count();
        (serious, packages.len())
    };
    let actions = format!("https://github.com/{}/actions", site.repository);
    let is_fixed = if count(&packages).0 > 0 {
        count(&on_branch).0 == 0
    } else {
        on_branch.is_empty()
    };
    if is_fixed {
        return Ok((packages, Some(Fix::Deploy { url: actions })));
    }
    if !is_own {
        return Ok((packages, Some(Fix::Upstream)));
    }

    let updated = packages_at(&repository, site.kind, &github::update_branch(&site.branch)).await?;
    let fix = match updated {
        Some(updated) if count(&updated) < count(&on_branch) => Fix::Merge {
            url: github::update_url(&site.repository, &site.branch),
            left: updated.into_iter().map(|package| package.name).collect(),
        },
        _ if repository.file(UPDATE_WORKFLOW_PATH, &site.branch).await?.is_some() => Fix::Wait {
            url: format!("{actions}/workflows/cwh3-security-updates.yml"),
        },
        _ => {
            let content = update_workflow(&site.branch);
            Fix::AddWorkflow {
                url: github::new_file_url(&site.repository, &site.branch, UPDATE_WORKFLOW_PATH, &content),
                path: UPDATE_WORKFLOW_PATH.to_owned(),
                content,
            }
        }
    };

    Ok((packages, Some(fix)))
}

/// The Site's repository, and whether the GitHub App can read it. The Console's own is public, so it
/// is read also where the App belongs to someone who doesn't own it.
async fn repository(site: &Site) -> laravel::Result<(Repository, bool)> {
    if site.is_console() && (!github::is_configured() || !github::can_read(&site.repository).await?) {
        return Ok((Repository::public(&site.repository), false));
    }

    Ok((Repository::connect(&site.repository).await?, true))
}

/// The packages with holes in a commit or on a branch, or `None` when it has no lock file.
async fn packages_at(repository: &Repository, kind: SiteKind, at: &str) -> laravel::Result<Option<Vec<UnsafePackage>>> {
    let Some(lock) = repository.file(package_advisories::lock_file(kind), at).await? else {
        return Ok(None);
    };
    let settings = repository.file(package_advisories::settings_file(kind), at).await?;

    Ok(Some(
        package_advisories::unsafe_packages(kind, &lock, settings.as_deref()).await?,
    ))
}

fn update_workflow(branch: &str) -> String {
    let branch = Value::from(branch);
    UPDATE_WORKFLOW.replace("branches: [main]", &format!("branches: [{branch}]"))
}

/// What to tell a coding agent, or a developer, so that they fix the packages.
pub fn instructions(site: &Site, packages: &[UnsafePackage]) -> String {
    let list: Vec<String> = packages
        .iter()
        .map(|package| match &package.fixed_in {
            Some(fixed) => format!("- {} {} (fixed in {fixed})", package.name, package.version),
            None => format!("- {} {}", package.name, package.version),
        })
        .collect();
    let names: Vec<&str> = packages.iter().map(|package| package.name.as_str()).collect();
    let (how, audit) = match site.kind {
        SiteKind::Php => (
            format!("composer update {} --with-dependencies", names.join(" ")),
            "composer audit",
        ),
        SiteKind::Rust => (format!("cargo update {}", names.join(" ")), "cargo audit"),
    };

    format!(
        "These packages of {} (branch {}) have known security holes:\n{}\n\nUpdate them to versions without the holes. \
         Start with `{how}`, and where the version we ask for is too old, raise it and adapt the code. Then run the \
         tests and `{audit}`, and open a pull request.",
        site.repository,
        site.branch,
        list.join("\n"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_templates_have_the_same_update_workflow_and_it_fits_in_an_address() {
        assert_eq!(
            UPDATE_WORKFLOW,
            include_str!("../../templates/site-php/.github/workflows/cwh3-security-updates.yml")
        );
        let content = update_workflow("release/v2");
        assert!(content.contains("branches: [\"release/v2\"]"));
        // GitHub refuses addresses over about 8,000 characters.
        assert!(github::new_file_url("example/shop", "release/v2", UPDATE_WORKFLOW_PATH, &content).len() < 4000);
    }
}
