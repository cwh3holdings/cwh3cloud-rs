use laravel::inertia::{self, Page, props};
use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::http::handlers::domains;
use crate::jobs::SetUpSiteCdn;
use crate::models::Site;
use crate::support::aws::Aws;
use crate::support::shared_server;
use crate::support::site_cdn::{self, PUBLIC_FOLDER, SiteCdn};

/// The Site's CDN Service: what setting it up does, its domain and whether CloudFront has finished
/// sending its settings, clearing its cache, and the setup log.
pub async fn show(site: Site) -> laravel::Result<Page> {
    if site.is_console() {
        return Err(laravel::abort(404));
    }
    let aws = Aws::from_config();
    let is_configured = aws.is_some();
    let distribution_status = match (aws, &site.cdn_distribution_id) {
        (Some(aws), Some(id)) if !id.is_empty() => SiteCdn::new(aws).distribution_status(id).await,
        _ => None,
    };
    let domain = site
        .cdn_domain
        .clone()
        .unwrap_or_else(|| site_cdn::suggested_domain(&site));

    Ok(inertia::render(
        "sites/Cdn",
        props! {
            can_use_cdn => site.can_use_cdn(),
            can_use_storage => site.can_use_storage(),
            distribution_status,
            domain,
            is_busy => site.is_setting_up_cdn(),
            is_configured,
            public_folder => PUBLIC_FOLDER,
            site,
        },
    ))
}

#[laravel::input]
#[validate(authenticated)]
pub struct SetUpCdn {
    #[transform(lowercase)]
    domain: Option<String>,
}

/// Sets up the CDN Service, or runs it again. The domain can only be chosen the first time.
pub async fn set_up(mut site: Site, session: Session, Valid(form): Valid<SetUpCdn>) -> laravel::Result<Redirect> {
    if site.is_console() {
        return Err(laravel::abort(404));
    }
    if !site.can_use_cdn() {
        session.flash(
            "status",
            "The CDN serves files from the Site's bucket, so set up Storage first.".to_owned(),
        );
        return Ok(redirect!(show, &site));
    }
    if Aws::from_config().is_none() {
        session.flash(
            "status",
            "The Console has no AWS key, so it can't reach Amazon CloudFront.".to_owned(),
        );
        return Ok(redirect!(show, &site));
    }
    if site.is_setting_up_cdn() {
        return Ok(redirect!(show, &site));
    }

    if site.cdn_domain.is_none() {
        let domain = form.domain.unwrap_or_default().trim().to_owned();
        if let Some(problem) = problem_with_domain(&domain).await? {
            invalid!(domain => problem);
        }
        update!(site {
            cdn_domain: Some(domain)
        })
        .await?;
    }
    SetUpSiteCdn::queue(&mut site).await?;

    Ok(redirect!(show, &site))
}

/// Asks CloudFront to drop every file it has cached for the Site.
pub async fn clear_cache(site: Site, session: Session) -> laravel::Result<Redirect> {
    if site.is_console() {
        return Err(laravel::abort(404));
    }
    let id = site.cdn_distribution_id.clone().filter(|id| !id.is_empty());
    if let (Some(aws), Some(id)) = (Aws::from_config(), id) {
        let message = match SiteCdn::new(aws).clear_cache(&id).await {
            Ok(invalidation) => format!(
                "CloudFront is clearing its cached copies from all its locations (invalidation {invalidation}). \
                 The next request for each file gets it from the bucket again."
            ),
            Err(refusal) => format!("CloudFront refused: {}", refusal.message),
        };
        session.flash("status", message);
    }

    Ok(redirect!(show, &site))
}

/// Why the domain can't be the Site's CDN domain, or `None` when it can.
async fn problem_with_domain(domain: &str) -> laravel::Result<Option<String>> {
    if domain.len() > 253 || !is_domain(domain) {
        return Ok(Some("Enter a domain such as cdn.example.com.".to_owned()));
    }
    if shared_server::console_domain().as_deref() == Some(domain) {
        return Ok(Some(format!("{domain} is the Console's own domain.")));
    }
    if let Some(owner) = domains::owner(domain).await? {
        return Ok(Some(format!(
            "{domain} is already a Domain of {owner}, so it can't also serve files."
        )));
    }
    let taken = Site::query()
        .get()
        .await?
        .into_iter()
        .any(|site| site.cdn_domain.as_deref() == Some(domain));
    if taken {
        return Ok(Some(format!("{domain} is already another Site's CDN.")));
    }

    Ok(None)
}

/// Whether the text is a lowercase domain name with at least two labels, like cdn.example.com.
pub(super) fn is_domain(domain: &str) -> bool {
    let labels: Vec<&str> = domain.split('.').collect();
    if labels.len() < 2 {
        return false;
    }
    let top = labels[labels.len() - 1];
    let top_ok = top.len() >= 2 && top.chars().all(|c| c.is_ascii_lowercase());
    let label_ok = |label: &&str| {
        !label.is_empty()
            && label.len() <= 63
            && label
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            && !label.starts_with('-')
            && !label.ends_with('-')
    };

    top_ok && labels[..labels.len() - 1].iter().all(label_ok)
}

#[cfg(test)]
mod tests {
    use super::is_domain;

    #[test]
    fn only_plain_domain_names_are_accepted() {
        assert!(is_domain("cdn.example.com"));
        assert!(is_domain("files-1.example.co"));
        assert!(!is_domain("example"));
        assert!(!is_domain("https://cdn.example.com"));
        assert!(!is_domain("-cdn.example.com"));
        assert!(!is_domain("cdn..example.com"));
        assert!(!is_domain("cdn.example.c0m"));
    }
}
