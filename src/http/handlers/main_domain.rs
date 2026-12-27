use laravel::db::Json;
use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::http::handlers::domains;
use crate::jobs::SetUpSite;
use crate::models::Site;
use crate::support::{console_name, domain_check};

const BUSY: &str = "Wait for the current setup, Deployment or Revert to finish.";
const NEEDS_NAME: &str = "Give this Console a name on its Console name page first. Until it has one, its things in AWS are marked with its main Domain.";

#[laravel::input]
#[validate(authenticated)]
pub struct MakeMain {
    #[transform(lowercase)]
    #[validate(required)]
    domain: String,
}

/// Makes one of the Site's extra Domains its main one. The old main Domain keeps serving the Site
/// until it is removed, redirects go to the new main Domain, and the Site's setup then moves
/// `APP_URL` in its `.env` to the new one.
pub async fn update(site: Site, session: Session, Valid(form): Valid<MakeMain>) -> laravel::Result<Redirect> {
    if site.is_busy().await? {
        invalid!(domain => BUSY);
    }
    // Without a name, the Console finds what it made in AWS by its main Domain.
    if site.is_console() && console_name::chosen().is_none() {
        invalid!(domain => NEEDS_NAME);
    }
    let domain = form.domain;
    if domain == site.domain {
        invalid!(domain => format!("{domain} is already the main Domain."));
    }
    if !site.aliases.0.contains(&domain) && !site.redirect_domains.0.contains(&domain) {
        invalid!(domain => format!("Add {domain} to this Site first, then make it the main Domain."));
    }
    // The main Domain is the Site's own address (APP_URL), so it has to work before it takes over.
    let reachable = domain_check::check([domain.clone()])
        .await
        .first()
        .is_some_and(|status| status.status.is_some());
    if !reachable {
        invalid!(domain => format!(
            "{domain} doesn't answer over HTTPS yet, so it can't be the main Domain. Check its DNS record and certificate on the Caddy page."
        ));
    }

    let mut site = site;
    let old = site.domain.clone();
    let aliases: Vec<String> = std::iter::once(old.clone())
        .chain(site.aliases.0.iter().filter(|known| **known != domain).cloned())
        .collect();
    let redirect_domains: Vec<String> = site
        .redirect_domains
        .0
        .iter()
        .filter(|known| **known != domain)
        .cloned()
        .collect();
    // After a failed change, APP_URL may still name the Domain before that one.
    let replaced = site.replaced_domain.clone().unwrap_or(old.clone());
    update!(site {
        domain: domain.clone(),
        aliases: Json(aliases),
        redirect_domains: Json(redirect_domains),
        replaced_domain: Some(replaced),
    })
    .await?;
    SetUpSite::queue(&mut site).await?;
    session.flash(
        "status",
        format!("Making {domain} the main Domain. {old} keeps serving the Site until you remove it."),
    );

    Ok(redirect!(domains::show, &site))
}
