use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::process::Process;
use laravel::validation::invalid;

use crate::jobs::RunSiteCommand;
use crate::models::{Site, SiteCommand};
use crate::support::site_commands;

const SCRIPT: &str = "/opt/cwh3/bin/cwh3-site-command";

#[laravel::query]
pub struct ShowCommands {
    /// Set by "Show the available commands", which runs the Site's `list`.
    list: Option<bool>,
    /// A command whose options were asked for, which runs the Site's `help COMMAND`.
    help: Option<String>,
}

/// The command box, the commands run before, and, when asked for, the commands the Site has and
/// one command's arguments and options.
pub async fn show(site: Site, Query(query): Query<ShowCommands>) -> laravel::Result<Page> {
    if site.is_console() {
        return Err(laravel::abort(404));
    }

    let history = SiteCommand::query()
        .filter(SiteCommand::site_id.eq(site.id))
        .order_by(SiteCommand::id.desc())
        .limit(20)
        .get()
        .await?;
    let is_busy = history.iter().any(|command| !command.is_finished());
    let listed = query.list.unwrap_or(false);
    let listing_site = site.clone();
    let help_site = site.clone();

    Ok(inertia::render(
        "sites/Commands",
        props! {
            site,
            history,
            is_busy,
            listed,
            // Lazy, so refreshing the History while a command runs doesn't run `list` again.
            available => inertia::lazy(async move || {
                if listed { available(&listing_site).await } else { Ok(None) }
            }),
            command_help => inertia::optional(async move || match query.help {
                Some(name) => command_help(&help_site, name).await,
                None => Ok(None),
            }),
        },
    ))
}

#[laravel::input]
#[validate(authenticated)]
pub struct RunCommand {
    #[validate(required, max_length(2000))]
    command: String,
}

/// Queues the typed command to run as the Site's own Linux user.
pub async fn store(site: Site, Valid(form): Valid<RunCommand>) -> laravel::Result<Redirect> {
    if site.is_console() {
        return Err(laravel::abort(404));
    }

    let arguments = match site_commands::checked_arguments(form.command.trim()) {
        Ok(arguments) => arguments,
        Err(error) => invalid!(command => error.to_string()),
    };
    RunSiteCommand::queue(&site, arguments).await?;

    Ok(redirect!(show, &site))
}

#[derive(serde::Serialize)]
struct NamedHelp {
    name: String,
    help: Option<site_commands::CommandHelp>,
}

/// What the Site's `help` says about one command, with `help: None` when it couldn't be read.
async fn command_help(site: &Site, name: String) -> laravel::Result<Option<NamedHelp>> {
    if !site_commands::is_command_name(&name) {
        return Ok(None);
    }

    let result = Process::new(["sudo", "-n", SCRIPT, &site.name, "help", &name])
        .timeout(1.minutes())
        .run()
        .await?;
    let help = if result.failed() {
        None
    } else {
        site_commands::command_help(&result.output())
    };

    Ok(Some(NamedHelp { name, help }))
}

/// The commands the Site's live Deployment has, or `None` when they couldn't be listed.
async fn available(site: &Site) -> laravel::Result<Option<Vec<site_commands::CommandGroup>>> {
    let result = Process::new(["sudo", "-n", SCRIPT, &site.name, "list"])
        .timeout(1.minutes())
        .run()
        .await?;
    if result.failed() {
        return Ok(None);
    }

    let groups = site_commands::available(&result.output());
    Ok((!groups.is_empty()).then_some(groups))
}
