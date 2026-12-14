use laravel::db::Json;
use laravel::inertia::{self, Page, props};
use laravel::model::update;
use laravel::prelude::*;
use laravel::process;
use laravel::validation::invalid;

use crate::models::Site;
use crate::support::route53::{self, Problem};
use crate::support::shared_server;

const SCRIPT: &str = "/opt/cwh3/bin/cwh3-site-domains";

/// The Site's main Domain, the extra ones, and the DNS record each needs.
pub async fn show(site: Site) -> laravel::Result<Page> {
    if site.is_console() {
        return Err(laravel::abort(404));
    }

    Ok(inertia::render(
        "sites/Domains",
        props! {
            site,
            server_ip => shared_server::public_ipv4().await,
        },
    ))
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
    if let Some(owner) = owner(&form.domain).await? {
        if owner == site.name {
            invalid!(domain => format!("{} is already one of this Site's Domains.", form.domain));
        }
        invalid!(domain => format!("{} already belongs to {owner}.", form.domain));
    }
    if site.all_domains().count() >= Site::MAX_DOMAINS {
        invalid!(domain => format!("A Site can have at most {} Domains.", Site::MAX_DOMAINS));
    }

    let dns = match point_dns(&form.domain).await? {
        Ok(note) => note,
        Err(reason) => invalid!(domain => reason),
    };

    let mut aliases = site.aliases.0.clone();
    let mut redirect_domains = site.redirect_domains.0.clone();
    if form.role == "serve" {
        aliases.push(form.domain);
    } else {
        redirect_domains.push(form.domain);
    }
    if let Err(reason) = apply(&site, &aliases, &redirect_domains).await? {
        invalid!(domain => format!("The Shared Server couldn't change the Domains. {reason}"));
    }
    save(site.clone(), aliases, redirect_domains).await?;
    let mut status = "Domain added. Caddy gets its HTTPS certificate once its DNS points here.".to_owned();
    if let Some(note) = dns {
        status = format!("{status} {note}");
    }
    session.flash("status", status);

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

    match apply(&site, &aliases, &redirect_domains).await? {
        Ok(()) => {
            save(site.clone(), aliases, redirect_domains).await?;
            session.flash("status", format!("{} no longer answers for this Site.", params.domain));
        }
        Err(reason) => session.flash(
            "status",
            format!("The Shared Server couldn't change the Domains. {reason}"),
        ),
    }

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

/// Points a new Domain at the Shared Server in Route 53, like a person would add its A record.
/// `Err` holds why the Domain can't be used; `Ok` holds anything worth telling the person.
pub(crate) async fn point_dns(domain: &str) -> laravel::Result<Result<Option<String>, String>> {
    Ok(match route53::point_at_server(domain).await? {
        Ok(outcome) => Ok(outcome.describe(domain)),
        Err(Problem::InUse(reason)) => Err(reason),
        Err(Problem::Failed(reason)) => Ok(Some(format!("{reason} Add {domain}'s A record yourself."))),
    })
}

/// Sets the Site's extra Domains on the Shared Server. `Err` holds the script's reason.
async fn apply(site: &Site, aliases: &[String], redirect_domains: &[String]) -> laravel::Result<Result<(), String>> {
    let mut command = vec!["sudo".to_owned(), "-n".to_owned(), SCRIPT.to_owned(), site.name.clone()];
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

async fn save(mut site: Site, aliases: Vec<String>, redirect_domains: Vec<String>) -> laravel::Result<()> {
    update!(site {
        aliases: Json(aliases),
        redirect_domains: Json(redirect_domains),
    })
    .await
}
