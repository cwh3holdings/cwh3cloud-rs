//! A Site's own IAM user, shared by all of its Services: each Service adds an inline policy for
//! what it needs, and the Site has a single access key, kept only in its `.env`.
//!
//! The Console's IAM user may only create Site users under the `/cwh3-sites/` path, and only with
//! the `cwh3-site-boundary` permissions boundary, so it can never make a user that does more than
//! the boundary allows (`server/iam/site-boundary.json`).
//!
//! See <https://docs.aws.amazon.com/IAM/latest/UserGuide/access_policies_boundaries.html>.

use crate::models::Site;
use crate::support::aws::{Aws, REGION, Refusal, Request, blocks, first, form, unescape};

const IAM_HOST: &str = "iam.amazonaws.com";
const IAM_VERSION: &str = "2010-05-08";
const STS_HOST: &str = "sts.amazonaws.com";
const STS_VERSION: &str = "2011-06-15";
const FORM: &str = "application/x-www-form-urlencoded; charset=utf-8";

/// Where Site IAM users live, which the Console's IAM user is limited to.
pub const USER_PATH: &str = "/cwh3-sites/";

/// The managed policy that caps what any Site IAM user can do.
pub const BOUNDARY_POLICY: &str = "cwh3-site-boundary";

/// The tag naming the Console (by its domain) that made a Site's IAM user.
pub const OWNER_TAG: &str = "cwh3-console";

/// A new access key for a Site's IAM user.
pub struct AccessKey {
    pub id: String,
    pub secret: String,
}

pub fn user_name(site: &Site) -> String {
    format!("cwh3-site-{}", site.name)
}

/// IAM and STS, with the Console's key.
pub struct SiteAws {
    aws: Aws,
    account: Option<String>,
}

impl SiteAws {
    pub fn new(aws: Aws) -> Self {
        Self { aws, account: None }
    }

    /// The AWS account the Console's key belongs to. Asking needs no permission.
    pub async fn account_id(&mut self) -> Result<String, Refusal> {
        if let Some(account) = &self.account {
            return Ok(account.clone());
        }
        let body = self
            .aws
            .send(
                Request::new("sts", "AWS STS", STS_HOST, "POST", "/")
                    .body(form(&[("Action", "GetCallerIdentity"), ("Version", STS_VERSION)]), FORM),
            )
            .await?;
        let account = first(&body, "Account")
            .map(str::to_owned)
            .filter(|account| account.len() == 12 && account.bytes().all(|byte| byte.is_ascii_digit()))
            .ok_or_else(|| Refusal {
                code: None,
                message: "AWS didn't say which account the Console's key belongs to.".to_owned(),
            })?;
        self.account = Some(account.clone());
        Ok(account)
    }

    /// Makes sure the Site's IAM user exists and was made by this Console, and says what it did.
    ///
    /// A user it creates is tagged with the Console's domain. One that already exists without that
    /// tag, such as another Console's Site of the same name, is refused before anything changes,
    /// so its keys and policies are never touched. A rebuilt Shared Server on the same domain still
    /// recognizes its own users.
    pub async fn ensure_user(&mut self, site: &Site, console_domain: &str) -> Result<String, Refusal> {
        self.ensure_named_user(&user_name(site), console_domain).await
    }

    /// As [`ensure_user`](Self::ensure_user), for the user with this name.
    async fn ensure_named_user(&mut self, user: &str, console_domain: &str) -> Result<String, Refusal> {
        let boundary = format!("arn:aws:iam::{}:policy/{BOUNDARY_POLICY}", self.account_id().await?);
        // Create first rather than look the user up: until a user exists, IAM checks a lookup
        // against its name without the /cwh3-sites/ path, which the Console's policy doesn't
        // cover, so it would be refused.
        match self
            .iam(&[
                ("Action", "CreateUser"),
                ("UserName", user),
                ("Path", USER_PATH),
                ("PermissionsBoundary", &boundary),
                ("Tags.member.1.Key", OWNER_TAG),
                ("Tags.member.1.Value", console_domain),
            ])
            .await
        {
            Ok(_) => Ok(format!(
                "Created IAM user {user}, which the {BOUNDARY_POLICY} policy limits to the Site's own Services."
            )),
            Err(refusal) if refusal.code.as_deref() == Some("EntityAlreadyExists") => {
                let tags = self.iam(&[("Action", "ListUserTags"), ("UserName", user)]).await?;
                if owner(&tags).as_deref() == Some(console_domain) {
                    Ok(format!("IAM user {user} already exists."))
                } else {
                    Err(Refusal {
                        code: Some("NotThisConsoles".to_owned()),
                        message: format!(
                            "An IAM user called {user} already exists, but this Console didn't make it (it has no {OWNER_TAG} tag \
                             for {console_domain}), so nothing was changed. Another Site or Console in this AWS account uses \
                             the name. Delete that user in AWS if it is no longer used, or give this Site another name."
                        ),
                    })
                }
            }
            Err(refusal) => Err(refusal),
        }
    }

    /// Sets one of the user's inline policies, replacing it if it is there.
    pub async fn put_policy(
        &self,
        site: &Site,
        policy_name: &str,
        statements: serde_json::Value,
    ) -> Result<(), Refusal> {
        self.put_named_policy(&user_name(site), policy_name, statements).await
    }

    async fn put_named_policy(
        &self,
        user: &str,
        policy_name: &str,
        statements: serde_json::Value,
    ) -> Result<(), Refusal> {
        let document = serde_json::json!({ "Version": "2012-10-17", "Statement": statements }).to_string();
        self.iam(&[
            ("Action", "PutUserPolicy"),
            ("UserName", user),
            ("PolicyName", policy_name),
            ("PolicyDocument", &document),
        ])
        .await
        .map(|_| ())
    }

    /// Gives the user a new access key and deletes its earlier ones, so only the key about to go
    /// into the Site's `.env` works. Every Service writes the same `AWS_ACCESS_KEY_ID` into the
    /// one `.env`, so the others keep working.
    pub async fn new_key(&self, site: &Site) -> Result<AccessKey, Refusal> {
        self.new_named_key(&user_name(site)).await
    }

    /// Gives the Console its own user for sending alerts, made and limited as a Site's is, that can
    /// send from `from` alone, with a new key. It is named after the Console's domain, so two
    /// Consoles in one AWS account don't share it.
    pub async fn alerts_sender(&mut self, console_domain: &str, from: &str) -> Result<AccessKey, Refusal> {
        // IAM user names stop at 64 characters.
        let user: String = format!("cwh3-alerts-{console_domain}").chars().take(64).collect();
        self.ensure_named_user(&user, console_domain).await?;
        let policy = serde_json::json!([{
            "Sid": "SendOnlyAlerts",
            "Effect": "Allow",
            "Action": "ses:SendEmail",
            "Resource": format!("arn:aws:ses:{REGION}:{}:identity/*", self.account_id().await?),
            "Condition": { "StringEquals": { "ses:FromAddress": from } },
        }]);
        self.put_named_policy(&user, "cwh3-alerts", policy).await?;
        self.new_named_key(&user).await
    }

    async fn new_named_key(&self, user: &str) -> Result<AccessKey, Refusal> {
        let listed = self.iam(&[("Action", "ListAccessKeys"), ("UserName", user)]).await?;
        for old in access_key_ids(&listed) {
            self.iam(&[("Action", "DeleteAccessKey"), ("UserName", user), ("AccessKeyId", &old)])
                .await?;
        }
        let created = self.iam(&[("Action", "CreateAccessKey"), ("UserName", user)]).await?;
        parse_access_key(&created).ok_or_else(|| Refusal {
            code: None,
            message: "IAM didn't return the new access key.".to_owned(),
        })
    }

    async fn iam(&self, fields: &[(&str, &str)]) -> Result<String, Refusal> {
        let mut fields = fields.to_vec();
        fields.push(("Version", IAM_VERSION));
        self.aws
            .send(Request::new("iam", "IAM", IAM_HOST, "POST", "/").body(form(&fields), FORM))
            .await
    }
}

/// The domain in a user's owner tag, from ListUserTags.
fn owner(xml: &str) -> Option<String> {
    blocks(xml, "member")
        .into_iter()
        .find(|member| first(member, "Key") == Some(OWNER_TAG))
        .and_then(|member| first(member, "Value"))
        .map(unescape)
}

fn access_key_ids(xml: &str) -> Vec<String> {
    blocks(xml, "member")
        .into_iter()
        .filter_map(|member| first(member, "AccessKeyId").map(unescape))
        .collect()
}

fn parse_access_key(xml: &str) -> Option<AccessKey> {
    let key = first(xml, "AccessKey")?;
    let id = unescape(first(key, "AccessKeyId")?);
    let secret = unescape(first(key, "SecretAccessKey")?);
    let valid = id.len() == 20
        && id.starts_with("AKIA")
        && id
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
        && secret.len() == 40
        && secret
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'/' || byte == b'+');
    valid.then_some(AccessKey { id, secret })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_which_console_made_a_user() {
        let tags = "<ListUserTagsResult><Tags>\
            <member><Key>team</Key><Value>web</Value></member>\
            <member><Key>cwh3-console</Key><Value>console.example.com</Value></member>\
            </Tags></ListUserTagsResult>";
        assert_eq!(owner(tags).as_deref(), Some("console.example.com"));
        assert_eq!(owner("<ListUserTagsResult><Tags></Tags></ListUserTagsResult>"), None);
    }

    #[test]
    fn reads_the_keys_iam_lists_and_creates() {
        let listed = "<ListAccessKeysResult><AccessKeyMetadata>\
            <member><UserName>cwh3-site-demo</UserName><AccessKeyId>AKIAOLDKEY0000000001</AccessKeyId></member>\
            <member><UserName>cwh3-site-demo</UserName><AccessKeyId>AKIAOLDKEY0000000002</AccessKeyId></member>\
            </AccessKeyMetadata></ListAccessKeysResult>";
        assert_eq!(access_key_ids(listed), ["AKIAOLDKEY0000000001", "AKIAOLDKEY0000000002"]);

        // Made here so no secret-shaped text sits in the repo.
        let secret = "s".repeat(40);
        let created = format!(
            "<CreateAccessKeyResult><AccessKey><UserName>cwh3-site-demo</UserName>\
            <AccessKeyId>AKIANEWKEY0000000003</AccessKeyId><Status>Active</Status>\
            <SecretAccessKey>{secret}</SecretAccessKey></AccessKey></CreateAccessKeyResult>"
        );
        let key = parse_access_key(&created).expect("a key");
        assert_eq!(key.id, "AKIANEWKEY0000000003");
        assert_eq!(key.secret, secret);
        assert!(parse_access_key("<AccessKey><AccessKeyId>x</AccessKeyId></AccessKey>").is_none());
    }
}
