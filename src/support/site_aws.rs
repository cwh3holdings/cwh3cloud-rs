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
use crate::support::console_name;

const IAM_HOST: &str = "iam.amazonaws.com";
const IAM_VERSION: &str = "2010-05-08";
const STS_HOST: &str = "sts.amazonaws.com";
const STS_VERSION: &str = "2011-06-15";
const FORM: &str = "application/x-www-form-urlencoded; charset=utf-8";

/// Where Site IAM users live, which the Console's IAM user is limited to.
pub const USER_PATH: &str = "/cwh3-sites/";

/// The managed policy that caps what any Site IAM user can do.
pub const BOUNDARY_POLICY: &str = "cwh3-site-boundary";

/// The tag naming the Console that made a Site's IAM user, bucket or distribution
/// (`support::console_name`).
pub const OWNER_TAG: &str = "cwh3-console";

/// The tag on the IAM user that holds a Console's name: what the Console went by before. It tells a
/// change of name that stopped halfway from a name another Console has.
const PREVIOUS_TAG: &str = "cwh3-console-was";

/// The code of a refusal because another Console has the name.
pub const NAME_TAKEN: &str = "NameTaken";

/// What the Console's own IAM user is called, before its name. bootstrap.sh uses the same.
const CONSOLE_USER_PREFIX: &str = "cwh3-console-";

/// The inline policies the Site's Services give its IAM user.
const POLICIES: [&str; 2] = ["cwh3-site-storage", "cwh3-site-email"];

/// The managed policy that lets the Console remove what it made in AWS, from bootstrap.sh's
/// CloudShell block or the Remove Site page's. `ACCOUNT_ID`, `CONSOLE_NAME` and `CONSOLE_USER`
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

/// The Console's is named after its own name in AWS, so two Consoles in one account don't share it.
pub fn user_name(site: &Site) -> String {
    if site.is_console() {
        return console_user_name(&console_name::current().unwrap_or_else(|| site.domain.clone()));
    }
    format!("cwh3-site-{}", site.name)
}

/// The IAM user that holds a Console's name, which its own Email Service uses.
pub fn console_user_name(console_name: &str) -> String {
    // IAM user names stop at 64 characters.
    format!("cwh3-site-{}-{console_name}", Site::CONSOLE)
        .chars()
        .take(64)
        .collect()
}

/// IAM and STS, with the Console's key.
pub struct SiteAws {
    aws: Aws,
    account: Option<String>,
    /// The Console's name, when it isn't the one it goes by now.
    name: Option<String>,
}

impl SiteAws {
    pub fn new(aws: Aws) -> Self {
        Self {
            aws,
            account: None,
            name: None,
        }
    }

    /// Acts for the Console under another name, while it is being renamed.
    pub fn named(mut self, console_name: &str) -> Self {
        self.name = Some(console_name.to_owned());
        self
    }

    fn user_name(&self, site: &Site) -> String {
        match &self.name {
            Some(name) if site.is_console() => console_user_name(name),
            _ => user_name(site),
        }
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
    /// A user it creates is tagged with the Console's name. One that already exists without that
    /// tag, such as another Console's Site of the same name, is refused before anything changes,
    /// so its keys and policies are never touched. A rebuilt Shared Server with the same name still
    /// recognizes its own users.
    pub async fn ensure_user(&mut self, site: &Site, console_name: &str) -> Result<String, Refusal> {
        let user = self.user_name(site);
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
                ("Tags.member.1.Value", console_name),
            ])
            .await
        {
            Ok(_) => Ok(format!(
                "Created IAM user {user}, which the {BOUNDARY_POLICY} policy limits to the Site's own Services."
            )),
            Err(refusal) if refusal.code.as_deref() == Some("EntityAlreadyExists") => {
                let tags = self.iam(&[("Action", "ListUserTags"), ("UserName", &user)]).await?;
                if owner(&tags).as_deref() == Some(console_name) {
                    Ok(format!("IAM user {user} already exists."))
                } else {
                    Err(Refusal {
                        code: Some("NotThisConsoles".to_owned()),
                        message: format!(
                            "An IAM user called {user} already exists, but this Console didn't make it (it has no {OWNER_TAG} tag \
                             for {console_name}), so nothing was changed. Another Site or Console in this AWS account uses \
                             the name {}. Delete that user in AWS if it is no longer used, or give this Site another name.",
                            site.name
                        ),
                    })
                }
            }
            Err(refusal) => Err(refusal),
        }
    }

    /// Takes the name `new` for the Console that goes by `old`, by making the IAM user that holds it.
    /// Refused with [`NAME_TAKEN`] when another Console in this AWS account has it. Safe to repeat.
    pub async fn take_name(&mut self, old: &str, new: &str) -> Result<(), Refusal> {
        let user = console_user_name(new);
        let boundary = format!("arn:aws:iam::{}:policy/{BOUNDARY_POLICY}", self.account_id().await?);
        match self
            .iam(&[
                ("Action", "CreateUser"),
                ("UserName", &user),
                ("Path", USER_PATH),
                ("PermissionsBoundary", &boundary),
                ("Tags.member.1.Key", OWNER_TAG),
                ("Tags.member.1.Value", new),
                ("Tags.member.2.Key", PREVIOUS_TAG),
                ("Tags.member.2.Value", old),
            ])
            .await
        {
            Ok(_) => Ok(()),
            Err(refusal) if refusal.code.as_deref() == Some("EntityAlreadyExists") => {
                let tags = self.iam(&[("Action", "ListUserTags"), ("UserName", &user)]).await?;
                if owner(&tags).as_deref() == Some(new) && tag(&tags, PREVIOUS_TAG).as_deref() == Some(old) {
                    return Ok(());
                }
                Err(Refusal {
                    code: Some(NAME_TAKEN.to_owned()),
                    message: format!(
                        "Another Console in this AWS account is already called {new}. Choose another name."
                    ),
                })
            }
            Err(refusal) => Err(refusal),
        }
    }

    /// Moves an IAM user's label from the Console's old name to its new one. Returns whether it
    /// carries the new one now: a user that is gone, or that another Console made, is left alone.
    pub async fn relabel_user(&self, user: &str, old: &str, new: &str) -> Result<bool, Refusal> {
        let tags = match self.iam(&[("Action", "ListUserTags"), ("UserName", user)]).await {
            Ok(tags) => tags,
            Err(refusal) if refusal.code.as_deref() == Some("NoSuchEntity") => return Ok(false),
            Err(refusal) => return Err(refusal),
        };
        match owner(&tags) {
            Some(owner) if owner == new => Ok(true),
            Some(owner) if owner == old => self
                .iam(&[
                    ("Action", "TagUser"),
                    ("UserName", user),
                    ("Tags.member.1.Key", OWNER_TAG),
                    ("Tags.member.1.Value", new),
                ])
                .await
                .map(|_| true),
            _ => Ok(false),
        }
    }

    /// Labels an IAM user that has no label as this Console's, for a Site that moved here. Returns
    /// whether it carries the label now: a user that is gone doesn't.
    pub async fn adopt_user(&self, user: &str, console_name: &str) -> Result<bool, Refusal> {
        let tags = match self.iam(&[("Action", "ListUserTags"), ("UserName", user)]).await {
            Ok(tags) => tags,
            Err(refusal) if refusal.code.as_deref() == Some("NoSuchEntity") => return Ok(false),
            Err(refusal) => return Err(refusal),
        };
        if needs_label(owner(&tags).as_deref(), console_name, &format!("The IAM user {user}"))? {
            self.iam(&[
                ("Action", "TagUser"),
                ("UserName", user),
                ("Tags.member.1.Key", OWNER_TAG),
                ("Tags.member.1.Value", console_name),
            ])
            .await?;
        }
        Ok(true)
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
            ("UserName", &self.user_name(site)),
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
        for old in self.key_ids(site).await? {
            self.delete_key(site, &old).await?;
        }
        self.create_key(site).await
    }

    /// The ids of the user's access keys.
    pub async fn key_ids(&self, site: &Site) -> Result<Vec<String>, Refusal> {
        let user = self.user_name(site);
        let listed = self.iam(&[("Action", "ListAccessKeys"), ("UserName", &user)]).await?;
        Ok(access_key_ids(&listed))
    }

    pub async fn delete_key(&self, site: &Site, id: &str) -> Result<(), Refusal> {
        self.iam(&[
            ("Action", "DeleteAccessKey"),
            ("UserName", &self.user_name(site)),
            ("AccessKeyId", id),
        ])
        .await
        .map(|_| ())
    }

    /// Gives the user another access key next to the ones it has. IAM allows two.
    pub async fn create_key(&self, site: &Site) -> Result<AccessKey, Refusal> {
        let user = self.user_name(site);
        let created = self.iam(&[("Action", "CreateAccessKey"), ("UserName", &user)]).await?;
        parse_access_key(&created).ok_or_else(|| Refusal {
            code: None,
            message: "IAM didn't return the new access key.".to_owned(),
        })
    }

    /// Whether the Console's IAM user has the policy that lets it remove things, as this Build has
    /// it. The policy lets the user read that one policy, so not being allowed to means it isn't there.
    pub async fn remove_access(&self, console_name: &str) -> RemoveAccess {
        match self.check_remove_policy(console_name).await {
            Ok(access) => access,
            Err(refusal) => RemoveAccess::Unknown {
                reason: refusal.message,
            },
        }
    }

    async fn check_remove_policy(&self, console_name: &str) -> Result<RemoveAccess, Refusal> {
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
        let wanted = wanted_user(&user, console_name::chosen().as_deref());
        let expected = remove_policy(&account, &wanted, console_name);
        let missing = RemoveAccess::Missing {
            paste: remove_paste(&account, &user, &wanted, &expected),
        };
        if user != wanted {
            return Ok(missing);
        }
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
    pub async fn remove_user(&self, site: &Site, console_name: &str) -> Result<(), Refusal> {
        let user = self.user_name(site);
        let is_gone = |refusal: &Refusal| refusal.code.as_deref() == Some("NoSuchEntity");
        if !self.check_owner(site, console_name).await? {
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
    pub async fn check_owner(&self, site: &Site, console_name: &str) -> Result<bool, Refusal> {
        let user = self.user_name(site);
        let is_gone = |refusal: &Refusal| refusal.code.as_deref() == Some("NoSuchEntity");
        let tags = match self.iam(&[("Action", "ListUserTags"), ("UserName", &user)]).await {
            Ok(tags) => tags,
            Err(refusal) if is_gone(&refusal) => return Ok(false),
            Err(refusal) => return Err(refusal),
        };
        if owner(&tags).as_deref() != Some(console_name) {
            return Err(Refusal {
                code: Some("NotThisConsoles".to_owned()),
                message: format!(
                    "This Console didn't make the IAM user {user} (it has no {OWNER_TAG} tag for {console_name}), \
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

/// Whether `thing` still has to be labeled as this Console's. One with another Console's label is
/// refused.
pub(crate) fn needs_label(owner: Option<&str>, console_name: &str, thing: &str) -> Result<bool, Refusal> {
    match owner {
        None => Ok(true),
        Some(owner) if owner == console_name => Ok(false),
        Some(owner) => Err(Refusal {
            code: Some("NotThisConsoles".to_owned()),
            message: format!("{thing} belongs to the Console named {owner}, so it was left alone."),
        }),
    }
}

fn remove_policy(account: &str, user: &str, console_name: &str) -> String {
    REMOVE_POLICY
        .replace("ACCOUNT_ID", account)
        .replace("CONSOLE_NAME", console_name)
        .replace("CONSOLE_USER", user)
}

/// What the Console's own IAM user should be called: after its name once it has one. A user that
/// bootstrap.sh didn't name is left as it is.
fn wanted_user(user: &str, chosen_name: Option<&str>) -> String {
    match chosen_name {
        Some(name) if user.starts_with(CONSOLE_USER_PREFIX) => format!("{CONSOLE_USER_PREFIX}{name}"),
        _ => user.to_owned(),
    }
}

/// What to paste into AWS CloudShell to give the Console's IAM user the remove policy, or to
/// bring it up to date, and to rename it to `wanted` when it has another name. It runs in a
/// subshell, so stopping doesn't close CloudShell, and it is safe to paste again.
fn remove_paste(account: &str, user: &str, wanted: &str, policy: &str) -> String {
    let (rename, clean_up) = if user == wanted {
        (String::new(), String::new())
    } else {
        rename_paste(account, user, wanted)
    };
    format!(
        r#"(
set -e
export AWS_PAGER=""
if [ "$(aws sts get-caller-identity --query Account --output text)" != "{account}" ]; then
  echo "Stopped: sign in to AWS account {account} first. Nothing was changed."
  exit 1
fi
{rename}cat > cwh3-remove.json <<'JSON'
{policy}
JSON
ARN="arn:aws:iam::{account}:policy/{wanted}-remove"
if aws iam get-policy --policy-arn "$ARN" >/dev/null 2>&1; then
  for old in $(aws iam list-policy-versions --policy-arn "$ARN" --query 'Versions[?!IsDefaultVersion].VersionId' --output text); do
    aws iam delete-policy-version --policy-arn "$ARN" --version-id "$old"
  done
  aws iam create-policy-version --policy-arn "$ARN" --policy-document file://cwh3-remove.json --set-as-default >/dev/null
else
  aws iam create-policy --policy-name "{wanted}-remove" --policy-document file://cwh3-remove.json >/dev/null
fi
aws iam attach-user-policy --user-name "{wanted}" --policy-arn "$ARN"
{clean_up}echo "Done. Go back to the Console and press Check again."
)
"#,
        policy = policy.trim_end(),
    )
}

/// The parts of the paste that rename the Console's IAM user, whose key keeps working, and move
/// what the Console's own key can't touch: the backups bucket and user, which keep their names and
/// get the new label. The old remove policy goes last, once the new one is in place.
fn rename_paste(account: &str, user: &str, wanted: &str) -> (String, String) {
    let old = user.strip_prefix(CONSOLE_USER_PREFIX).unwrap_or(user);
    let new = wanted.strip_prefix(CONSOLE_USER_PREFIX).unwrap_or(wanted);
    // As server/iam/backups-setup.sh names them.
    let slug: String = old.replace('.', "-").chars().take(32).collect();
    let bucket = format!("cwh3cloud-backups-{account}-{}", slug.trim_end_matches('-'));
    let backup_user: String = format!("cwh3-backup-{old}").chars().take(64).collect();
    let rename = format!(
        r#"if ! aws iam get-user --user-name "{wanted}" >/dev/null 2>&1; then
  aws iam update-user --user-name "{user}" --new-user-name "{wanted}"
  aws iam wait user-exists --user-name "{wanted}"
elif aws iam get-user --user-name "{user}" >/dev/null 2>&1; then
  echo "Stopped: an IAM user called {wanted} already exists. Nothing was changed."
  exit 1
fi
"#
    );
    let clean_up = format!(
        r#"OLD_ARN="arn:aws:iam::{account}:policy/{user}-remove"
if aws iam get-policy --policy-arn "$OLD_ARN" >/dev/null 2>&1; then
  aws iam detach-user-policy --user-name "{wanted}" --policy-arn "$OLD_ARN" 2>/dev/null || true
  for old in $(aws iam list-policy-versions --policy-arn "$OLD_ARN" --query 'Versions[?!IsDefaultVersion].VersionId' --output text); do
    aws iam delete-policy-version --policy-arn "$OLD_ARN" --version-id "$old"
  done
  aws iam delete-policy --policy-arn "$OLD_ARN"
fi
LABEL="[?Key=='{OWNER_TAG}'].Value | [0]"
if [ "$(aws s3api get-bucket-tagging --bucket "{bucket}" --query "TagSet$LABEL" --output text 2>/dev/null)" = "{old}" ]; then
  aws s3api put-bucket-tagging --bucket "{bucket}" --tagging "TagSet=[{{Key={OWNER_TAG},Value={new}}}]"
fi
if [ "$(aws iam list-user-tags --user-name "{backup_user}" --query "Tags$LABEL" --output text 2>/dev/null)" = "{old}" ]; then
  aws iam tag-user --user-name "{backup_user}" --tags "Key={OWNER_TAG},Value={new}"
fi
"#
    );
    (rename, clean_up)
}

/// The Console in a user's owner tag, from ListUserTags.
fn owner(xml: &str) -> Option<String> {
    tag(xml, OWNER_TAG)
}

fn tag(xml: &str, key: &str) -> Option<String> {
    blocks(xml, "member")
        .into_iter()
        .find(|member| first(member, "Key") == Some(key))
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
    fn a_named_console_wants_its_user_named_after_it() {
        assert_eq!(
            wanted_user("cwh3-console-console.example.com", Some("main-cloud")),
            "cwh3-console-main-cloud"
        );
        assert_eq!(
            wanted_user("cwh3-console-console.example.com", None),
            "cwh3-console-console.example.com"
        );
        assert_eq!(wanted_user("someone-else", Some("main-cloud")), "someone-else");
    }

    #[test]
    fn the_paste_renames_the_user_only_when_its_name_differs() {
        let user = "cwh3-console-console.example.com";
        let paste = remove_paste("111122223333", user, "cwh3-console-main-cloud", "{}");
        assert!(paste.contains(&format!(
            "aws iam update-user --user-name \"{user}\" --new-user-name \"cwh3-console-main-cloud\""
        )));
        assert!(paste.contains("cwh3cloud-backups-111122223333-console-example-com"));
        assert!(paste.contains("TagSet=[{Key=cwh3-console,Value=main-cloud}]"));
        assert!(paste.contains("\"cwh3-backup-console.example.com\""));

        let same = remove_paste("111122223333", user, user, "{}");
        assert!(!same.contains("update-user") && !same.contains("cwh3cloud-backups"));
    }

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
