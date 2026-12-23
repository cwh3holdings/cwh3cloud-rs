use laravel::inertia::{self, Page, props};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::models::{AlertSettings, User};
use crate::support::alerts::{self, Limits, Sender};
use crate::support::aws::{Aws, Refusal};
use crate::support::shared_server;
use crate::support::site_aws::SiteAws;
use crate::support::site_email::{Account, SiteEmail};

const POLICY: &str = include_str!("../../../../server/iam/console-alerts.json");

#[laravel::input]
#[validate(authenticated)]
pub struct UpdateAlerts {
    #[transform(lowercase)]
    #[validate(required, email, max_length(255))]
    email: String,
    #[validate(max_length(2000))]
    outside_check_url: Option<String>,
}

pub async fn show(user: Authenticated<User>) -> laravel::Result<Page> {
    let settings = AlertSettings::current().await?;
    let state = alerts::state().await;
    let from_address = match &settings {
        Some(settings) => Some(settings.from_address.clone()),
        None => alerts::from_address().await,
    };
    let is_verified = match (Aws::from_config(), settings.as_ref().and_then(sending_domain)) {
        (Some(aws), Some(domain)) => SiteEmail::new(aws)
            .identity(domain)
            .await
            .ok()
            .map(|identity| identity.is_some_and(|identity| identity.verified)),
        _ => None,
    };

    Ok(inertia::render(
        "settings/Alerts",
        props! {
            is_on => settings.is_some(),
            email => settings.as_ref().map_or_else(|| user.email.clone(), |settings| settings.email.clone()),
            outside_check_url => settings.as_ref().and_then(|settings| settings.outside_check_url.clone()),
            tested_at => settings.as_ref().and_then(|settings| settings.tested_at),
            from_address,
            is_verified,
            is_configured => Aws::from_config().is_some(),
            permission_commands => settings
                .as_ref()
                .filter(|settings| settings.needs_permission)
                .and_then(|_| shared_server::console_domain())
                .map(|domain| permission_commands(&domain)),
            send_error => state.send_error,
            checked_at => state.checked_at,
            limits => Limits::current(),
        },
    ))
}

fn sending_domain(settings: &AlertSettings) -> Option<&str> {
    settings.from_address.split_once('@').map(|(_, domain)| domain)
}

/// Saves where alerts go, and gets Amazon SES ready to send them.
pub async fn update(
    _user: Authenticated<User>,
    session: Session,
    Valid(form): Valid<UpdateAlerts>,
) -> laravel::Result<Redirect> {
    let email = form.email.trim().to_owned();
    let outside_check_url = form
        .outside_check_url
        .map(|url| url.trim().to_owned())
        .filter(|url| !url.is_empty());
    if outside_check_url
        .as_deref()
        .is_some_and(|url| !url.starts_with("https://") || url.contains(char::is_whitespace))
    {
        invalid!(outside_check_url => "Enter the check's full address, starting with https://.");
    }
    let Some(from_address) = alerts::from_address().await else {
        invalid!(email => "The Console doesn't know its own domain. Set APP_URL in its .env first.");
    };

    let mut settings = match AlertSettings::current().await? {
        Some(mut settings) => {
            let is_same = settings.email == email && settings.from_address == from_address;
            let tested_at = settings.tested_at.filter(|_| is_same);
            let row = &mut settings;
            update!(row {
                email: email,
                from_address: from_address,
                outside_check_url: outside_check_url,
                tested_at: tested_at,
            })
            .await?;
            settings
        }
        None => {
            create!(AlertSettings {
                email: email,
                from_address: from_address,
                outside_check_url: outside_check_url,
                needs_permission: false,
            })
            .await?
        }
    };

    let prepared = prepare(&mut settings).await?;
    let needs_permission = prepared.as_ref().is_err_and(Refusal::is_missing_permission);
    if settings.needs_permission != needs_permission {
        let row = &mut settings;
        update!(row {
            needs_permission: needs_permission
        })
        .await?;
    }
    let status = match prepared {
        Ok(None) => "Alerts saved. Send a test to check that they reach you.".to_owned(),
        Ok(Some(note)) => format!("Alerts saved. {note}"),
        Err(refusal) => format!("Alerts saved, but email can't be sent yet. {refusal}"),
    };
    session.flash("status", status);

    Ok(redirect!(show))
}

/// Gets AWS ready as a Site's Email Service does: the domain alerts come from is added to SES, and
/// the Console gets a user of its own that can only send from the alerts address. A sender that a
/// test email has worked with is kept.
async fn prepare(settings: &mut AlertSettings) -> laravel::Result<Result<Option<String>, Refusal>> {
    let (Some(aws), Some(console)) = (Aws::from_config(), shared_server::console_domain()) else {
        return Ok(Err(Refusal {
            code: None,
            message: "The Console has no AWS key.".to_owned(),
        }));
    };
    let note = match prepare_ses(&SiteEmail::new(aws.clone()), settings).await {
        Ok(note) => note,
        Err(refusal) => return Ok(Err(refusal)),
    };
    if settings.sender_key_id.is_none() || settings.tested_at.is_none() {
        let key = match SiteAws::new(aws).alerts_sender(&console, &settings.from_address).await {
            Ok(key) => key,
            // A key that already sends, such as the main one after a paste, is enough.
            Err(refusal) if settings.tested_at.is_some() && refusal.is_missing_permission() => return Ok(Ok(note)),
            Err(refusal) => return Ok(Err(refusal)),
        };
        update!(settings {
            sender_key_id: key.id,
            sender_secret: key.secret,
        })
        .await?;
    }
    Ok(Ok(note))
}

/// Adds the domain alerts come from to SES, and the address they go to while SES's sandbox needs that.
async fn prepare_ses(ses: &SiteEmail, settings: &AlertSettings) -> Result<Option<String>, Refusal> {
    let domain = sending_domain(settings).unwrap_or_default();
    ses.verify_domain(domain, &mut Vec::new()).await?;

    let account = ses.account().await;
    if needs_own_verification(account.as_ref(), &settings.email, domain) {
        ses.verify_address(&settings.email).await?;
        return Ok(Some(format!(
            "Amazon SES is still in its sandbox, so AWS has to know {} is yours: open the email it sent there and click its link, unless you did before.",
            settings.email
        )));
    }
    Ok(None)
}

/// In the sandbox SES writes only to addresses it has verified, or at a domain it has.
fn needs_own_verification(account: Option<&Account>, email: &str, sending_domain: &str) -> bool {
    account.is_some_and(|account| !account.production)
        && email.split_once('@').is_none_or(|(_, domain)| domain != sending_domain)
}

/// Turns alert emails off. The checks still run, and what they find shows on the Dashboard.
pub async fn destroy(_user: Authenticated<User>, session: Session) -> laravel::Result<Redirect> {
    AlertSettings::query().delete().await?;
    session.flash(
        "status",
        "Alert emails are off. Open alerts still show on the Dashboard.".to_owned(),
    );

    Ok(redirect!(show))
}

/// Emails a test alert to the saved address.
pub async fn send_test(_user: Authenticated<User>, session: Session) -> laravel::Result<Redirect> {
    let Some(mut settings) = AlertSettings::current().await? else {
        session.flash("status", "Save an email address first.".to_owned());
        return Ok(redirect!(show));
    };
    let url = laravel::config().app.url.trim_end_matches('/').to_owned();
    let text = format!(
        "This is a test from the CWH3 Cloud Console. Alerts about the server and its Sites will reach you here.\n\nChange where they go: {url}/settings/alerts\n"
    );
    let sender = Sender::of(&settings)?;
    let result = alerts::send(
        sender.as_ref(),
        &settings.from_address,
        &settings.email,
        "Test alert from CWH3 Cloud",
        &text,
    )
    .await;
    let status = match result {
        Ok(()) => {
            let row = &mut settings;
            update!(row {
                tested_at: laravel::now().timestamp(),
                needs_permission: false,
            })
            .await?;
            format!(
                "Amazon SES accepted a test email to {}. Check that it arrives.",
                settings.email
            )
        }
        // A key made moments ago isn't known everywhere in AWS yet.
        Err(refusal) if sender.is_some() && settings.tested_at.is_none() => {
            format!("The test wasn't sent. AWS can take a minute to accept a new key, so try again shortly. {refusal}")
        }
        Err(refusal) => {
            if refusal.is_missing_permission() && sender.is_none() {
                let row = &mut settings;
                update!(row { needs_permission: true }).await?;
            }
            format!("The test wasn't sent. {refusal}")
        }
    };
    session.flash("status", status);

    Ok(redirect!(show))
}

/// What to paste into AWS CloudShell where the Console's IAM user lacks the permissions Email needs,
/// such as one made before Email existed. With it the Console sends alerts with its main key. It adds
/// one policy and changes nothing else.
fn permission_commands(domain: &str) -> String {
    // IAM user names stop at 64 characters, and bootstrap.sh cuts the user's to fit.
    let user: String = format!("cwh3-console-{domain}").chars().take(64).collect();
    format!(
        r#"USER={user}
ACCOUNT=$(aws sts get-caller-identity --query Account --output text)
cat > alerts.json <<'JSON'
{policy}
JSON
sed -i "s/ACCOUNT_ID/$ACCOUNT/g" alerts.json
ARN="arn:aws:iam::$ACCOUNT:policy/$USER-alerts"
aws iam get-policy --policy-arn "$ARN" >/dev/null 2>&1 \
  || aws iam create-policy --policy-name "$USER-alerts" --policy-document file://alerts.json >/dev/null
aws iam attach-user-policy --user-name "$USER" --policy-arn "$ARN" && echo "Done: the Console can send alerts.""#,
        policy = POLICY.trim()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_sandbox_needs_other_addresses_verified() {
        let account = |production| Account {
            production,
            max_per_day: 200,
            sent_last_day: 0,
            sending_enabled: true,
            enforcement: "HEALTHY".to_owned(),
        };
        assert!(needs_own_verification(
            Some(&account(false)),
            "ada@example.net",
            "example.com"
        ));
        assert!(!needs_own_verification(
            Some(&account(false)),
            "ada@example.com",
            "example.com"
        ));
        assert!(!needs_own_verification(
            Some(&account(true)),
            "ada@example.net",
            "example.com"
        ));
    }

    #[test]
    fn the_commands_name_the_consoles_own_user() {
        let commands = permission_commands("console.example.com");
        assert!(commands.starts_with("USER=cwh3-console-console.example.com\n"));
        assert!(commands.contains("\"ses:FromAddress\": \"alerts@*\""));
    }
}
