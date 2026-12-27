use laravel::model::update;
use laravel::prelude::*;
use laravel::process::Process;
use laravel::queue::{Queueable, job};

use crate::models::{SetupStatus, Site};
use crate::support::aws::{Aws, Refusal};
use crate::support::console_name;
use crate::support::site_aws::SiteAws;
use crate::support::site_storage::{self, RESERVED_NAME, SiteStorage};

const SCRIPT: &str = "/opt/cwh3/bin/cwh3-site-storage";

/// Sets up a Site's Storage Service: makes sure its IAM user and S3 bucket are this Console's,
/// creates whichever is missing, lets the Site's Domains use the bucket from the browser, lets the
/// Site's IAM user use that bucket alone, and writes the bucket and a new key into its `.env`
/// with `cwh3-site-storage`. Every step is safe to repeat, so a failed setup is simply run again;
/// each run gives the Site a new key.
#[derive(Queueable)]
pub struct SetUpSiteStorage {
    pub site: Site,
}

impl SetUpSiteStorage {
    /// Marks the Storage Service as waiting to be set up and queues it for the worker.
    pub async fn queue(site: &mut Site) -> laravel::Result<()> {
        update!(site {
            storage_status: Some(SetupStatus::Queued),
            storage_output: String::new(),
        })
        .await?;
        SetUpSiteStorage { site: site.clone() }.dispatch().await?;

        Ok(())
    }
}

#[job(timeout = 5.minutes())]
impl SetUpSiteStorage {
    async fn handle(self) -> laravel::Result<()> {
        let mut site = Site::find_or_fail(self.site.id).await?;
        if site.storage_status != Some(SetupStatus::Queued) || !site.can_use_storage() {
            return Ok(());
        }
        update!(site {
            storage_status: Some(SetupStatus::Running),
            storage_output: String::new(),
        })
        .await?;

        let Some(aws) = Aws::from_config() else {
            return finish(
                &mut site,
                SetupStatus::Failed,
                "The Console has no AWS key, so it can't reach Amazon S3. Add it to the Console's .env first.",
            )
            .await;
        };
        if site.name == RESERVED_NAME {
            let line = format!(
                "A Site called \"{RESERVED_NAME}\" can't have Storage: its bucket name is the database backups' bucket."
            );
            return finish(&mut site, SetupStatus::Failed, &line).await;
        }
        let Some(console) = console_name::current() else {
            return finish(
                &mut site,
                SetupStatus::Failed,
                "The Console has no name and its APP_URL has no domain, one of which Storage needs to mark what it creates as its own.",
            )
            .await;
        };

        match set_up(&mut site, aws, &console).await? {
            Ok(()) => {
                finish(
                    &mut site,
                    SetupStatus::Succeeded,
                    "Done. The Site's default disk is now its S3 bucket.",
                )
                .await
            }
            Err(refusal) => finish(&mut site, SetupStatus::Failed, &refusal.message).await,
        }
    }

    async fn failed(self, error: &laravel::Error) -> laravel::Result<()> {
        let mut site = Site::find_or_fail(self.site.id).await?;
        if site.is_setting_up_storage() {
            finish(
                &mut site,
                SetupStatus::Failed,
                &format!("Setting up storage stopped: {error}"),
            )
            .await?;
        }

        Ok(())
    }
}

/// The steps that talk to AWS, in an order that changes nothing when the IAM user or the bucket
/// turns out not to be this Console's.
async fn set_up(site: &mut Site, aws: Aws, console: &str) -> laravel::Result<Result<(), Refusal>> {
    let mut users = SiteAws::new(aws.clone());
    let storage = SiteStorage::new(aws);
    let mut lines = Vec::new();

    let account = match users.account_id().await {
        Ok(account) => account,
        Err(refusal) => return Ok(Err(refusal)),
    };
    let bucket = site_storage::bucket_name(site, &account);
    update!(site {
        storage_bucket: Some(bucket.clone())
    })
    .await?;

    let user = match users.ensure_user(site, console).await {
        Ok(line) => line,
        Err(refusal) => return Ok(Err(refusal)),
    };
    log(site, &user).await?;

    let steps = async {
        storage.create_bucket(&bucket, console, &mut lines).await?;
        storage
            .allow_domains(&bucket, &site.served_domains(), &mut lines)
            .await?;
        storage.allow_site_user(&users, site, &bucket, &mut lines).await?;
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

    let result = Process::new(["sudo", "-n", SCRIPT, &site.name, &bucket])
        .input(format!("{}\n{}\n", key.id, key.secret))
        .timeout(2.minutes())
        .run()
        .await?;
    log(site, format!("{}{}", result.output(), result.error_output()).trim()).await?;
    if result.failed() {
        tracing::error!(site = %site.name, "cwh3-site-storage failed");
        return Ok(Err(Refusal {
            code: None,
            message: "Writing the storage settings into the Site's .env failed.".to_owned(),
        }));
    }

    Ok(Ok(()))
}

/// Lets the Site's Domains use its bucket again after they change, when Storage is set up.
pub async fn follow_domains(site: &Site) -> laravel::Result<Option<String>> {
    let (Some(bucket), Some(SetupStatus::Succeeded), Some(aws)) =
        (site.storage_bucket.as_deref(), site.storage_status, Aws::from_config())
    else {
        return Ok(None);
    };
    let mut lines = Vec::new();
    Ok(Some(
        match SiteStorage::new(aws)
            .allow_domains(bucket, &site.served_domains(), &mut lines)
            .await
        {
            Ok(()) => lines.join("\n"),
            Err(refusal) => format!("The Site's S3 bucket couldn't follow its Domains: {refusal}"),
        },
    ))
}

async fn log(site: &mut Site, line: &str) -> laravel::Result<()> {
    if line.is_empty() {
        return Ok(());
    }
    let output = if site.storage_output.is_empty() {
        line.to_owned()
    } else {
        format!("{}\n{line}", site.storage_output)
    };
    update!(site { storage_output: output }).await?;

    Ok(())
}

async fn finish(site: &mut Site, status: SetupStatus, line: &str) -> laravel::Result<()> {
    log(site, line).await?;
    update!(site {
        storage_status: Some(status)
    })
    .await?;

    Ok(())
}
