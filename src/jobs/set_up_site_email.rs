use laravel::db::Json;
use laravel::model::update;
use laravel::prelude::*;
use laravel::process::Process;
use laravel::queue::{Queueable, job};

use crate::models::{SetupStatus, Site};
use crate::support::aws::{Aws, Refusal};
use crate::support::console_name;
use crate::support::site_aws::SiteAws;
use crate::support::site_email::{self, SiteEmail};

const SCRIPT: &str = "/opt/cwh3/bin/cwh3-site-email";

/// Sets up a Site's Email Service: adds each of its sending domains to Amazon SES with its DKIM
/// records in Route 53, makes sure the Site's IAM user is this Console's and lets it send from
/// those domains alone, and writes the SES settings and a new key into its `.env` with
/// `cwh3-site-email`. Every step is safe to repeat, so a failed setup is simply run again, as is
/// one for a Site that has gained a Domain since; each run gives the Site a new key.
///
/// The Console's own Email Service, which sends its alerts, is set up the same way, but its key goes
/// into its database: its `.env` holds the key it manages AWS with.
#[derive(Queueable)]
pub struct SetUpSiteEmail {
    pub site: Site,
}

impl SetUpSiteEmail {
    /// Marks the Email Service as waiting to be set up and queues it for the worker.
    pub async fn queue(site: &mut Site) -> laravel::Result<()> {
        update!(site {
            email_status: Some(SetupStatus::Queued),
            email_output: String::new(),
        })
        .await?;
        SetUpSiteEmail { site: site.clone() }.dispatch().await?;

        Ok(())
    }
}

#[job(timeout = 5.minutes())]
impl SetUpSiteEmail {
    async fn handle(self) -> laravel::Result<()> {
        let mut site = Site::find_or_fail(self.site.id).await?;
        if site.email_status != Some(SetupStatus::Queued) || !site.can_use_email() {
            return Ok(());
        }
        update!(site {
            email_status: Some(SetupStatus::Running),
            email_output: String::new(),
        })
        .await?;

        let Some(aws) = Aws::from_config() else {
            return finish(
                &mut site,
                SetupStatus::Failed,
                "The Console has no AWS key, so it can't reach Amazon SES. Add it to the Console's .env first.",
            )
            .await;
        };
        let Some(console) = console_name::current() else {
            return finish(
                &mut site,
                SetupStatus::Failed,
                "The Console has no name and its APP_URL has no domain, one of which Email needs to mark the Site's IAM user as its own.",
            )
            .await;
        };
        let domains = site_email::domains_for(&site).await;
        if domains.is_empty() {
            return finish(
                &mut site,
                SetupStatus::Failed,
                "The Site has no Domain to send email from.",
            )
            .await;
        }
        update!(site {
            email_domains: Json(domains.clone())
        })
        .await?;

        match set_up(&mut site, aws, &console, &domains).await? {
            Ok(()) => {
                finish(
                    &mut site,
                    SetupStatus::Succeeded,
                    "Done. It can send once SES has found the DKIM records, which it checks for by itself. \
                     AWS says DNS changes can take up to 72 hours to spread.",
                )
                .await
            }
            Err(refusal) => finish(&mut site, SetupStatus::Failed, &refusal.message).await,
        }
    }

    async fn failed(self, error: &laravel::Error) -> laravel::Result<()> {
        let mut site = Site::find_or_fail(self.site.id).await?;
        if site.is_setting_up_email() {
            finish(
                &mut site,
                SetupStatus::Failed,
                &format!("Setting up email stopped: {error}"),
            )
            .await?;
        }

        Ok(())
    }
}

/// The steps that talk to AWS. The IAM user is checked before anything about it changes, so a
/// user that turns out not to be this Console's is left as it was.
async fn set_up(site: &mut Site, aws: Aws, console: &str, domains: &[String]) -> laravel::Result<Result<(), Refusal>> {
    let mut users = SiteAws::new(aws.clone());
    let email = SiteEmail::new(aws);
    let mut lines = Vec::new();

    let user = match users.ensure_user(site, console).await {
        Ok(line) => line,
        Err(refusal) => return Ok(Err(refusal)),
    };
    log(site, &user).await?;

    let steps = async {
        for domain in domains {
            email.verify_domain(domain, &mut lines).await?;
        }
        email.allow_site_user(&mut users, site, domains, &mut lines).await?;
        users.new_key(site).await
    };
    let key = steps.await;
    log(site, &lines.join("\n")).await?;
    let key = match key {
        Ok(key) => key,
        Err(refusal) => return Ok(Err(refusal)),
    };
    log(
        site,
        "Gave the Site's IAM user a new access key; its earlier keys were deleted.",
    )
    .await?;

    if site.is_console() {
        update!(site {
            email_key_id: key.id,
            email_secret: key.secret,
        })
        .await?;
        return Ok(Ok(()));
    }

    let from = site_email::from_address(&domains[0]);
    let result = Process::new(["sudo", "-n", SCRIPT, &site.name, &from, &domains.join(",")])
        .input(format!("{}\n{}\n", key.id, key.secret))
        .timeout(2.minutes())
        .run()
        .await?;
    log(site, format!("{}{}", result.output(), result.error_output()).trim()).await?;
    if result.failed() {
        tracing::error!(site = %site.name, "cwh3-site-email failed");
        return Ok(Err(Refusal {
            code: None,
            message: "Writing the email settings into the Site's .env failed.".to_owned(),
        }));
    }

    Ok(Ok(()))
}

async fn log(site: &mut Site, line: &str) -> laravel::Result<()> {
    if line.is_empty() {
        return Ok(());
    }
    let output = if site.email_output.is_empty() {
        line.to_owned()
    } else {
        format!("{}\n{line}", site.email_output)
    };
    update!(site { email_output: output }).await?;

    Ok(())
}

async fn finish(site: &mut Site, status: SetupStatus, line: &str) -> laravel::Result<()> {
    log(site, line).await?;
    update!(site {
        email_status: Some(status)
    })
    .await?;

    Ok(())
}
