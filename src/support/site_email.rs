//! The Email Service: lets a Site send email, such as email verification on signup, through
//! Amazon SES from its own domains.
//!
//! Setting it up adds each of the Site's sending domains to SES with Easy DKIM, puts each one's
//! DKIM records in Route 53 so SES can check the Site owns it, and lets the Site's IAM user send
//! from those domains and no others.
//!
//! See <https://docs.aws.amazon.com/ses/latest/dg/send-email-authentication-dkim-easy.html>.

use serde::Serialize;

use crate::models::Site;
use crate::support::aws::{Aws, REGION, Refusal, Request};
use crate::support::route53;
use crate::support::site_aws::SiteAws;

const SES_HOST: &str = "email.us-east-1.amazonaws.com";

/// A domain as SES has it: whether it may send yet, and the DKIM records that verify it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Identity {
    pub verified: bool,
    /// SES's DKIM status, such as `PENDING`, `SUCCESS` or `FAILED`.
    pub dkim_status: String,
    pub records: Vec<DkimRecord>,
}

/// One of a domain's DKIM records, a CNAME.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DkimRecord {
    pub name: String,
    pub value: String,
}

/// A domain email is sent from, as SES has it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SendingDomain {
    pub domain: String,
    /// `None` when SES doesn't have it or can't be asked.
    pub identity: Option<Identity>,
    /// Whether the Console adds its DKIM records itself. Otherwise a person has to.
    pub is_in_route53: bool,
}

impl SendingDomain {
    pub async fn new(domain: String, identity: Option<Identity>) -> Self {
        // Only a domain that still waits for its records needs the answer.
        let is_verified = identity.as_ref().is_some_and(|identity| identity.verified);
        Self {
            is_in_route53: is_verified || route53::holds(&domain).await,
            domain,
            identity,
        }
    }
}

/// Whether SES lets the account email anyone yet. New accounts start in the sandbox, where email
/// only reaches addresses verified in SES.
///
/// See <https://docs.aws.amazon.com/ses/latest/dg/request-production-access.html>.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Account {
    pub production: bool,
    pub max_per_day: u64,
    pub sent_last_day: u64,
    /// Whether SES lets the account send at all.
    pub sending_enabled: bool,
    /// SES's view of the account's reputation: `HEALTHY`, `PROBATION` or `SHUTDOWN`.
    pub enforcement: String,
}

/// The address the Site's email comes from unless its code says otherwise.
pub fn from_address(domain: &str) -> String {
    format!("noreply@{domain}")
}

/// The domain a Domain sends from: the Route 53 hosted zone it is in. Outside Route 53 it is the
/// Domain without `www.` or `api.`.
pub async fn sending_domain(domain: &str) -> String {
    if let Some(zone) = route53::zone_name_for(domain).await {
        return zone;
    }
    without_prefix(domain).to_owned()
}

fn without_prefix(domain: &str) -> &str {
    ["www.", "api."]
        .iter()
        .find_map(|prefix| domain.strip_prefix(prefix))
        .unwrap_or(domain)
}

/// Every domain the Site sends from, its main Domain's first: one for each distinct domain among
/// its Domains, so `api.example.com` and `www.example.com` both send as `example.com`, and a Site
/// serving two brands sends from both. The Console sends from the domain chosen on the Alert
/// settings page, if one was.
pub async fn domains_for(site: &Site) -> Vec<String> {
    if site.is_console() && !site.email_domains.0.is_empty() {
        return site.email_domains.0.clone();
    }
    let mut domains: Vec<String> = Vec::new();
    for domain in site.all_domains() {
        let sending = sending_domain(domain).await;
        if !domains.contains(&sending) {
            domains.push(sending);
        }
    }
    domains
}

/// The policy that lets a Site's IAM user send email from its domains and no others. SES checks a
/// send against the most specific identity verified for the From address, so an address verified
/// on its own (such as `noreply@example.com`) is covered as well as its domain.
pub fn site_policy(account: &str, domains: &[String]) -> serde_json::Value {
    let identities: Vec<String> = domains
        .iter()
        .flat_map(|domain| {
            [
                format!("arn:aws:ses:{REGION}:{account}:identity/{domain}"),
                format!("arn:aws:ses:{REGION}:{account}:identity/*@{domain}"),
            ]
        })
        .collect();
    serde_json::json!([{
        "Sid": "SendOnlyAsTheSitesDomains",
        "Effect": "Allow",
        "Action": ["ses:SendEmail", "ses:SendRawEmail"],
        "Resource": identities,
    }])
}

/// The Console's policy: any address at its domain, as a Site's. It names the From address rather
/// than the identities, since in SES's sandbox sending also needs the permission for the
/// recipient's verified address, which is the owner's own.
fn console_policy(account: &str, domains: &[String]) -> serde_json::Value {
    let addresses: Vec<String> = domains.iter().map(|domain| format!("*@{domain}")).collect();
    serde_json::json!([{
        "Sid": "SendOnlyAsTheConsolesDomain",
        "Effect": "Allow",
        "Action": ["ses:SendEmail", "ses:SendRawEmail"],
        "Resource": format!("arn:aws:ses:{REGION}:{account}:identity/*"),
        "Condition": { "StringLike": { "ses:FromAddress": addresses } },
    }])
}

/// SES, with the Console's key.
pub struct SiteEmail {
    aws: Aws,
}

impl SiteEmail {
    pub fn new(aws: Aws) -> Self {
        Self { aws }
    }

    /// The domain's identity in SES, or `None` when it isn't in SES.
    pub async fn identity(&self, domain: &str) -> Result<Option<Identity>, Refusal> {
        let path = format!("/v2/email/identities/{domain}");
        match self.send("GET", &path, "").await {
            Ok(body) => Ok(Some(parse_identity(&body, domain))),
            Err(refusal) if refusal.code.as_deref() == Some("NotFoundException") => Ok(None),
            Err(refusal) => Err(refusal),
        }
    }

    /// Adds the domain to SES and its DKIM records to Route 53. Safe to repeat: an existing
    /// identity and existing records are kept. Fails when a DKIM record's name already has
    /// another record.
    pub async fn verify_domain(&self, domain: &str, lines: &mut Vec<String>) -> Result<(), Refusal> {
        let identity = match self.identity(domain).await? {
            Some(identity) => {
                lines.push(format!("{domain} is already in Amazon SES."));
                identity
            }
            None => {
                let body = serde_json::json!({ "EmailIdentity": domain }).to_string();
                self.send("POST", "/v2/email/identities", &body).await?;
                lines.push(format!("Added {domain} to Amazon SES."));
                self.identity(domain).await?.ok_or_else(|| Refusal {
                    code: None,
                    message: format!("Amazon SES didn't keep {domain} after adding it."),
                })?
            }
        };
        for record in identity.records {
            match route53::add_cname(&record.name, &record.value).await {
                Ok(line) => lines.push(line),
                Err(message) => return Err(Refusal { code: None, message }),
            }
        }

        Ok(())
    }

    /// Lets the Site's IAM user send from the domains alone.
    pub async fn allow_site_user(
        &self,
        users: &mut SiteAws,
        site: &Site,
        domains: &[String],
        lines: &mut Vec<String>,
    ) -> Result<(), Refusal> {
        let account = users.account_id().await?;
        let policy = if site.is_console() {
            console_policy(&account, domains)
        } else {
            site_policy(&account, domains)
        };
        users.put_policy(site, "cwh3-site-email", policy).await?;
        lines.push(format!("It may send email from {} only.", domains.join(", ")));

        Ok(())
    }

    /// Whether SES lets the account email anyone yet, or `None` when SES can't be asked.
    pub async fn account(&self) -> Option<Account> {
        let body = self.send("GET", "/v2/email/account", "").await.ok()?;
        Some(parse_account(&body))
    }

    /// Asks SES to add an email address and send it a link that verifies it, which the sandbox
    /// needs before it can be written to. An address SES already has is left as it is.
    pub async fn verify_address(&self, address: &str) -> Result<(), Refusal> {
        let body = serde_json::json!({ "EmailIdentity": address }).to_string();
        match self.send("POST", "/v2/email/identities", &body).await {
            Err(refusal) if refusal.code.as_deref() != Some("AlreadyExistsException") => Err(refusal),
            _ => Ok(()),
        }
    }

    /// Sends one plain-text email.
    pub async fn send_text(&self, from: &str, to: &str, subject: &str, text: &str) -> Result<(), Refusal> {
        let body = serde_json::json!({
            "FromEmailAddress": from,
            "Destination": { "ToAddresses": [to] },
            "Content": { "Simple": {
                "Subject": { "Data": subject, "Charset": "UTF-8" },
                "Body": { "Text": { "Data": text, "Charset": "UTF-8" } },
            } },
        })
        .to_string();
        self.send("POST", "/v2/email/outbound-emails", &body).await.map(|_| ())
    }

    async fn send(&self, method: &str, path: &str, body: &str) -> Result<String, Refusal> {
        let mut request = Request::new("ses", "Amazon SES", SES_HOST, method, path);
        if !body.is_empty() {
            request = request.body(body, "application/json");
        }
        self.aws.send(request).await
    }
}

fn parse_identity(body: &str, domain: &str) -> Identity {
    let json: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    let dkim = &json["DkimAttributes"];
    Identity {
        verified: json["VerifiedForSendingStatus"].as_bool().unwrap_or(false),
        dkim_status: dkim["Status"].as_str().unwrap_or("NOT_STARTED").to_owned(),
        records: dkim["Tokens"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(serde_json::Value::as_str)
            .map(|token| DkimRecord {
                name: format!("{token}._domainkey.{domain}"),
                value: format!("{token}.dkim.amazonses.com"),
            })
            .collect(),
    }
}

fn parse_account(body: &str) -> Account {
    let json: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    Account {
        production: json["ProductionAccessEnabled"].as_bool().unwrap_or(false),
        max_per_day: json["SendQuota"]["Max24HourSend"].as_f64().unwrap_or(0.0) as u64,
        sent_last_day: json["SendQuota"]["SentLast24Hours"].as_f64().unwrap_or(0.0) as u64,
        sending_enabled: json["SendingEnabled"].as_bool().unwrap_or(true),
        enforcement: json["EnforcementStatus"].as_str().unwrap_or("HEALTHY").to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_domain_sends_without_www_or_api() {
        assert_eq!(without_prefix("www.example.com"), "example.com");
        assert_eq!(without_prefix("api.example.com"), "example.com");
        assert_eq!(without_prefix("app.example.com"), "app.example.com");
    }

    #[test]
    fn the_policy_covers_each_domain_and_its_addresses() {
        let policy = site_policy("111122223333", &["example.com".to_owned()]);
        assert_eq!(
            policy[0]["Resource"],
            serde_json::json!([
                "arn:aws:ses:us-east-1:111122223333:identity/example.com",
                "arn:aws:ses:us-east-1:111122223333:identity/*@example.com"
            ])
        );
    }

    #[test]
    fn an_identity_lists_its_dkim_records() {
        let identity = parse_identity(
            r#"{"VerifiedForSendingStatus":false,"DkimAttributes":{"Status":"PENDING","Tokens":["abc","def"]}}"#,
            "example.com",
        );
        assert_eq!(identity.dkim_status, "PENDING");
        assert_eq!(
            identity.records[1],
            DkimRecord {
                name: "def._domainkey.example.com".to_owned(),
                value: "def.dkim.amazonses.com".to_owned()
            }
        );
    }

    #[test]
    fn the_account_says_whether_it_left_the_sandbox() {
        let account = parse_account(
            r#"{"ProductionAccessEnabled":true,"SendingEnabled":false,"EnforcementStatus":"SHUTDOWN","SendQuota":{"Max24HourSend":50000.0,"SentLast24Hours":12.0}}"#,
        );
        assert_eq!(
            account,
            Account {
                production: true,
                max_per_day: 50000,
                sent_last_day: 12,
                sending_enabled: false,
                enforcement: "SHUTDOWN".to_owned(),
            }
        );
    }
}
