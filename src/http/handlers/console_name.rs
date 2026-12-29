use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::support::aws::Aws;
use crate::support::{console_name, shared_server, site_removal};

#[laravel::input]
#[validate(authenticated)]
pub struct UpdateConsoleName {
    #[transform(lowercase)]
    #[validate(
        required,
        max_length(32),
        regex(r"\A[a-z0-9]+(-[a-z0-9]+)*\z").message("Use lowercase letters, digits and single dashes, like main-cloud.")
    )]
    name: String,
}

/// The name this Console marks its things in AWS with, and the paste AWS needs after it changes.
pub async fn show() -> laravel::Result<Page> {
    let name = console_name::chosen();
    let arriving = console_name::arriving().await;
    // Before there is a name nothing has changed, so there is nothing to paste.
    let aws = if name.is_some() && arriving.is_none() {
        site_removal::aws_access().await
    } else {
        None
    };

    Ok(inertia::render(
        "server/ConsoleName",
        props! {
            console_name => name,
            arriving,
            domain => shared_server::console_domain(),
            suggestion => shared_server::console_domain().map(|domain| suggestion(&domain)),
            has_aws_key => Aws::from_config().is_some(),
            aws,
        },
    ))
}

#[derive(serde::Serialize)]
pub struct Restarting {
    restarting: bool,
}

/// Whether the Console still has to restart with its new name, which the page asks until it has.
pub async fn restarting() -> laravel::http::Json<Restarting> {
    laravel::http::Json(Restarting {
        restarting: console_name::arriving().await.is_some(),
    })
}

/// Renames the Console, unless another Console in the AWS account has the name. Its route asks for
/// the password again, because this rewrites the Console's `.env`.
pub async fn update(session: Session, Valid(form): Valid<UpdateConsoleName>) -> laravel::Result<Redirect> {
    if console_name::chosen().as_deref() == Some(form.name.as_str()) {
        invalid!(name => format!("The Console is already called {}.", form.name));
    }

    let renamed = match console_name::rename(&form.name).await? {
        Ok(renamed) => renamed,
        Err(problem) => invalid!(name => problem),
    };
    let mut status = format!(
        "The Console is called {} now, and restarts in a few seconds.",
        form.name
    );
    if renamed.labeled > 0 {
        let things = if renamed.labeled == 1 { "thing" } else { "things" };
        status.push_str(&format!(" Moved the label of {} {things} in AWS.", renamed.labeled));
    }
    if let Some(note) = renamed.note {
        status.push_str(&format!(" {note}"));
    }
    session.flash("status", status);

    Ok(redirect!(show))
}

/// A name to start from: the domain, with dashes for its dots.
fn suggestion(domain: &str) -> String {
    let name: String = domain
        .replace('.', "-")
        .chars()
        .take(console_name::MAX_LENGTH)
        .collect();
    name.trim_end_matches('-').to_owned()
}

#[cfg(test)]
mod tests {
    use super::suggestion;

    #[test]
    fn suggests_a_name_from_the_domain() {
        assert_eq!(suggestion("console.example.com"), "console-example-com");
        assert_eq!(
            suggestion("a-rather-long-console-domain-na.example.com"),
            "a-rather-long-console-domain-na"
        );
    }
}
