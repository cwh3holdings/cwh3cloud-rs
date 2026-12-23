use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde::Serialize;

use crate::jobs::SetUpSiteEmail;
use crate::models::{SetupStatus, Site};
use crate::support::alerts;
use crate::support::aws::Aws;
use crate::support::site_email::{self, Identity, SiteEmail};

/// A domain the Site sends from, as SES has it: `None` when SES doesn't have it or can't be asked.
#[derive(Serialize)]
struct SendingDomain {
    domain: String,
    identity: Option<Identity>,
}

/// The Site's Email Service: what setting it up does, each sending domain as SES has it, whether
/// the account is still in SES's sandbox, and the setup log.
pub async fn show(site: Site) -> laravel::Result<Page> {
    let aws = Aws::from_config();
    let is_configured = aws.is_some();
    let domains_to_send_from = site_email::domains_for(&site).await;
    let sending_domains = site.email_domains.0.clone();
    let mut domains = Vec::new();
    let mut account = None;
    if let Some(aws) = aws {
        let email = SiteEmail::new(aws);
        for domain in &sending_domains {
            domains.push(SendingDomain {
                domain: domain.clone(),
                identity: email.identity(domain).await.ok().flatten(),
            });
        }
        account = email.account().await;
    } else {
        domains = sending_domains
            .iter()
            .map(|domain| SendingDomain {
                domain: domain.clone(),
                identity: None,
            })
            .collect();
    }
    let is_finished = matches!(site.email_status, Some(SetupStatus::Succeeded | SetupStatus::Failed));
    let new_domains: Vec<String> = if is_configured && is_finished {
        domains_to_send_from
            .iter()
            .filter(|domain| !sending_domains.contains(domain))
            .cloned()
            .collect()
    } else {
        Vec::new()
    };
    let from_address = sending_domains.first().map(|domain| {
        if site.is_console() {
            alerts::address_at(domain)
        } else {
            site_email::from_address(domain)
        }
    });

    Ok(inertia::render(
        "sites/Email",
        props! {
            account,
            can_use_email => site.can_use_email(),
            domains_to_send_from,
            domains,
            from_address,
            is_busy => site.is_setting_up_email(),
            is_configured,
            is_console => site.is_console(),
            new_domains,
            sending_domains,
            site,
        },
    ))
}

/// Sets up the Email Service, or runs it again.
pub async fn set_up(mut site: Site, session: Session) -> laravel::Result<Redirect> {
    if !site.can_use_email() {
        session.flash(
            "status",
            "Email can be set up once the Site itself has been set up and has a Domain.".to_owned(),
        );
    } else if Aws::from_config().is_none() {
        session.flash(
            "status",
            "The Console has no AWS key, so it can't reach Amazon SES.".to_owned(),
        );
    } else if !site.is_setting_up_email() {
        SetUpSiteEmail::queue(&mut site).await?;
    }

    Ok(redirect!(show, &site))
}
