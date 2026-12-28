//! The Storage Service: gives a Site its own private Amazon S3 bucket, for files such as uploads
//! that the Shared Server doesn't keep.
//!
//! Each Site gets one bucket, named `cwh3cloud-<site>-<account>`. It stays private: the Site hands
//! out temporary links to read or upload a file, so browsers and phone apps talk to S3 directly.
//! Its CORS rule lets the Site's Domains use those links, and a lifecycle rule clears out uploads
//! that were started but never finished, which S3 would otherwise keep charging for.
//!
//! A bucket the Console creates is tagged with the Console's domain. An existing bucket without
//! that tag, such as one left behind by a deleted Site or made by another Console, is refused
//! before anything changes, so a new Site never takes over someone else's files.
//!
//! See <https://docs.aws.amazon.com/AmazonS3/latest/userguide/cors.html> and
//! <https://docs.aws.amazon.com/AmazonS3/latest/userguide/mpu-abort-incomplete-mpu-lifecycle-config.html>.

use md5::{Digest, Md5};

use crate::models::Site;
use crate::support::aws::{Aws, Refusal, Request, blocks, escape, first, unescape};
use crate::support::site_aws::{OWNER_TAG, SiteAws, needs_label};

/// The Site name whose bucket would be the database backups' bucket.
pub const RESERVED_NAME: &str = "backups";

/// The bucket's name. Bucket names are global across every AWS account and can't hold
/// underscores, so the account ID keeps it unique.
///
/// See <https://docs.aws.amazon.com/AmazonS3/latest/userguide/bucketnamingrules.html>.
pub fn bucket_name(site: &Site, account: &str) -> String {
    format!("cwh3cloud-{}-{account}", site.name.replace('_', "-"))
}

/// The policy that lets a Site's IAM user use its own bucket and nothing else in S3.
pub fn site_policy(bucket: &str) -> serde_json::Value {
    serde_json::json!([
        {
            "Sid": "ListTheSitesBucket",
            "Effect": "Allow",
            "Action": ["s3:ListBucket", "s3:ListBucketMultipartUploads"],
            "Resource": format!("arn:aws:s3:::{bucket}"),
        },
        {
            "Sid": "UseTheSitesFiles",
            "Effect": "Allow",
            "Action": [
                "s3:GetObject",
                "s3:PutObject",
                "s3:DeleteObject",
                "s3:AbortMultipartUpload",
                "s3:ListMultipartUploadParts"
            ],
            "Resource": format!("arn:aws:s3:::{bucket}/*"),
        }
    ])
}

/// S3, with the Console's key.
pub struct SiteStorage {
    aws: Aws,
}

impl SiteStorage {
    pub fn new(aws: Aws) -> Self {
        Self { aws }
    }

    /// Creates the bucket, or makes sure an existing one is this Console's, then keeps it private
    /// and adds the rule that clears out unfinished uploads. Safe to repeat.
    pub async fn create_bucket(&self, bucket: &str, console_name: &str, log: &mut Vec<String>) -> Result<(), Refusal> {
        // No LocationConstraint: us-east-1 is S3's default region.
        match self.s3(bucket, "PUT", None, String::new()).await {
            Ok(_) => {
                self.tag(bucket, console_name).await?;
                log.push(format!("Created the S3 bucket {bucket}."));
            }
            Err(refusal) if refusal.code.as_deref() == Some("BucketAlreadyOwnedByYou") => {
                if self.owner(bucket).await?.as_deref() != Some(console_name) {
                    return Err(Refusal {
                        code: Some("NotThisConsoles".to_owned()),
                        message: format!(
                            "The S3 bucket {bucket} already exists, but this Console didn't make it (it has no {OWNER_TAG} tag \
                             for {console_name}), so nothing was changed and none of its files were touched. It may be \
                             left over from a deleted Site, or belong to another Console. Empty and delete it in AWS if \
                             it is no longer used, or give this Site another name."
                        ),
                    });
                }
                log.push(format!("The S3 bucket {bucket} already exists."));
            }
            Err(refusal) if refusal.code.as_deref() == Some("BucketAlreadyExists") => {
                return Err(Refusal {
                    code: refusal.code,
                    message: format!("Another AWS account already has a bucket called {bucket}."),
                });
            }
            Err(refusal) => return Err(refusal),
        }

        // New buckets already block public access; this keeps it that way even if someone turned
        // it off by hand.
        self.s3(
            bucket,
            "PUT",
            Some("publicAccessBlock"),
            "<PublicAccessBlockConfiguration xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">\
             <BlockPublicAcls>true</BlockPublicAcls><IgnorePublicAcls>true</IgnorePublicAcls>\
             <BlockPublicPolicy>true</BlockPublicPolicy><RestrictPublicBuckets>true</RestrictPublicBuckets>\
             </PublicAccessBlockConfiguration>"
                .to_owned(),
        )
        .await?;
        log.push("Its files are private: only the Site can read them, or hand out temporary links.".to_owned());

        self.s3(
            bucket,
            "PUT",
            Some("lifecycle"),
            "<LifecycleConfiguration xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><Rule>\
             <ID>abort-unfinished-uploads</ID><Filter><Prefix></Prefix></Filter><Status>Enabled</Status>\
             <AbortIncompleteMultipartUpload><DaysAfterInitiation>1</DaysAfterInitiation></AbortIncompleteMultipartUpload>\
             </Rule></LifecycleConfiguration>"
                .to_owned(),
        )
        .await?;
        log.push("Uploads that are started but not finished are cleared out after a day.".to_owned());

        Ok(())
    }

    /// Lets web pages on the Site's Domains use the bucket's temporary links from the browser,
    /// such as to upload a file straight to the bucket. Phone apps don't need this. Replaces the
    /// bucket's CORS rule, so it follows the Site's Domains as they change.
    pub async fn allow_domains(&self, bucket: &str, domains: &[String], log: &mut Vec<String>) -> Result<(), Refusal> {
        if domains.is_empty() {
            log.push("The Site has no Domains yet, so browsers can't upload to the bucket directly.".to_owned());
            return Ok(());
        }
        self.s3(bucket, "PUT", Some("cors"), cors(domains)).await?;
        log.push(format!(
            "Web pages on {} may use the bucket's temporary links.",
            domains.join(", ")
        ));

        Ok(())
    }

    /// Lets the Site's IAM user use its bucket, and nothing else in S3.
    pub async fn allow_site_user(
        &self,
        users: &SiteAws,
        site: &Site,
        bucket: &str,
        log: &mut Vec<String>,
    ) -> Result<(), Refusal> {
        users.put_policy(site, "cwh3-site-storage", site_policy(bucket)).await?;
        log.push(format!("It may use the files in {bucket} only."));

        Ok(())
    }

    async fn tag(&self, bucket: &str, console_name: &str) -> Result<(), Refusal> {
        self.put_tags(bucket, console_name, "").await
    }

    /// Labels the bucket as this Console's. `others` are further tags to keep, as S3 wrote them.
    async fn put_tags(&self, bucket: &str, console_name: &str, others: &str) -> Result<(), Refusal> {
        let tagging = format!(
            "<Tagging xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><TagSet><Tag><Key>{OWNER_TAG}</Key>\
             <Value>{}</Value></Tag>{others}</TagSet></Tagging>",
            escape(console_name)
        );
        self.s3(bucket, "PUT", Some("tagging"), tagging).await.map(|_| ())
    }

    /// Moves the bucket's label from the Console's old name to its new one, keeping any other tags.
    /// Returns whether it carries the new one now: a bucket that is gone, or that another Console
    /// made, is left alone.
    pub async fn relabel(&self, bucket: &str, old: &str, new: &str) -> Result<bool, Refusal> {
        let tagging = match self.s3(bucket, "GET", Some("tagging"), String::new()).await {
            Ok(body) => body,
            Err(refusal) if matches!(refusal.code.as_deref(), Some("NoSuchTagSet" | "NoSuchBucket")) => {
                return Ok(false);
            }
            Err(refusal) => return Err(refusal),
        };
        match owner_tag(&tagging) {
            Some(owner) if owner == new => Ok(true),
            Some(owner) if owner == old => {
                // S3 replaces the whole set.
                let others: String = blocks(&tagging, "Tag")
                    .into_iter()
                    .filter(|tag| first(tag, "Key") != Some(OWNER_TAG))
                    .map(|tag| format!("<Tag>{tag}</Tag>"))
                    .collect();
                self.put_tags(bucket, new, &others).await?;
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    /// Labels a bucket that has no label as this Console's, for a Site that moved here, keeping any
    /// other tags. Returns whether it carries the label now: a bucket that is gone doesn't.
    pub async fn adopt(&self, bucket: &str, console_name: &str) -> Result<bool, Refusal> {
        let tagging = match self.s3(bucket, "GET", Some("tagging"), String::new()).await {
            Ok(body) => body,
            Err(refusal) if refusal.code.as_deref() == Some("NoSuchTagSet") => String::new(),
            Err(refusal) if refusal.code.as_deref() == Some("NoSuchBucket") => return Ok(false),
            Err(refusal) => return Err(refusal),
        };
        let owner = owner_tag(&tagging);
        if needs_label(owner.as_deref(), console_name, &format!("The S3 bucket {bucket}"))? {
            let others: String = blocks(&tagging, "Tag")
                .into_iter()
                .map(|tag| format!("<Tag>{tag}</Tag>"))
                .collect();
            self.put_tags(bucket, console_name, &others).await?;
        }
        Ok(true)
    }

    /// The Console in the bucket's owner tag, if it has one.
    async fn owner(&self, bucket: &str) -> Result<Option<String>, Refusal> {
        match self.s3(bucket, "GET", Some("tagging"), String::new()).await {
            Ok(body) => Ok(owner_tag(&body)),
            Err(refusal) if refusal.code.as_deref() == Some("NoSuchTagSet") => Ok(None),
            Err(refusal) => Err(refusal),
        }
    }

    pub(crate) async fn s3(
        &self,
        bucket: &str,
        method: &'static str,
        subresource: Option<&str>,
        body: String,
    ) -> Result<String, Refusal> {
        let mut request = Request::new("s3", "Amazon S3", format!("{bucket}.s3.amazonaws.com"), method, "/");
        if let Some(subresource) = subresource {
            request = request.query(subresource, "");
        }
        if !body.is_empty() {
            // S3 wants a checksum on the configuration requests.
            let checksum = base64(&Md5::digest(body.as_bytes()));
            request = request.header("content-md5", checksum).body(body, "application/xml");
        }
        self.aws.send(request).await
    }
}

/// The bucket's CORS rule for the Site's Domains.
fn cors(domains: &[String]) -> String {
    let origins: String = domains
        .iter()
        .map(|domain| format!("<AllowedOrigin>https://{}</AllowedOrigin>", escape(domain)))
        .collect();
    format!(
        "<CORSConfiguration xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><CORSRule>{origins}\
         <AllowedMethod>GET</AllowedMethod><AllowedMethod>HEAD</AllowedMethod>\
         <AllowedMethod>PUT</AllowedMethod><AllowedMethod>POST</AllowedMethod>\
         <AllowedHeader>*</AllowedHeader>\
         <ExposeHeader>ETag</ExposeHeader>\
         <MaxAgeSeconds>3000</MaxAgeSeconds></CORSRule></CORSConfiguration>"
    )
}

/// The domain in a bucket's owner tag, from GetBucketTagging.
fn owner_tag(xml: &str) -> Option<String> {
    blocks(xml, "Tag")
        .into_iter()
        .find(|tag| first(tag, "Key") == Some(OWNER_TAG))
        .and_then(|tag| first(tag, "Value"))
        .map(unescape)
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut encoded = String::new();
    for chunk in bytes.chunks(3) {
        let triple = (u32::from(chunk[0]) << 16)
            | (u32::from(chunk.get(1).copied().unwrap_or(0)) << 8)
            | u32::from(chunk.get(2).copied().unwrap_or(0));
        for index in 0..4 {
            if index <= chunk.len() {
                encoded.push(ALPHABET[(triple >> (18 - 6 * index) & 0x3f) as usize] as char);
            } else {
                encoded.push('=');
            }
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksums_are_base64_md5_as_s3_expects() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        // RFC 1864's Content-MD5 of an empty body.
        assert_eq!(base64(&Md5::digest(b"")), "1B2M2Y8AsgTpgAmY7PhCfg==");
    }

    #[test]
    fn reads_which_console_made_a_bucket() {
        let tagging = "<Tagging><TagSet><Tag><Key>team</Key><Value>web</Value></Tag>\
            <Tag><Key>cwh3-console</Key><Value>console.example.com</Value></Tag></TagSet></Tagging>";
        assert_eq!(owner_tag(tagging).as_deref(), Some("console.example.com"));
        assert_eq!(owner_tag("<Tagging><TagSet></TagSet></Tagging>"), None);
    }

    #[test]
    fn browsers_may_use_the_bucket_only_from_the_sites_domains() {
        let rule = cors(&["example.com".to_owned(), "www.example.com".to_owned()]);
        assert!(rule.contains(
            "<AllowedOrigin>https://example.com</AllowedOrigin><AllowedOrigin>https://www.example.com</AllowedOrigin>"
        ));
        assert!(rule.contains("<ExposeHeader>ETag</ExposeHeader>"));
    }
}
