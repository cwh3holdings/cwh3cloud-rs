use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::process::Process;

use crate::models::Site;
use crate::support::background;

const SCRIPT: &str = "/opt/cwh3/bin/cwh3-site-schedule";
const COMMAND_SCRIPT: &str = "/opt/cwh3/bin/cwh3-site-command";

/// Whether the Site's scheduler is on, its last run, the tasks the live Release schedules, and what
/// the runs of the last 24 hours printed.
pub async fn show(site: Site) -> laravel::Result<Page> {
    if site.is_console() {
        return Err(laravel::abort(404));
    }

    Ok(inertia::render(
        "sites/Scheduler",
        props! {
            scheduler => background::schedule(&site).await?,
            tasks => tasks(&site).await?,
            recent => recent(&site).await?,
            site,
        },
    ))
}

#[laravel::input]
#[validate(authenticated)]
pub struct SwitchScheduler {
    #[validate(required, regex(r"\A(on|off)\z"))]
    action: String,
}

/// Turns the Site's scheduler on or off.
pub async fn update(site: Site, session: Session, Valid(form): Valid<SwitchScheduler>) -> laravel::Result<Redirect> {
    if site.is_console() {
        return Err(laravel::abort(404));
    }

    let result = Process::new(["sudo", "-n", SCRIPT, &site.name, &form.action])
        .timeout(1.minutes())
        .run()
        .await?;
    session.flash(
        "status",
        super::script_message(&result, "The Shared Server couldn't switch the scheduler."),
    );

    Ok(redirect!(show, &site))
}

/// What `schedule:list` printed for the live Release.
#[derive(serde::Serialize)]
struct Tasks {
    output: String,
    /// Whether it failed, so the output says why.
    failed: bool,
}

/// The tasks the live Release schedules, or `None` before the Site's first Deployment.
async fn tasks(site: &Site) -> laravel::Result<Option<Tasks>> {
    if site.live_release.is_none() {
        return Ok(None);
    }
    let result = Process::new(["sudo", "-n", COMMAND_SCRIPT, &site.name, "schedule:list"])
        .timeout(1.minutes())
        .run()
        .await?;

    let mut output = result.output().into_owned();
    if result.failed() {
        output.push_str(&result.error_output());
    }

    Ok(Some(Tasks {
        output: output.trim_matches(['\n', '\r']).trim_end().to_owned(),
        failed: result.failed(),
    }))
}

/// What the scheduler printed in the last 24 hours, without the minutes when nothing was due, or
/// `None` when the Shared Server couldn't say.
async fn recent(site: &Site) -> laravel::Result<Option<String>> {
    let result = Process::new(["sudo", "-n", SCRIPT, &site.name, "output"])
        .timeout(30.seconds())
        .run()
        .await?;

    Ok(result.successful().then(|| result.output().trim_end().to_owned()))
}
