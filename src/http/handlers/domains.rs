use std::collections::HashMap;

use laravel::db::Json;
use laravel::inertia::{self, Page, props};
use laravel::model::update;
use laravel::prelude::*;
use laravel::process;
use laravel::validation::invalid;

use crate::jobs::SetUpSite;
use crate::models::Site;
use crate::support::domain_progress::{self, DomainProgress, Stage};
use crate::support::{caddy, shared_server};

const SCRIPT: &str = "/opt/cwh3/bin/cwh3-site-domains";
const UPDATING: &str = "Updating this Site's Domains. The Site page shows the progress.";
const BUSY: &str = "Wait for the current setup, Deployment or Revert to finish.";

/// The Site's main Domain, the extra ones, and the DNS record each needs.
pub async fn show(site: Site) -> laravel::Result<Page> {
    if site.is_console() {
        return Err(laravel::abort(404));
    }

    // The checks come first: they know which Domains to leave alone while Caddy gets a certificate.
    let statuses = domain_progress::of(&site).await?;
    let answering = statuses
        .iter()
        .filter(|status| status.check.status.is_some() || status.stage == Stage::CertificateBroken)
        .map(|status| status.check.domain.clone())
        .collect();
    let mut found: HashMap<String, Option<caddy::Certificate>> =
        caddy::certificates(answering).await.into_iter().collect();
    let certificates: Vec<DomainCertificate> = site
        .all_domains()
        .map(|domain| DomainCertificate {
            domain: domain.to_owned(),
            certificate: found.remove(domain).flatten(),
        })
        .collect();

    Ok(inertia::render(
        "sites/Domains",
        props! {
            is_busy => site.is_busy().await?,
            site,
            server_ip => shared_server::public_ipv4().await,
            certificates,
            statuses,
        },
    ))
}

/// How far each of the Site's Domains has come, which the pages that show it ask for every few
/// seconds while one is on its way.
pub async fn progress(site: Site) -> laravel::Result<laravel::http::Json<Vec<DomainProgress>>> {
    Ok(laravel::http::Json(domain_progress::of(&site).await?))
}

/// The certificate Caddy serves for one of the Site's Domains, if any.
#[derive(serde::Serialize)]
struct DomainCertificate {
    domain: String,
    certificate: Option<caddy::Certificate>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct AddDomain {
    #[transform(lowercase)]
    #[validate(
        required,
        regex(r"\A([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,}\z")
            .message("Enter a domain like www.example.com, without https://.")
    )]
    domain: String,
    #[validate(required, regex(r"\A(serve|redirect)\z"))]
    role: String,
}

/// Adds a Domain that serves the Site too or redirects to its main Domain.
pub async fn store(site: Site, session: Session, Valid(form): Valid<AddDomain>) -> laravel::Result<Redirect> {
    if site.is_console() {
        return Err(laravel::abort(404));
    }
    if site.is_busy().await? {
        invalid!(domain => BUSY);
    }
    if let Some(owner) = owner(&form.domain).await? {
        if owner == site.name {
            invalid!(domain => format!("{} is already one of this Site's Domains.", form.domain));
        }
        invalid!(domain => format!("{} already belongs to {owner}.", form.domain));
    }
    if site.all_domains().count() >= Site::MAX_DOMAINS {
        invalid!(domain => format!("A Site can have at most {} Domains.", Site::MAX_DOMAINS));
    }

    let mut site = site;
    let mut aliases = site.aliases.0.clone();
    let mut redirect_domains = site.redirect_domains.0.clone();
    if form.role == "serve" {
        aliases.push(form.domain);
    } else {
        redirect_domains.push(form.domain);
    }
    save(&mut site, aliases, redirect_domains).await?;
    SetUpSite::queue(&mut site).await?;
    session.flash("status", UPDATING);

    Ok(redirect!(show, &site))
}

#[derive(serde::Deserialize)]
pub struct DomainParams {
    domain: String,
}

/// Stops an extra Domain answering for the Site. The main Domain stays.
pub async fn destroy(site: Site, session: Session, Params(params): Params<DomainParams>) -> laravel::Result<Redirect> {
    if site.is_console() {
        return Err(laravel::abort(404));
    }

    if site.is_busy().await? {
        session.flash("status", BUSY);
        return Ok(redirect!(show, &site));
    }

    let aliases: Vec<String> = site
        .aliases
        .0
        .iter()
        .filter(|domain| **domain != params.domain)
        .cloned()
        .collect();
    let redirect_domains: Vec<String> = site
        .redirect_domains
        .0
        .iter()
        .filter(|domain| **domain != params.domain)
        .cloned()
        .collect();
    if aliases.len() == site.aliases.0.len() && redirect_domains.len() == site.redirect_domains.0.len() {
        return Ok(redirect!(show, &site));
    }

    let mut site = site;
    save(&mut site, aliases, redirect_domains).await?;
    SetUpSite::queue(&mut site).await?;
    session.flash("status", UPDATING);

    Ok(redirect!(show, &site))
}

/// The Site that answers on a Domain, served or redirected, if any.
pub async fn owner(domain: &str) -> laravel::Result<Option<String>> {
    Ok(Site::query()
        .get()
        .await?
        .into_iter()
        .find(|site| site.all_domains().any(|known| known == domain))
        .map(|site| site.name))
}

/// Sets the Site's main Domain and its extra Domains on the Shared Server. `Err` holds the
/// script's reason.
pub(crate) async fn apply(
    site: &Site,
    aliases: &[String],
    redirect_domains: &[String],
) -> laravel::Result<Result<(), String>> {
    let mut command = vec![
        "sudo".to_owned(),
        "-n".to_owned(),
        SCRIPT.to_owned(),
        site.name.clone(),
        "main".to_owned(),
        site.domain.clone(),
    ];
    for domain in aliases {
        command.extend(["serve".to_owned(), domain.clone()]);
    }
    for domain in redirect_domains {
        command.extend(["redirect".to_owned(), domain.clone()]);
    }

    let result = process::run(command).await?;
    if result.successful() {
        return Ok(Ok(()));
    }
    let reason = result
        .error_output()
        .trim()
        .lines()
        .last()
        .unwrap_or_default()
        .to_owned();
    tracing::error!(site = %site.name, %reason, "cwh3-site-domains failed");
    Ok(Err(reason))
}

async fn save(site: &mut Site, aliases: Vec<String>, redirect_domains: Vec<String>) -> laravel::Result<()> {
    update!(site {
        aliases: Json(aliases),
        redirect_domains: Json(redirect_domains),
    })
    .await
}
