//! A Site's own IAM user, shared by all of its Services: each Service adds an inline policy for
//! what it needs, and the Site has a single access key, kept only in its `.env`.
//!
//! The Console's IAM user may only create Site users under the `/cwh3-sites/` path, and only with
//! the `cwh3-site-boundary` permissions boundary, so it can never make a user that does more than
//! the boundary allows (`server/iam/site-boundary.json`).
//!
//! See <https://docs.aws.amazon.com/IAM/latest/UserGuide/access_policies_boundaries.html>.

use crate::models::Site;
use serde::Serialize;

use crate::support::aws::{Aws, Refusal, Request, blocks, decode, first, form, unescape};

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

/// The inline policies the Site's Services give its IAM user.
const POLICIES: [&str; 2] = ["cwh3-site-storage", "cwh3-site-email"];

/// The managed policy that lets the Console remove what it made in AWS, from bootstrap.sh's
/// CloudShell block or the Remove Site page's. `ACCOUNT_ID`, `CONSOLE_DOMAIN` and `CONSOLE_USER`
/// are filled in by whoever uses it.
const REMOVE_POLICY: &str = include_str!("../../server/iam/console-remove.json");

/// A new access key for a Site's IAM user.
pub struct AccessKey {
    pub id: String,
    pub secret: String,
}

/// Whether the Console's key may remove what the Console made in AWS.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum RemoveAccess {
    Ready,
    /// Its IAM user doesn't have the policy, or an older one. Pasting this into AWS CloudShell
    /// gives it.
    Missing {
        paste: String,
    },
    /// AWS couldn't be asked.
    Unknown {
        reason: String,
    },
}

/// The Console's is named after its domain too, so two Consoles in one AWS account don't share it.
pub fn user_name(site: &Site) -> String {
    if site.is_console() {
        // IAM user names stop at 64 characters.
        return format!("cwh3-site-{}-{}", site.name, site.domain)
            .chars()
            .take(64)
            .collect();
    }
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
        let user = user_name(site);
        let boundary = format!("arn:aws:iam::{}:policy/{BOUNDARY_POLICY}", self.account_id().await?);
        // Create first rather than look the user up: until a user exists, IAM checks a lookup
        // against its name without the /cwh3-sites/ path, which the Console's policy doesn't
        // cover, so it would be refused.
        match self
            .iam(&[
                ("Action", "CreateUser"),
                ("UserName", &user),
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
                let tags = self.iam(&[("Action", "ListUserTags"), ("UserName", &user)]).await?;
                if owner(&tags).as_deref() == Some(console_domain) {
                    Ok(format!("IAM user {user} already exists."))
                } else {
                    Err(Refusal {
                        code: Some("NotThisConsoles".to_owned()),
                        message: format!(
                            "An IAM user called {user} already exists, but this Console didn't make it (it has no {OWNER_TAG} tag \
                             for {console_domain}), so nothing was changed. Another Site or Console in this AWS account uses \
                             the name {}. Delete that user in AWS if it is no longer used, or give this Site another name.",
                            site.name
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
        let document = serde_json::json!({ "Version": "2012-10-17", "Statement": statements }).to_string();
        self.iam(&[
            ("Action", "PutUserPolicy"),
            ("UserName", &user_name(site)),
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
        let user = user_name(site);
        let listed = self.iam(&[("Action", "ListAccessKeys"), ("UserName", &user)]).await?;
        for old in access_key_ids(&listed) {
            self.iam(&[
                ("Action", "DeleteAccessKey"),
                ("UserName", &user),
                ("AccessKeyId", &old),
            ])
            .await?;
        }
        let created = self.iam(&[("Action", "CreateAccessKey"), ("UserName", &user)]).await?;
        parse_access_key(&created).ok_or_else(|| Refusal {
            code: None,
            message: "IAM didn't return the new access key.".to_owned(),
        })
    }

    /// Whether the Console's IAM user has the policy that lets it remove things, as this Build has
    /// it. The policy lets the user read that one policy, so not being allowed to means it isn't there.
    pub async fn remove_access(&self, console_domain: &str) -> RemoveAccess {
        match self.check_remove_policy(console_domain).await {
            Ok(access) => access,
            Err(refusal) => RemoveAccess::Unknown {
                reason: refusal.message,
            },
        }
    }

    async fn check_remove_policy(&self, console_domain: &str) -> Result<RemoveAccess, Refusal> {
        let body = self
            .aws
            .send(
                Request::new("sts", "AWS STS", STS_HOST, "POST", "/")
                    .body(form(&[("Action", "GetCallerIdentity"), ("Version", STS_VERSION)]), FORM),
            )
            .await?;
        let (account, user) = first(&body, "Arn").and_then(caller).ok_or_else(|| Refusal {
            code: None,
            message: "The Console's AWS key doesn't belong to an IAM user.".to_owned(),
        })?;
        let expected = remove_policy(&account, &user, console_domain);
        let missing = RemoveAccess::Missing {
            paste: remove_paste(&account, &user, &expected),
        };
        let arn = format!("arn:aws:iam::{account}:policy/{user}-remove");
        let is_missing = |refusal: &Refusal| matches!(refusal.code.as_deref(), Some("AccessDenied" | "NoSuchEntity"));

        let version = match self.iam(&[("Action", "GetPolicy"), ("PolicyArn", &arn)]).await {
            Ok(policy) => first(&policy, "DefaultVersionId").map(unescape).unwrap_or_default(),
            Err(refusal) if is_missing(&refusal) => return Ok(missing),
            Err(refusal) => return Err(refusal),
        };
        let document = match self
            .iam(&[
                ("Action", "GetPolicyVersion"),
                ("PolicyArn", &arn),
                ("VersionId", &version),
            ])
            .await
        {
            Ok(version) => first(&version, "Document").map(|document| decode(&unescape(document))),
            Err(refusal) if is_missing(&refusal) => return Ok(missing),
            Err(refusal) => return Err(refusal),
        };
        let parse = |json: &str| serde_json::from_str::<serde_json::Value>(json).ok();
        let is_current = document.as_deref().and_then(parse) == parse(&expected);

        Ok(if is_current { RemoveAccess::Ready } else { missing })
    }

    /// Deletes the Site's IAM user with its keys and policies. One that is gone already is fine;
    /// one that another Console made is refused before anything changes.
    pub async fn remove_user(&self, site: &Site, console_domain: &str) -> Result<(), Refusal> {
        let user = user_name(site);
        let is_gone = |refusal: &Refusal| refusal.code.as_deref() == Some("NoSuchEntity");
        if !self.check_owner(site, console_domain).await? {
            return Ok(());
        }

        let listed = self.iam(&[("Action", "ListAccessKeys"), ("UserName", &user)]).await?;
        for key in access_key_ids(&listed) {
            self.iam(&[
                ("Action", "DeleteAccessKey"),
                ("UserName", &user),
                ("AccessKeyId", &key),
            ])
            .await?;
        }
        for policy in POLICIES {
            match self
                .iam(&[
                    ("Action", "DeleteUserPolicy"),
                    ("UserName", &user),
                    ("PolicyName", policy),
                ])
                .await
            {
                Err(refusal) if !is_gone(&refusal) => return Err(refusal),
                _ => {}
            }
        }
        match self.iam(&[("Action", "DeleteUser"), ("UserName", &user)]).await {
            Err(refusal) if !is_gone(&refusal) => Err(refusal),
            _ => Ok(()),
        }
    }

    /// Whether the Site's IAM user is there. Refuses one that another Console made.
    pub async fn check_owner(&self, site: &Site, console_domain: &str) -> Result<bool, Refusal> {
        let user = user_name(site);
        let is_gone = |refusal: &Refusal| refusal.code.as_deref() == Some("NoSuchEntity");
        let tags = match self.iam(&[("Action", "ListUserTags"), ("UserName", &user)]).await {
            Ok(tags) => tags,
            Err(refusal) if is_gone(&refusal) => return Ok(false),
            Err(refusal) => return Err(refusal),
        };
        if owner(&tags).as_deref() != Some(console_domain) {
            return Err(Refusal {
                code: Some("NotThisConsoles".to_owned()),
                message: format!(
                    "This Console didn't make the IAM user {user} (it has no {OWNER_TAG} tag for {console_domain}), \
                     so it was left alone."
                ),
            });
        }

        Ok(true)
    }

    async fn iam(&self, fields: &[(&str, &str)]) -> Result<String, Refusal> {
        let mut fields = fields.to_vec();
        fields.push(("Version", IAM_VERSION));
        self.aws
            .send(Request::new("iam", "IAM", IAM_HOST, "POST", "/").body(form(&fields), FORM))
            .await
    }
}

/// The account and name of the IAM user an ARN such as
/// `arn:aws:iam::111122223333:user/cwh3-console-console.example.com` names.
fn caller(arn: &str) -> Option<(String, String)> {
    let (account, user) = arn.strip_prefix("arn:aws:iam::")?.split_once(":user/")?;
    let name = user.rsplit('/').next()?;
    let is_safe = |text: &str| {
        !text.is_empty()
            && text
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"+=,.@_-".contains(&byte))
    };
    (is_safe(account) && is_safe(name)).then(|| (account.to_owned(), name.to_owned()))
}

fn remove_policy(account: &str, user: &str, console_domain: &str) -> String {
    REMOVE_POLICY
        .replace("ACCOUNT_ID", account)
        .replace("CONSOLE_DOMAIN", console_domain)
        .replace("CONSOLE_USER", user)
}

/// What to paste into AWS CloudShell to give the Console's IAM user the remove policy, or to
/// bring it up to date. It runs in a subshell, so stopping doesn't close CloudShell.
fn remove_paste(account: &str, user: &str, policy: &str) -> String {
    format!(
        r#"(
set -e
export AWS_PAGER=""
if [ "$(aws sts get-caller-identity --query Account --output text)" != "{account}" ]; then
  echo "Stopped: sign in to AWS account {account} first. Nothing was changed."
  exit 1
fi
cat > cwh3-remove.json <<'JSON'
{policy}
JSON
ARN="arn:aws:iam::{account}:policy/{user}-remove"
if aws iam get-policy --policy-arn "$ARN" >/dev/null 2>&1; then
  for old in $(aws iam list-policy-versions --policy-arn "$ARN" --query 'Versions[?!IsDefaultVersion].VersionId' --output text); do
    aws iam delete-policy-version --policy-arn "$ARN" --version-id "$old"
  done
  aws iam create-policy-version --policy-arn "$ARN" --policy-document file://cwh3-remove.json --set-as-default >/dev/null
else
  aws iam create-policy --policy-name "{user}-remove" --policy-document file://cwh3-remove.json >/dev/null
fi
aws iam attach-user-policy --user-name "{user}" --policy-arn "$ARN"
echo "Done. Go back to the Console and press Check again."
)
"#,
        policy = policy.trim_end(),
    )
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
    fn the_remove_policy_is_filled_in_and_never_covers_backups() {
        let (account, user) =
            caller("arn:aws:iam::111122223333:user/cwh3-console-console.example.com").expect("a user");
        let policy = remove_policy(&account, &user, "console.example.com");
        assert!(!policy.contains("ACCOUNT_ID") && !policy.contains("CONSOLE_"));
        let policy: serde_json::Value = serde_json::from_str(&policy).expect("JSON");
        let statements = policy["Statement"].as_array().expect("statements");
        for action in ["iam:DeleteUser", "cloudfront:DeleteDistribution"] {
            let statement = statements
                .iter()
                .find(|statement| statement["Action"].to_string().contains(&format!("\"{action}\"")))
                .expect(action);
            assert_eq!(
                statement["Condition"]["StringEquals"]["aws:ResourceTag/cwh3-console"],
                "console.example.com"
            );
        }
        assert!(statements.iter().any(|statement| {
            statement["Effect"] == "Deny" && statement["Resource"][0] == "arn:aws:s3:::cwh3cloud-backups-*"
        }));
    }

    #[test]
    fn only_an_iam_users_key_can_be_given_the_policy() {
        assert_eq!(caller("arn:aws:iam::111122223333:root"), None);
        assert_eq!(caller("arn:aws:iam::111122223333:user/a\"; rm b"), None);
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
