use laravel::model::update;
use laravel::prelude::*;
use laravel::process::{self, Process};
use laravel::queue::{Queueable, job};

use crate::models::{SetupStatus, Site};
use crate::support::aws::{Aws, Refusal};
use crate::support::console_name;
use crate::support::route53;
use crate::support::site_cdn::{PUBLIC_FOLDER, SiteCdn};
use crate::support::site_environment;

const ENV_SCRIPT: &str = "/opt/cwh3/bin/cwh3-site-env";

/// Sets up a Site's CDN Service: gets a free HTTPS certificate for its CDN domain, creates a
/// CloudFront distribution that reads the public folder of the Site's private bucket, points the
/// domain at it and writes `AWS_URL` into the Site's `.env`, so its storage links use the CDN.
///
/// Every step is safe to repeat. For a domain that isn't in Route 53 the first run stops once it
/// has shown the certificate's record to add by hand, and running it again carries on from there.
#[derive(Queueable)]
pub struct SetUpSiteCdn {
    pub site: Site,
}

impl SetUpSiteCdn {
    /// Marks the CDN Service as waiting to be set up and queues it for the worker.
    pub async fn queue(site: &mut Site) -> laravel::Result<()> {
        update!(site {
            cdn_status: Some(SetupStatus::Queued),
            cdn_output: String::new(),
        })
        .await?;
        SetUpSiteCdn { site: site.clone() }.dispatch().await?;

        Ok(())
    }
}

#[job(timeout = 15.minutes())]
impl SetUpSiteCdn {
    async fn handle(self) -> laravel::Result<()> {
        let mut site = Site::find_or_fail(self.site.id).await?;
        if site.cdn_status != Some(SetupStatus::Queued) {
            return Ok(());
        }
        update!(site {
            cdn_status: Some(SetupStatus::Running),
            cdn_output: String::new(),
        })
        .await?;

        let Some(aws) = Aws::from_config() else {
            return finish(
                &mut site,
                SetupStatus::Failed,
                "The Console has no AWS key, so it can't reach Amazon CloudFront. Add it to the Console's .env first.",
            )
            .await;
        };
        if !site.can_use_cdn() {
            return finish(
                &mut site,
                SetupStatus::Failed,
                "Set up the Site's Storage first: the CDN serves files from its bucket.",
            )
            .await;
        }
        let Some(domain) = site.cdn_domain.clone().filter(|domain| !domain.is_empty()) else {
            return finish(&mut site, SetupStatus::Failed, "The CDN has no domain yet.").await;
        };

        let Some(console) = console_name::current() else {
            return finish(
                &mut site,
                SetupStatus::Failed,
                "The Console has no name and its APP_URL has no domain, one of which the CDN needs to mark what it creates as its own.",
            )
            .await;
        };

        match set_up(&mut site, aws, &domain, &console).await? {
            Ok(Some(line)) => finish(&mut site, SetupStatus::Failed, &line).await,
            Ok(None) => {
                let url = format!("https://{domain}");
                match write_url(&mut site, &url).await? {
                    Ok(()) => {
                        let line = format!(
                            "Done. Files in the bucket's {PUBLIC_FOLDER}/ folder are served at https://{domain}/{PUBLIC_FOLDER}/… \
                             once CloudFront has sent the settings to all its locations (the page shows when)."
                        );
                        finish(&mut site, SetupStatus::Succeeded, &line).await
                    }
                    Err(line) => finish(&mut site, SetupStatus::Failed, &line).await,
                }
            }
            Err(refusal) => finish(&mut site, SetupStatus::Failed, &refusal.message).await,
        }
    }

    async fn failed(self, error: &laravel::Error) -> laravel::Result<()> {
        let mut site = Site::find_or_fail(self.site.id).await?;
        if site.is_setting_up_cdn() {
            finish(
                &mut site,
                SetupStatus::Failed,
                &format!("Setting up the CDN stopped: {error}"),
            )
            .await?;
        }

        Ok(())
    }
}

/// The steps that talk to AWS. `Ok(Some(line))` is a stop that a later run carries on from, such
/// as a certificate record still to be added by hand.
async fn set_up(
    site: &mut Site,
    aws: Aws,
    domain: &str,
    console: &str,
) -> laravel::Result<Result<Option<String>, Refusal>> {
    let cdn = SiteCdn::new(aws);
    let in_route53 = route53::holds(domain).await;
    let mut lines = Vec::new();

    let certificate = cdn
        .certificate(domain, site.cdn_certificate_arn.as_deref(), &mut lines)
        .await;
    log(site, &lines.join("\n")).await?;
    lines.clear();
    let mut certificate = match certificate {
        Ok(certificate) => certificate,
        Err(refusal) => return Ok(Err(refusal)),
    };
    update!(site {
        cdn_certificate_arn: Some(certificate.arn.clone())
    })
    .await?;

    if certificate.status == "PENDING_VALIDATION" {
        let Some((name, value)) = certificate.record.clone() else {
            return Ok(Ok(Some(
                "AWS Certificate Manager hasn't said which record it checks yet. Try again in a minute.".to_owned(),
            )));
        };
        match route53::add_cname(&name, &value).await {
            Ok(line) => log(site, &line).await?,
            Err(reason) => return Ok(Ok(Some(reason))),
        }
        if !in_route53 {
            return Ok(Ok(Some(format!(
                "Not finished yet: add that CNAME record ({name} → {value}) where {domain}'s DNS is kept, then press \
                 Try again. AWS checks for it every few minutes and gives up after 72 hours."
            ))));
        }
        log(
            site,
            "Waiting for AWS Certificate Manager to see the record and issue the certificate…",
        )
        .await?;
        certificate.status = match cdn.wait_until_issued(&certificate.arn).await {
            Ok(status) => status,
            Err(refusal) => return Ok(Err(refusal)),
        };
    }
    if certificate.status != "ISSUED" {
        return Ok(Ok(Some(if certificate.status == "PENDING_VALIDATION" {
            "The certificate isn't issued yet. AWS checks for the record every few minutes; press Try again shortly."
                .to_owned()
        } else {
            format!(
                "AWS Certificate Manager won't issue the certificate (status {}). Check the certificate in the AWS console.",
                certificate.status
            )
        })));
    }
    log(site, "The HTTPS certificate is issued. It renews by itself.").await?;

    let bucket = site.storage_bucket.clone().unwrap_or_default();
    let steps = async {
        let control = cdn.origin_access_control(site, &mut lines).await?;
        let distribution = cdn
            .distribution(site, domain, &certificate.arn, &control, &bucket, console, &mut lines)
            .await?;
        Ok::<_, Refusal>(distribution)
    };
    let distribution = steps.await;
    log(site, &lines.join("\n")).await?;
    lines.clear();
    let distribution = match distribution {
        Ok(distribution) => distribution,
        Err(refusal) => return Ok(Err(refusal)),
    };
    update!(site {
        cdn_distribution_id: Some(distribution.id.clone()),
        cdn_distribution_domain: Some(distribution.domain.clone()),
    })
    .await?;

    let allowed = cdn.allow_distribution(&bucket, &distribution.arn, &mut lines).await;
    log(site, &lines.join("\n")).await?;
    if let Err(refusal) = allowed {
        return Ok(Err(refusal));
    }
    match route53::point_at_cloudfront(domain, &distribution.domain).await {
        Ok(line) => log(site, &line).await?,
        Err(reason) => return Ok(Ok(Some(reason))),
    }

    Ok(Ok(None))
}

/// Sets `AWS_URL` in the Site's `.env`, which its S3 disk uses for its links. `Err` holds why not.
async fn write_url(site: &mut Site, url: &str) -> laravel::Result<Result<(), String>> {
    let read = process::run(["sudo", "-n", ENV_SCRIPT, &site.name, "show"]).await?;
    if read.failed() {
        return Ok(Err(
            "The Site's .env couldn't be read, so AWS_URL wasn't set. Everything else is set up: press Run again."
                .to_owned(),
        ));
    }
    let current = read.output().into_owned();
    let line = format!("AWS_URL={url}");
    let updated = with_setting(&current, "AWS_URL", &line);
    if updated == current {
        log(site, &format!("AWS_URL in the Site's .env is already {url}.")).await?;
        return Ok(Ok(()));
    }

    let result = Process::new([
        "sudo",
        "-n",
        ENV_SCRIPT,
        &site.name,
        "save",
        &site_environment::sha256(&current),
    ])
    .input(updated)
    .timeout(2.minutes())
    .run()
    .await?;
    log(site, format!("{}{}", result.output(), result.error_output()).trim()).await?;
    if result.failed() {
        tracing::error!(site = %site.name, "cwh3-site-env save failed while setting AWS_URL");
        return Ok(Err(
            "Setting AWS_URL in the Site's .env failed. Everything else is set up: press Run again.".to_owned(),
        ));
    }
    log(
        site,
        &format!("Set AWS_URL={url} in the Site's .env, so its storage links use the CDN."),
    )
    .await?;

    Ok(Ok(()))
}

/// The `.env` with `key` set to `line`: the existing line replaced, or a new one at the end.
fn with_setting(contents: &str, key: &str, line: &str) -> String {
    let prefix = format!("{key}=");
    if contents.lines().any(|existing| existing.starts_with(&prefix)) {
        let mut updated: String = contents
            .lines()
            .map(|existing| if existing.starts_with(&prefix) { line } else { existing })
            .collect::<Vec<_>>()
            .join("\n");
        if contents.ends_with('\n') {
            updated.push('\n');
        }
        return updated;
    }
    format!("{}\n{line}\n", contents.trim_end_matches('\n'))
}

async fn log(site: &mut Site, line: &str) -> laravel::Result<()> {
    if line.is_empty() {
        return Ok(());
    }
    let output = if site.cdn_output.is_empty() {
        line.to_owned()
    } else {
        format!("{}\n{line}", site.cdn_output)
    };
    update!(site { cdn_output: output }).await?;

    Ok(())
}

async fn finish(site: &mut Site, status: SetupStatus, line: &str) -> laravel::Result<()> {
    log(site, line).await?;
    update!(site {
        cdn_status: Some(status)
    })
    .await?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::with_setting;

    #[test]
    fn an_existing_setting_is_replaced_in_place() {
        assert_eq!(
            with_setting("A=1\nAWS_URL=old\nB=2\n", "AWS_URL", "AWS_URL=https://cdn.example.com"),
            "A=1\nAWS_URL=https://cdn.example.com\nB=2\n"
        );
    }

    #[test]
    fn a_missing_setting_is_added_at_the_end() {
        assert_eq!(
            with_setting("A=1", "AWS_URL", "AWS_URL=https://cdn.example.com"),
            "A=1\nAWS_URL=https://cdn.example.com\n"
        );
    }
}
