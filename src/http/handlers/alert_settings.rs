use laravel::inertia::{self, Page, props};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::validation::invalid;

use super::cdn::is_domain;
use crate::models::{AlertSettings, Site, User};
use crate::support::alerts::{self, Limits, Sender, SenderState};
use crate::support::aws::{Aws, Refusal};
use crate::support::site_email::{Account, SiteEmail};

#[laravel::input]
#[validate(authenticated)]
pub struct UpdateAlerts {
    #[transform(lowercase)]
    #[validate(required, email, max_length(255))]
    email: String,
    /// Alerts come from `alerts@` this domain.
    #[validate(required, max_length(253))]
    from_domain: String,
    #[validate(max_length(2000))]
    outside_check_url: Option<String>,
}

pub async fn show(user: Authenticated<User>) -> laravel::Result<Page> {
    let settings = AlertSettings::current().await?;
    let state = alerts::state().await;
    Ok(inertia::render(
        "alerts/Settings",
        props! {
            is_on => settings.is_some(),
            email => settings.as_ref().map_or_else(|| user.email.clone(), |settings| settings.email.clone()),
            outside_check_url => settings.as_ref().and_then(|settings| settings.outside_check_url.clone()),
            tested_at => settings.as_ref().and_then(|settings| settings.tested_at),
            from_domain => alerts::from_address().await?.and_then(|address| address.split_once('@').map(|(_, domain)| domain.to_owned())),
            verified_domains => alerts::verified_domains().await?,
            sender => alerts::sender_state().await?,
            send_error => state.send_error,
            checked_at => state.checked_at,
            limits => Limits::current(),
        },
    ))
}

fn sending_domain(settings: &AlertSettings) -> Option<&str> {
    settings.from_address.split_once('@').map(|(_, domain)| domain)
}

/// Saves where alerts go and which domain they come from. Alerts are turned on only once Amazon SES has
/// verified that domain, so that they are never on without reaching anyone. Until then this only
/// starts verifying it.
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
    let from_domain = form.from_domain.trim().trim_end_matches('.').to_lowercase();
    if !is_domain(&from_domain) {
        invalid!(from_domain => "Enter a domain, such as example.com.");
    }
    let Some(mut console) = Site::first_where(Site::name.eq(Site::CONSOLE)).await? else {
        invalid!(from_domain => "The Console isn't listed as a Site yet, so its email can't be set up.");
    };
    let Some(aws) = Aws::from_config() else {
        invalid!(from_domain => "The Console has no AWS key, so it can't send email.");
    };
    if !console.can_use_email() || console.is_setting_up_email() {
        invalid!(from_domain => "The Console's email is still being set up. Try again in a minute.");
    }
    let is_verified = match SiteEmail::new(aws).identity(&from_domain).await {
        Ok(identity) => identity.is_some_and(|identity| identity.verified),
        Err(refusal) => {
            invalid!(from_domain => format!("Amazon SES couldn't say whether {from_domain} can send email. {refusal}"));
        }
    };
    let state = alerts::sender_state().await?;
    let is_set_up_with_it = console.email_domains.0.first() == Some(&from_domain)
        && !matches!(state, SenderState::NotSetUp | SenderState::SetupFailed);
    let current = AlertSettings::current().await?;
    if !is_verified {
        if is_set_up_with_it {
            invalid!(from_domain => format!("Amazon SES hasn't verified {from_domain} yet, so alerts can't come from it."));
        }
        if current.is_some() && state == SenderState::Ready {
            invalid!(from_domain => format!(
                "Amazon SES hasn't verified {from_domain} yet, so your alerts would stop. To switch to it anyway, turn off emails first."
            ));
        }
        alerts::send_from(&mut console, &from_domain).await?;
        session.flash(
            "status",
            format!("Amazon SES has to verify {from_domain} first. This page shows when it has, and then alerts can be turned on."),
        );
        return Ok(redirect!(show));
    }
    if !is_set_up_with_it {
        alerts::send_from(&mut console, &from_domain).await?;
    }
    let from_address = alerts::address_at(&from_domain);

    let settings = match current {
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
            })
            .await?
        }
    };

    let status = match verify_recipient(&settings).await {
        Ok(None) => "Alerts saved. Send a test to check that they reach you.".to_owned(),
        Ok(Some(note)) => format!("Alerts saved. {note}"),
        Err(refusal) => format!("Alerts saved, but email can't be sent yet. {refusal}"),
    };
    session.flash("status", status);

    Ok(redirect!(show))
}

/// Adds the address alerts go to to SES while its sandbox needs that, and says what's left to do.
async fn verify_recipient(settings: &AlertSettings) -> Result<Option<String>, Refusal> {
    let Some(aws) = Aws::from_config() else {
        return Ok(None);
    };
    let ses = SiteEmail::new(aws);
    let domain = sending_domain(settings).unwrap_or_default();
    let account = ses.account().await;
    if !needs_own_verification(account.as_ref(), &settings.email, domain) {
        return Ok(None);
    }
    ses.verify_address(&settings.email).await?;

    Ok(Some(format!(
        "Amazon SES is still in its sandbox, so AWS has to know {} is yours: open the email it sent there and click its link, unless you did before.",
        settings.email
    )))
}

/// In the sandbox SES writes only to addresses it has verified, or at a domain it has.
fn needs_own_verification(account: Option<&Account>, email: &str, sending_domain: &str) -> bool {
    account.is_some_and(|account| !account.production)
        && email.split_once('@').is_none_or(|(_, domain)| domain != sending_domain)
}

/// Turns alert emails off. The checks still run, and what they find shows on the Alerts page.
pub async fn destroy(_user: Authenticated<User>, session: Session) -> laravel::Result<Redirect> {
    AlertSettings::query().delete().await?;
    session.flash(
        "status",
        "Alert emails are off. The Alerts page still shows them.".to_owned(),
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
        "This is a test from the CWH3 Cloud Console. Alerts about the server and its Sites will reach you here.\n\nChange where they go: {url}/alerts/settings\n"
    );
    let sender = Sender::current().await?;
    let from_address = alerts::from_address()
        .await?
        .unwrap_or_else(|| settings.from_address.clone());
    let result = alerts::send(
        sender.as_ref(),
        &from_address,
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
            })
            .await?;
            format!(
                "Amazon SES accepted a test email to {}. Check that it arrives.",
                settings.email
            )
        }
        // A key made moments ago isn't known everywhere in AWS yet.
        Err(refusal) if refusal.code.as_deref() == Some("UnrecognizedClientException") => {
            "The test wasn't sent. AWS can take a minute to accept a new key, so try again shortly.".to_owned()
        }
        Err(refusal) => format!("The test wasn't sent. {refusal}"),
    };
    session.flash("status", status);

    Ok(redirect!(show))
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
}
