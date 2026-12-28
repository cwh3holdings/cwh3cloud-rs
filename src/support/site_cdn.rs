//! A Site's CDN Service: serves the public files in its S3 bucket from Amazon CloudFront on a
//! domain of its own, such as cdn.example.com.
//!
//! The bucket stays private. CloudFront reads it with an Origin Access Control, and the bucket's
//! policy lets that one distribution read the `public/` folder and nothing else. A policy that
//! only names one distribution isn't public to S3, so the bucket keeps blocking public access.
//!
//! The HTTPS certificate is a free one from AWS Certificate Manager, which CloudFront needs in
//! us-east-1. ACM issues it once a CNAME record proves the domain is the account's; in Route 53
//! the Console adds it, and for a domain elsewhere it is shown to add by hand.
//!
//! See <https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/private-content-restricting-access-to-s3.html>.

use laravel::prelude::*;
use laravel::time::Timestamp;
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::models::Site;
use crate::support::aws::{Aws, REGION, Refusal, Request, blocks, escape, first, hex, unescape};
use crate::support::route53::{self, Deleted, Kept};
use crate::support::site_aws::{OWNER_TAG, needs_label};
use crate::support::site_storage::SiteStorage;

/// The folder in the Site's bucket that the CDN serves. The rest of the bucket stays private.
pub const PUBLIC_FOLDER: &str = "public";

/// CloudFront's managed cache policy CachingOptimized: no query strings or cookies in the cache
/// key, and files kept for a day unless they say otherwise with Cache-Control.
/// See <https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/using-managed-cache-policies.html>.
const CACHE_POLICY: &str = "658327ea-f89d-4fab-a63d-7e88639e58f6";

/// CloudFront's managed response headers policy SimpleCORS, which lets pages on any website load
/// the files. See <https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/using-managed-response-headers-policies.html>.
const RESPONSE_HEADERS_POLICY: &str = "60669652-455b-4ae9-85a4-c4c02393f86c";

const CLOUDFRONT: &str = "cloudfront.amazonaws.com";
const VERSION: &str = "2020-05-31";
const ORIGIN_ID: &str = "site-bucket";

/// How long to wait for ACM to issue a certificate whose record is in Route 53.
const WAIT_SECONDS: u64 = 10;
const WAIT_ATTEMPTS: u64 = 60;

/// A certificate in ACM and the record it checks before issuing it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Certificate {
    pub arn: String,
    /// ACM's status, such as `PENDING_VALIDATION` or `ISSUED`.
    pub status: String,
    /// The CNAME record's name and value, once ACM has said which.
    pub record: Option<(String, String)>,
}

/// A CloudFront distribution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Distribution {
    pub id: String,
    pub arn: String,
    /// Its own name, such as d111111abcdef8.cloudfront.net.
    pub domain: String,
}

/// How far removing a Site's CDN is.
#[derive(Debug, PartialEq, Eq)]
pub enum CdnRemoval {
    /// AWS needs a few minutes before the next step. Holds what for.
    Waits(String),
    Done {
        /// What was left alone, and why.
        kept: Vec<String>,
        /// Why the CDN domain's own DNS record was, if it was.
        record: Option<Kept>,
    },
}

enum CertificateRemoval {
    /// AWS still counts something as using it.
    Waits,
    /// Holds what was left alone, and why.
    Done(Vec<String>),
}

/// The CDN domain the page suggests: `cdn.` on the Site's main Domain, without a leading `www.`.
pub fn suggested_domain(site: &Site) -> String {
    if site.domain.is_empty() {
        return String::new();
    }
    format!("cdn.{}", site.domain.strip_prefix("www.").unwrap_or(&site.domain))
}

/// The name of the Site's Origin Access Control.
pub fn origin_access_control_name(site: &Site) -> String {
    format!("cwh3cloud-{}", site.name.replace('_', "-"))
}

/// The bucket policy that lets one distribution read the bucket's public folder, and nothing else.
pub fn bucket_policy(bucket: &str, distribution_arn: &str) -> serde_json::Value {
    json!({
        "Version": "2012-10-17",
        "Statement": [{
            "Sid": "LetTheSitesCdnReadPublicFiles",
            "Effect": "Allow",
            "Principal": {"Service": "cloudfront.amazonaws.com"},
            "Action": "s3:GetObject",
            "Resource": format!("arn:aws:s3:::{bucket}/{PUBLIC_FOLDER}/*"),
            "Condition": {"StringEquals": {"AWS:SourceArn": distribution_arn}},
        }],
    })
}

pub struct SiteCdn {
    aws: Aws,
}

impl SiteCdn {
    pub fn new(aws: Aws) -> Self {
        Self { aws }
    }

    /// Finds the domain's certificate, or asks ACM for one, along with the record ACM checks
    /// before issuing it. A certificate that is issued or waiting for its record is reused, so
    /// this is safe to repeat.
    pub async fn certificate(
        &self,
        domain: &str,
        known: Option<&str>,
        log: &mut Vec<String>,
    ) -> Result<Certificate, Refusal> {
        let arn = match self.usable_certificate(domain, known).await? {
            Some(arn) => {
                log.push(format!(
                    "Using the HTTPS certificate for {domain} that AWS Certificate Manager already has."
                ));
                arn
            }
            None => {
                let token = hex(&Sha256::digest(domain.as_bytes()));
                let response = self
                    .acm(
                        "RequestCertificate",
                        json!({
                            "DomainName": domain,
                            "ValidationMethod": "DNS",
                            // Exportable certificates cost money; ones only CloudFront can use don't.
                            "Options": {"Export": "DISABLED"},
                            "IdempotencyToken": &token[..32],
                        }),
                    )
                    .await?;
                log.push(format!(
                    "Asked AWS Certificate Manager for a free HTTPS certificate for {domain}."
                ));
                string(&response, "CertificateArn")?
            }
        };

        // ACM takes a few seconds to come up with the record to check.
        let mut certificate = self.describe(&arn).await?;
        let mut attempt = 0;
        while certificate.record.is_none() && certificate.status == "PENDING_VALIDATION" && attempt < 10 {
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
            certificate = self.describe(&arn).await?;
            attempt += 1;
        }

        Ok(certificate)
    }

    /// Waits for ACM to issue the certificate once its record is in place. Returns its status at
    /// the end: `ISSUED`, or why not.
    pub async fn wait_until_issued(&self, arn: &str) -> Result<String, Refusal> {
        for attempt in 1..=WAIT_ATTEMPTS {
            let status = self.describe(arn).await?.status;
            if status != "PENDING_VALIDATION" || attempt == WAIT_ATTEMPTS {
                return Ok(status);
            }
            tokio::time::sleep(std::time::Duration::from_secs(WAIT_SECONDS)).await;
        }
        Ok("PENDING_VALIDATION".to_owned())
    }

    /// Makes sure the Site has its Origin Access Control, which CloudFront signs its requests to
    /// the bucket with, and returns its ID.
    pub async fn origin_access_control(&self, site: &Site, log: &mut Vec<String>) -> Result<String, Refusal> {
        if let Some(id) = self.find_origin_access_control(site).await? {
            return Ok(id);
        }

        let name = origin_access_control_name(site);
        let body = format!(
            concat!(
                r#"<?xml version="1.0" encoding="UTF-8"?>"#,
                r#"<OriginAccessControlConfig xmlns="http://cloudfront.amazonaws.com/doc/{version}/">"#,
                "<Name>{name}</Name><Description>CWH3 Cloud: lets CloudFront read the Site {site}'s bucket</Description>",
                "<SigningProtocol>sigv4</SigningProtocol><SigningBehavior>always</SigningBehavior>",
                "<OriginAccessControlOriginType>s3</OriginAccessControlOriginType></OriginAccessControlConfig>",
            ),
            version = VERSION,
            name = escape(&name),
            site = escape(&site.name),
        );
        let response = self
            .cloudfront("POST", &format!("/{VERSION}/origin-access-control"), &[], body)
            .await?;
        let id = first(&response, "Id").map(str::to_owned).ok_or_else(|| Refusal {
            code: None,
            message: "CloudFront didn't say which Origin Access Control it made.".to_owned(),
        })?;
        log.push(format!(
            "Created the Origin Access Control {name}, which CloudFront uses to read the private bucket."
        ));

        Ok(id)
    }

    /// The ID of the Site's Origin Access Control, if it has one.
    async fn find_origin_access_control(&self, site: &Site) -> Result<Option<String>, Refusal> {
        let name = origin_access_control_name(site);
        let mut marker: Option<String> = None;
        loop {
            let query: Vec<(&str, &str)> = marker.iter().map(|marker| ("Marker", marker.as_str())).collect();
            let body = self
                .cloudfront(
                    "GET",
                    &format!("/{VERSION}/origin-access-control"),
                    &query,
                    String::new(),
                )
                .await?;
            for control in blocks(&body, "OriginAccessControlSummary") {
                if first(control, "Name").map(unescape).as_deref() == Some(name.as_str())
                    && let Some(id) = first(control, "Id")
                {
                    return Ok(Some(id.to_owned()));
                }
            }
            marker = first(&body, "NextMarker")
                .filter(|next| !next.is_empty())
                .map(str::to_owned);
            if marker.is_none() {
                return Ok(None);
            }
        }
    }

    /// Finds the Site's distribution, or creates it tagged as this Console's. A distribution that
    /// already serves the domain is reused only when this Console made it, such as one a failed
    /// run created before it could save it. Any other is refused, so the Site never shows someone
    /// else's files as its CDN, and never lets their distribution read its bucket.
    #[allow(clippy::too_many_arguments)]
    pub async fn distribution(
        &self,
        site: &Site,
        domain: &str,
        certificate_arn: &str,
        origin_access_control: &str,
        bucket: &str,
        console_name: &str,
        log: &mut Vec<String>,
    ) -> Result<Distribution, Refusal> {
        if let Some(existing) = self
            .existing_distribution(domain, site.cdn_distribution_id.as_deref())
            .await?
        {
            if self.owner(&existing.arn).await?.as_deref() != Some(console_name) {
                return Err(Refusal {
                    code: Some("NotThisConsoles".to_owned()),
                    message: format!(
                        "The CloudFront distribution {} already serves {domain}, but this Console didn't make it (it has no \
                         {OWNER_TAG} tag for {console_name}), so nothing was changed and it wasn't given access to the \
                         Site's bucket. Remove {domain} from that distribution in AWS if it is no longer used, or choose \
                         another domain for the CDN.",
                        existing.id
                    ),
                });
            }
            log.push(format!(
                "Using the CloudFront distribution {} that already serves {domain}.",
                existing.id
            ));
            return Ok(existing);
        }

        let body = format!(
            concat!(
                r#"<?xml version="1.0" encoding="UTF-8"?>"#,
                r#"<DistributionConfigWithTags xmlns="http://cloudfront.amazonaws.com/doc/{version}/">"#,
                "<DistributionConfig><CallerReference>{reference}</CallerReference>",
                "<Aliases><Quantity>1</Quantity><Items><CNAME>{domain}</CNAME></Items></Aliases>",
                "<Origins><Quantity>1</Quantity><Items><Origin><Id>{origin}</Id>",
                "<DomainName>{bucket}.s3.{region}.amazonaws.com</DomainName><OriginPath></OriginPath>",
                "<S3OriginConfig><OriginAccessIdentity></OriginAccessIdentity></S3OriginConfig>",
                "<OriginAccessControlId>{control}</OriginAccessControlId></Origin></Items></Origins>",
                "<DefaultCacheBehavior><TargetOriginId>{origin}</TargetOriginId>",
                "<ViewerProtocolPolicy>redirect-to-https</ViewerProtocolPolicy>",
                "<AllowedMethods><Quantity>2</Quantity><Items><Method>GET</Method><Method>HEAD</Method></Items>",
                "<CachedMethods><Quantity>2</Quantity><Items><Method>GET</Method><Method>HEAD</Method></Items></CachedMethods>",
                "</AllowedMethods><Compress>true</Compress><CachePolicyId>{cache}</CachePolicyId>",
                "<ResponseHeadersPolicyId>{headers}</ResponseHeadersPolicyId></DefaultCacheBehavior>",
                "<Comment>CWH3 Cloud: public files of the Site {site}</Comment>",
                // Every edge location, for speed. Each request is charged at the rate of the
                // region it is served in.
                "<PriceClass>PriceClass_All</PriceClass><Enabled>true</Enabled>",
                "<ViewerCertificate><ACMCertificateArn>{certificate}</ACMCertificateArn>",
                "<SSLSupportMethod>sni-only</SSLSupportMethod><MinimumProtocolVersion>TLSv1.2_2021</MinimumProtocolVersion>",
                "</ViewerCertificate><HttpVersion>http2and3</HttpVersion><IsIPV6Enabled>true</IsIPV6Enabled>",
                "</DistributionConfig>",
                "<Tags><Items><Tag><Key>{tag}</Key><Value>{console}</Value></Tag></Items></Tags>",
                "</DistributionConfigWithTags>",
            ),
            version = VERSION,
            reference = escape(&format!(
                "cwh3cloud-{}-{}",
                site.name,
                Timestamp::now().format("%Y%m%dT%H%M%SZ")
            )),
            domain = escape(domain),
            origin = ORIGIN_ID,
            bucket = escape(bucket),
            region = REGION,
            control = escape(origin_access_control),
            cache = CACHE_POLICY,
            headers = RESPONSE_HEADERS_POLICY,
            site = escape(&site.name),
            certificate = escape(certificate_arn),
            tag = OWNER_TAG,
            console = escape(console_name),
        );
        let response = match self
            .cloudfront("POST", &format!("/{VERSION}/distribution"), &[("WithTags", "")], body)
            .await
        {
            Ok(response) => response,
            Err(refusal) if refusal.code.as_deref() == Some("CNAMEAlreadyExists") => {
                return Err(Refusal {
                    code: refusal.code,
                    message: format!(
                        "Another CloudFront distribution, maybe in another AWS account, already serves {domain}."
                    ),
                });
            }
            Err(refusal) => return Err(refusal),
        };
        let distribution = parse_distribution(&response).ok_or_else(|| Refusal {
            code: None,
            message: "CloudFront didn't say which distribution it made.".to_owned(),
        })?;
        log.push(format!(
            "Created the CloudFront distribution {} ({}) for {domain}.",
            distribution.id, distribution.domain
        ));

        Ok(distribution)
    }

    /// Lets the distribution read the bucket's public folder, and nothing else. The Console owns
    /// the bucket's policy, so this replaces it.
    pub async fn allow_distribution(
        &self,
        bucket: &str,
        distribution_arn: &str,
        log: &mut Vec<String>,
    ) -> Result<(), Refusal> {
        SiteStorage::new(self.aws.clone())
            .s3(
                bucket,
                "PUT",
                Some("policy"),
                bucket_policy(bucket, distribution_arn).to_string(),
            )
            .await?;
        log.push(format!(
            "The CDN may read files in the bucket's {PUBLIC_FOLDER}/ folder only. The bucket itself stays private."
        ));

        Ok(())
    }

    /// Asks CloudFront to drop every file it has cached for the Site, and returns the
    /// invalidation's ID. It is one path, and the account's first 1,000 paths a month are free.
    /// See <https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/Invalidation.html>.
    pub async fn clear_cache(&self, distribution_id: &str) -> Result<String, Refusal> {
        let reference = format!("cwh3cloud-{}", laravel::str::random(16));
        let body = format!(
            concat!(
                r#"<?xml version="1.0" encoding="UTF-8"?>"#,
                r#"<InvalidationBatch xmlns="http://cloudfront.amazonaws.com/doc/{version}/">"#,
                "<Paths><Quantity>1</Quantity><Items><Path>/{folder}/*</Path></Items></Paths>",
                "<CallerReference>{reference}</CallerReference></InvalidationBatch>",
            ),
            version = VERSION,
            folder = PUBLIC_FOLDER,
            reference = reference,
        );
        let response = self
            .cloudfront(
                "POST",
                &format!("/{VERSION}/distribution/{distribution_id}/invalidation"),
                &[],
                body,
            )
            .await?;
        first(&response, "Id").map(str::to_owned).ok_or_else(|| Refusal {
            code: None,
            message: "CloudFront didn't say which invalidation it made.".to_owned(),
        })
    }

    /// Removes the Site's CDN as far as it can now: its DNS records, its distribution, its Origin
    /// Access Control, and its certificate with the record that proved the domain. CloudFront only
    /// deletes a distribution that has been switched off at all its locations, which takes minutes,
    /// so this returns [`CdnRemoval::Waits`] and is called again later. Every step is safe to repeat.
    /// See <https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/HowToDeleteDistribution.html>.
    pub async fn remove(&self, site: &Site, console_name: &str) -> Result<CdnRemoval, Refusal> {
        let failed = |message: String| Refusal { code: None, message };
        let mut kept = Vec::new();
        let mut record = None;

        if let (Some(domain), Some(distribution)) = (&site.cdn_domain, &site.cdn_distribution_domain) {
            // The distribution is checked first, so nothing changes when it isn't this Console's.
            if let Some(id) = &site.cdn_distribution_id {
                self.check_owner(id, console_name).await?;
            }
            let deleted = route53::stop_pointing_at_cloudfront(&self.aws, domain, distribution)
                .await
                .map_err(failed)?;
            if let Deleted::Kept(reason) = deleted {
                kept.push(format!("The DNS record of {domain}, which {reason}."));
                record = Some(reason);
            }
        }
        if let Some(id) = &site.cdn_distribution_id
            && let Some(reason) = self.remove_distribution(id, console_name).await?
        {
            return Ok(CdnRemoval::Waits(reason));
        }
        if let Some(note) = self.remove_origin_access_control(site).await? {
            kept.push(note);
        }
        if let (Some(domain), Some(arn)) = (&site.cdn_domain, &site.cdn_certificate_arn) {
            match self
                .remove_certificate(domain, arn, site.cdn_distribution_id.as_deref())
                .await?
            {
                CertificateRemoval::Done(notes) => kept.extend(notes),
                CertificateRemoval::Waits => {
                    return Ok(CdnRemoval::Waits(
                        "Waiting for AWS to see that the certificate isn't used any more.".to_owned(),
                    ));
                }
            }
        }

        Ok(CdnRemoval::Done { kept, record })
    }

    /// Refuses a distribution that this Console didn't make. One that is gone is fine.
    pub async fn check_owner(&self, id: &str, console_name: &str) -> Result<(), Refusal> {
        let body = match self
            .cloudfront("GET", &format!("/{VERSION}/distribution/{id}"), &[], String::new())
            .await
        {
            Ok(body) => body,
            Err(refusal) if refusal.code.as_deref() == Some("NoSuchDistribution") => return Ok(()),
            Err(refusal) => return Err(refusal),
        };
        let owner = match parse_distribution(&body) {
            Some(distribution) => self.owner(&distribution.arn).await?,
            None => None,
        };
        if owner.as_deref() == Some(console_name) {
            return Ok(());
        }
        Err(Refusal {
            code: Some("NotThisConsoles".to_owned()),
            message: format!(
                "This Console didn't make the CloudFront distribution {id} (it has no {OWNER_TAG} tag for \
                 {console_name}), so it was left alone."
            ),
        })
    }

    /// Moves the distribution's label from the Console's old name to its new one. Returns whether it
    /// carries the new one now: a distribution that is gone, or that another Console made, is left
    /// alone.
    pub async fn relabel(&self, id: &str, old: &str, new: &str) -> Result<bool, Refusal> {
        let body = match self
            .cloudfront("GET", &format!("/{VERSION}/distribution/{id}"), &[], String::new())
            .await
        {
            Ok(body) => body,
            Err(refusal) if refusal.code.as_deref() == Some("NoSuchDistribution") => return Ok(false),
            Err(refusal) => return Err(refusal),
        };
        let Some(distribution) = parse_distribution(&body) else {
            return Ok(false);
        };
        match self.owner(&distribution.arn).await? {
            Some(owner) if owner == new => Ok(true),
            Some(owner) if owner == old => {
                self.label(&distribution.arn, new).await?;
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    /// Labels a distribution that has no label as this Console's, for a Site that moved here.
    /// Returns whether it carries the label now: a distribution that is gone doesn't.
    pub async fn adopt(&self, id: &str, console_name: &str) -> Result<bool, Refusal> {
        let body = match self
            .cloudfront("GET", &format!("/{VERSION}/distribution/{id}"), &[], String::new())
            .await
        {
            Ok(body) => body,
            Err(refusal) if refusal.code.as_deref() == Some("NoSuchDistribution") => return Ok(false),
            Err(refusal) => return Err(refusal),
        };
        let Some(distribution) = parse_distribution(&body) else {
            return Ok(false);
        };
        let owner = self.owner(&distribution.arn).await?;
        if needs_label(
            owner.as_deref(),
            console_name,
            &format!("The CloudFront distribution {id}"),
        )? {
            self.label(&distribution.arn, console_name).await?;
        }
        Ok(true)
    }

    /// Adds the Console's label to the tags a distribution has, unlike S3, which replaces them.
    async fn label(&self, arn: &str, console_name: &str) -> Result<(), Refusal> {
        let tags = format!(
            "<Tags xmlns=\"http://cloudfront.amazonaws.com/doc/{VERSION}/\"><Items><Tag><Key>{OWNER_TAG}</Key>\
             <Value>{}</Value></Tag></Items></Tags>",
            escape(console_name)
        );
        self.cloudfront(
            "POST",
            &format!("/{VERSION}/tagging"),
            &[("Operation", "Tag"), ("Resource", arn)],
            tags,
        )
        .await
        .map(|_| ())
    }

    /// Switches the distribution off, or deletes it once it is off everywhere. Returns what it
    /// waits for, or `None` once it is gone.
    async fn remove_distribution(&self, id: &str, console_name: &str) -> Result<Option<String>, Refusal> {
        self.check_owner(id, console_name).await?;
        let path = format!("/{VERSION}/distribution/{id}");
        let (body, version) = match self
            .aws
            .send_for_version(Request::new("cloudfront", "CloudFront", CLOUDFRONT, "GET", &path))
            .await
        {
            Ok(answer) => answer,
            Err(refusal) if refusal.code.as_deref() == Some("NoSuchDistribution") => return Ok(None),
            Err(refusal) => return Err(refusal),
        };
        let version = version.unwrap_or_default();
        let unreadable = || Refusal {
            code: None,
            message: format!("CloudFront gave settings for {id} that the Console couldn't read."),
        };
        let config = config_of(&body).ok_or_else(unreadable)?;
        let enabled = own_element(config, "Enabled").ok_or_else(unreadable)?;
        if &config[enabled.clone()] == "true" {
            let switched_off = format!(
                concat!(
                    r#"<?xml version="1.0" encoding="UTF-8"?>"#,
                    r#"<DistributionConfig xmlns="http://cloudfront.amazonaws.com/doc/{version}/">"#,
                    "{before}false{after}</DistributionConfig>",
                ),
                version = VERSION,
                before = &config[..enabled.start],
                after = &config[enabled.end..],
            );
            self.aws
                .send(
                    Request::new("cloudfront", "CloudFront", CLOUDFRONT, "PUT", format!("{path}/config"))
                        .header("if-match", version)
                        .body(switched_off, "text/xml"),
                )
                .await?;
            return Ok(Some(
                "Switched the distribution off. CloudFront takes a few minutes to do that everywhere, and only then \
                 lets it be deleted."
                    .to_owned(),
            ));
        }
        let still_waits = "The distribution is switched off. Waiting for CloudFront to do that everywhere.";
        if first(before_config(&body), "Status") != Some("Deployed") {
            return Ok(Some(still_waits.to_owned()));
        }
        match self
            .aws
            .send(Request::new("cloudfront", "CloudFront", CLOUDFRONT, "DELETE", &path).header("if-match", version))
            .await
        {
            Ok(_) => Ok(None),
            Err(refusal) => match refusal.code.as_deref() {
                Some("NoSuchDistribution") => Ok(None),
                Some("DistributionNotDisabled" | "PreconditionFailed") => Ok(Some(still_waits.to_owned())),
                _ => Err(refusal),
            },
        }
    }

    /// Deletes the Site's Origin Access Control. Returns why it was left, if something else uses it.
    async fn remove_origin_access_control(&self, site: &Site) -> Result<Option<String>, Refusal> {
        let Some(id) = self.find_origin_access_control(site).await? else {
            return Ok(None);
        };
        let path = format!("/{VERSION}/origin-access-control/{id}");
        let is_gone = |refusal: &Refusal| refusal.code.as_deref() == Some("NoSuchOriginAccessControl");
        let version = match self
            .aws
            .send_for_version(Request::new("cloudfront", "CloudFront", CLOUDFRONT, "GET", &path))
            .await
        {
            Ok((_, version)) => version.unwrap_or_default(),
            Err(refusal) if is_gone(&refusal) => return Ok(None),
            Err(refusal) => return Err(refusal),
        };
        match self
            .aws
            .send(Request::new("cloudfront", "CloudFront", CLOUDFRONT, "DELETE", &path).header("if-match", version))
            .await
        {
            Ok(_) => Ok(None),
            Err(refusal) if is_gone(&refusal) => Ok(None),
            Err(refusal) if refusal.code.as_deref() == Some("OriginAccessControlInUse") => Ok(Some(format!(
                "The Origin Access Control {}, which another distribution uses.",
                origin_access_control_name(site)
            ))),
            Err(refusal) => Err(refusal),
        }
    }

    /// Deletes the CDN domain's certificate and the record that proved the domain. A certificate
    /// that covers other names too, or that something else uses, is left with its record.
    async fn remove_certificate(
        &self,
        domain: &str,
        arn: &str,
        distribution_id: Option<&str>,
    ) -> Result<CertificateRemoval, Refusal> {
        let response = match self.acm("DescribeCertificate", json!({"CertificateArn": arn})).await {
            Ok(response) => response,
            Err(refusal) if refusal.code.as_deref() == Some("ResourceNotFoundException") => {
                return Ok(CertificateRemoval::Done(Vec::new()));
            }
            Err(refusal) => return Err(refusal),
        };
        let certificate = &response["Certificate"];
        let strings = |value: &serde_json::Value| -> Vec<String> {
            value
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect()
        };
        let covers_only_the_cdn = certificate["DomainName"].as_str() == Some(domain)
            && strings(&certificate["SubjectAlternativeNames"])
                .iter()
                .all(|name| name == domain);
        if !covers_only_the_cdn {
            return Ok(CertificateRemoval::Done(vec![format!(
                "The certificate for {domain}, which covers other names too."
            )]));
        }
        let users = strings(&certificate["InUseBy"]);
        if !users.is_empty() {
            // AWS takes a while to notice that the distribution is gone.
            let only_the_cdn = distribution_id
                .is_some_and(|id| users.iter().all(|user| user.ends_with(&format!(":distribution/{id}"))));
            return Ok(if only_the_cdn {
                CertificateRemoval::Waits
            } else {
                CertificateRemoval::Done(vec![format!(
                    "The certificate for {domain}, which something else in AWS uses."
                )])
            });
        }

        let mut kept = Vec::new();
        let record = &certificate["DomainValidationOptions"][0]["ResourceRecord"];
        if let (Some(name), Some(value)) = (record["Name"].as_str(), record["Value"].as_str()) {
            // ACM checks the same record for every certificate of a name, also when it renews one.
            if self.has_other_certificate(domain, arn).await? {
                kept.push(format!(
                    "The record {}, which another certificate needs.",
                    name.trim_end_matches('.')
                ));
            } else if let Deleted::Kept(reason) = route53::delete_cname(&self.aws, name, value)
                .await
                .map_err(|message| Refusal { code: None, message })?
            {
                kept.push(format!("The record {}, which {reason}.", name.trim_end_matches('.')));
            }
        }
        match self.acm("DeleteCertificate", json!({"CertificateArn": arn})).await {
            Ok(_) => Ok(CertificateRemoval::Done(kept)),
            Err(refusal) => match refusal.code.as_deref() {
                Some("ResourceNotFoundException") => Ok(CertificateRemoval::Done(kept)),
                Some("ResourceInUseException") => Ok(CertificateRemoval::Waits),
                _ => Err(refusal),
            },
        }
    }

    /// Whether ACM has another certificate that covers `domain` or everything under it.
    async fn has_other_certificate(&self, domain: &str, arn: &str) -> Result<bool, Refusal> {
        let mut next: Option<String> = None;
        loop {
            // Without this ACM lists RSA 2048 certificates only.
            let mut request = json!({"Includes": {"keyTypes": [
                "RSA_1024", "RSA_2048", "RSA_3072", "RSA_4096", "EC_prime256v1", "EC_secp384r1", "EC_secp521r1",
            ]}});
            if let Some(token) = &next {
                request["NextToken"] = json!(token);
            }
            let response = self.acm("ListCertificates", request).await?;
            let is_other = |summary: &serde_json::Value| {
                let covers = |name: &serde_json::Value| {
                    name.as_str()
                        .is_some_and(|name| name.strip_prefix("*.").unwrap_or(name) == domain)
                };
                // The list of further names is cut off at 100, so one that is cut may cover it.
                summary["CertificateArn"].as_str() != Some(arn)
                    && (covers(&summary["DomainName"])
                        || summary["SubjectAlternativeNameSummaries"]
                            .as_array()
                            .is_some_and(|names| names.iter().any(covers))
                        || summary["HasAdditionalSubjectAlternativeNames"].as_bool() == Some(true))
            };
            if response["CertificateSummaryList"]
                .as_array()
                .is_some_and(|summaries| summaries.iter().any(is_other))
            {
                return Ok(true);
            }
            next = response["NextToken"]
                .as_str()
                .filter(|token| !token.is_empty())
                .map(str::to_owned);
            if next.is_none() {
                return Ok(false);
            }
        }
    }

    /// Whether CloudFront has sent the distribution's settings to all its edge locations
    /// (`Deployed`) or is still at it (`InProgress`). `None` when it can't be told.
    pub async fn distribution_status(&self, distribution_id: &str) -> Option<String> {
        let body = self
            .cloudfront(
                "GET",
                &format!("/{VERSION}/distribution/{distribution_id}"),
                &[],
                String::new(),
            )
            .await
            .ok()?;
        first(before_config(&body), "Status").map(str::to_owned)
    }

    /// The domain in the distribution's owner tag, if it has one.
    async fn owner(&self, arn: &str) -> Result<Option<String>, Refusal> {
        let body = self
            .cloudfront(
                "GET",
                &format!("/{VERSION}/tagging"),
                &[("Resource", arn)],
                String::new(),
            )
            .await?;
        Ok(owner_tag(&body))
    }

    async fn existing_distribution(&self, domain: &str, known: Option<&str>) -> Result<Option<Distribution>, Refusal> {
        if let Some(id) = known.filter(|id| !id.is_empty()) {
            match self
                .cloudfront("GET", &format!("/{VERSION}/distribution/{id}"), &[], String::new())
                .await
            {
                Ok(body) => return Ok(parse_distribution(&body)),
                Err(refusal) if refusal.code.as_deref() == Some("NoSuchDistribution") => {}
                Err(refusal) => return Err(refusal),
            }
        }

        let mut marker: Option<String> = None;
        loop {
            let query: Vec<(&str, &str)> = marker.iter().map(|marker| ("Marker", marker.as_str())).collect();
            let body = self
                .cloudfront("GET", &format!("/{VERSION}/distribution"), &query, String::new())
                .await?;
            for summary in blocks(&body, "DistributionSummary") {
                let serves = first(summary, "Aliases")
                    .map(|aliases| {
                        blocks(aliases, "CNAME")
                            .into_iter()
                            .any(|alias| unescape(alias) == domain)
                    })
                    .unwrap_or(false);
                if serves {
                    return Ok(parse_summary(summary));
                }
            }
            marker = first(&body, "NextMarker")
                .filter(|next| !next.is_empty())
                .map(str::to_owned);
            if marker.is_none() {
                break;
            }
        }

        Ok(None)
    }

    /// The certificate to reuse for the domain: the one the Site has, or another for exactly that
    /// domain that is issued or waiting for its record.
    async fn usable_certificate(&self, domain: &str, known: Option<&str>) -> Result<Option<String>, Refusal> {
        if let Some(arn) = known.filter(|arn| !arn.is_empty()) {
            match self.acm("DescribeCertificate", json!({"CertificateArn": arn})).await {
                Ok(response) => {
                    let certificate = &response["Certificate"];
                    let status = certificate["Status"].as_str().unwrap_or_default();
                    if certificate["DomainName"].as_str() == Some(domain)
                        && matches!(status, "ISSUED" | "PENDING_VALIDATION")
                    {
                        return Ok(Some(arn.to_owned()));
                    }
                }
                Err(refusal) if refusal.code.as_deref() == Some("ResourceNotFoundException") => {}
                Err(refusal) => return Err(refusal),
            }
        }

        let mut next: Option<String> = None;
        loop {
            let mut request = json!({"CertificateStatuses": ["ISSUED", "PENDING_VALIDATION"]});
            if let Some(token) = &next {
                request["NextToken"] = json!(token);
            }
            let response = self.acm("ListCertificates", request).await?;
            let found = response["CertificateSummaryList"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|summary| summary["DomainName"].as_str() == Some(domain))
                .and_then(|summary| summary["CertificateArn"].as_str());
            if let Some(arn) = found {
                return Ok(Some(arn.to_owned()));
            }
            next = response["NextToken"]
                .as_str()
                .filter(|token| !token.is_empty())
                .map(str::to_owned);
            if next.is_none() {
                return Ok(None);
            }
        }
    }

    async fn describe(&self, arn: &str) -> Result<Certificate, Refusal> {
        let response = self.acm("DescribeCertificate", json!({"CertificateArn": arn})).await?;
        let certificate = &response["Certificate"];
        let record = &certificate["DomainValidationOptions"][0]["ResourceRecord"];
        let record = match (record["Name"].as_str(), record["Value"].as_str()) {
            (Some(name), Some(value)) => Some((
                name.trim_end_matches('.').to_owned(),
                value.trim_end_matches('.').to_owned(),
            )),
            _ => None,
        };

        Ok(Certificate {
            arn: arn.to_owned(),
            status: certificate["Status"].as_str().unwrap_or_default().to_owned(),
            record,
        })
    }

    async fn acm(&self, action: &str, body: serde_json::Value) -> Result<serde_json::Value, Refusal> {
        let request = Request::new(
            "acm",
            "AWS Certificate Manager",
            format!("acm.{REGION}.amazonaws.com"),
            "POST",
            "/",
        )
        .header("x-amz-target", format!("CertificateManager.{action}"))
        .body(body.to_string(), "application/x-amz-json-1.1");
        let response = self.aws.send(request).await?;
        serde_json::from_str(&response).map_err(|_| Refusal {
            code: None,
            message: "AWS Certificate Manager gave an answer the Console couldn't read.".to_owned(),
        })
    }

    async fn cloudfront(
        &self,
        method: &'static str,
        path: &str,
        query: &[(&str, &str)],
        body: String,
    ) -> Result<String, Refusal> {
        let mut request = Request::new("cloudfront", "CloudFront", CLOUDFRONT, method, path);
        for (name, value) in query {
            request = request.query(name, value);
        }
        if !body.is_empty() {
            request = request.body(body, "text/xml");
        }
        self.aws.send(request).await
    }
}

fn string(response: &serde_json::Value, key: &str) -> Result<String, Refusal> {
    response[key].as_str().map(str::to_owned).ok_or_else(|| Refusal {
        code: None,
        message: format!("AWS Certificate Manager didn't give a {key}."),
    })
}

/// The part of a distribution before its settings, whose `<Id>`, `<Status>` and `<DomainName>`
/// are the distribution's own rather than an origin's.
fn before_config(xml: &str) -> &str {
    xml.split("<DistributionConfig").next().unwrap_or(xml)
}

/// What is inside a distribution's `<DistributionConfig>`.
fn config_of(xml: &str) -> Option<&str> {
    let (_, rest) = xml.split_once("<DistributionConfig")?;
    let (_, inside) = rest.split_once('>')?;
    Some(inside.rsplit_once("</DistributionConfig>")?.0)
}

/// Where the text of the element `tag` is, looking only at the outermost elements: a
/// distribution's settings have an `<Enabled>` inside several others too.
fn own_element(xml: &str, tag: &str) -> Option<std::ops::Range<usize>> {
    let mut depth = 0usize;
    let mut at = 0;
    let mut start = None;
    while let Some(open) = xml[at..].find('<').map(|found| at + found) {
        let close = open + xml[open..].find('>')?;
        let inside = &xml[open + 1..close];
        at = close + 1;
        if let Some(name) = inside.strip_prefix('/') {
            depth = depth.checked_sub(1)?;
            if depth == 0 && name.trim() == tag {
                return start.map(|start| start..open);
            }
        } else if !inside.ends_with('/') && !inside.starts_with(['?', '!']) {
            if depth == 0 && inside.split_whitespace().next() == Some(tag) {
                start = Some(at);
            }
            depth += 1;
        }
    }
    None
}

fn parse_distribution(xml: &str) -> Option<Distribution> {
    parse_summary(before_config(xml))
}

/// The domain in a distribution's owner tag, from ListTagsForResource.
fn owner_tag(xml: &str) -> Option<String> {
    blocks(xml, "Tag")
        .into_iter()
        .find(|tag| first(tag, "Key") == Some(OWNER_TAG))
        .and_then(|tag| first(tag, "Value"))
        .map(unescape)
}

fn parse_summary(xml: &str) -> Option<Distribution> {
    let own = xml.split("<Origins>").next().unwrap_or(xml);
    Some(Distribution {
        id: first(own, "Id")?.to_owned(),
        arn: first(own, "ARN")?.to_owned(),
        domain: first(own, "DomainName")?.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bucket_policy_names_one_distribution_and_the_public_folder() {
        let policy = bucket_policy(
            "cwh3cloud-demo-111122223333",
            "arn:aws:cloudfront::111122223333:distribution/E1",
        );
        let statement = &policy["Statement"][0];
        assert_eq!(
            statement["Resource"],
            "arn:aws:s3:::cwh3cloud-demo-111122223333/public/*"
        );
        assert_eq!(statement["Action"], "s3:GetObject");
        assert_eq!(
            statement["Condition"]["StringEquals"]["AWS:SourceArn"],
            "arn:aws:cloudfront::111122223333:distribution/E1"
        );
    }

    #[test]
    fn the_owner_tag_is_read_from_the_distributions_tags() {
        let tags = "<Tags><Items><Tag><Key>other</Key><Value>x</Value></Tag>\
                    <Tag><Key>cwh3-console</Key><Value>console.example.com</Value></Tag></Items></Tags>";
        assert_eq!(owner_tag(tags).as_deref(), Some("console.example.com"));
        assert_eq!(owner_tag("<Tags><Items></Items></Tags>"), None);
    }

    #[test]
    fn a_distribution_is_read_from_its_own_fields_not_its_origins() {
        let xml = "<Distribution><Id>E1</Id><ARN>arn:aws:cloudfront::111122223333:distribution/E1</ARN>\
                   <Status>InProgress</Status><DomainName>d111111abcdef8.cloudfront.net</DomainName>\
                   <DistributionConfig><Origins><Items><Origin><Id>site-bucket</Id>\
                   <DomainName>bucket.s3.us-east-1.amazonaws.com</DomainName></Origin></Items></Origins>\
                   </DistributionConfig></Distribution>";
        assert_eq!(
            parse_distribution(xml),
            Some(Distribution {
                id: "E1".to_owned(),
                arn: "arn:aws:cloudfront::111122223333:distribution/E1".to_owned(),
                domain: "d111111abcdef8.cloudfront.net".to_owned(),
            })
        );
        assert_eq!(first(before_config(xml), "Status"), Some("InProgress"));
    }

    #[test]
    fn only_a_distributions_own_switch_is_found() {
        let xml = r#"<Distribution><Id>E1</Id><DistributionConfig xmlns="x"><Origins><Items><Origin><OriginPath/>
<OriginShield><Enabled>true</Enabled></OriginShield></Origin></Items></Origins>
<Logging><Enabled>true</Enabled></Logging><Enabled>true</Enabled><HttpVersion>http2</HttpVersion>
</DistributionConfig></Distribution>"#;
        let config = config_of(xml).expect("settings");
        let enabled = own_element(config, "Enabled").expect("a switch");
        assert_eq!(&config[enabled.clone()], "true");
        assert!(config[enabled.end..].starts_with("</Enabled><HttpVersion>"));
        assert_eq!(own_element("<A><Enabled>true</Enabled></A>", "Enabled"), None);
    }
}
