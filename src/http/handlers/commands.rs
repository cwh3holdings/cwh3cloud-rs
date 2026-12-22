use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::process::Process;
use laravel::validation::invalid;

use crate::jobs::RunSiteCommand;
use crate::models::{Site, SiteCommand};
use crate::support::{artisan, site_commands};

const SCRIPT: &str = "/opt/cwh3/bin/cwh3-site-command";

#[laravel::query]
pub struct ShowCommands {
    /// Set by "Show the available commands", which runs the Site's `list`.
    list: Option<bool>,
    /// A command whose options were asked for, which runs the Site's `help COMMAND`.
    help: Option<String>,
}

/// The command box, the commands run before, and, when asked for, the commands the Site has and
/// one command's arguments and options. A PHP Site's commands are artisan's.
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

    let arguments = match site_commands::checked_arguments(form.command.trim(), site.kind) {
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
    if !site_commands::is_command_name_for(&name, site.kind) {
        return Ok(None);
    }

    let mut arguments = vec!["help", &name];
    if site.is_php() {
        arguments.push("--format=json");
    }
    let help = output_of(site, &arguments).await?.and_then(|output| {
        if site.is_php() {
            artisan::command_help(&output)
        } else {
            site_commands::command_help(&output)
        }
    });

    Ok(Some(NamedHelp { name, help }))
}

/// The commands the Site's live Deployment has, or `None` when they couldn't be listed.
async fn available(site: &Site) -> laravel::Result<Option<Vec<site_commands::CommandGroup>>> {
    let groups = if site.is_php() {
        let Some(list) = output_of(site, &["list", "--format=json"]).await? else {
            return Ok(None);
        };
        let own = output_of(site, &["--app-commands"]).await?.unwrap_or_default();
        artisan::available(&list, &artisan::own_commands(&own))
    } else {
        let Some(list) = output_of(site, &["list"]).await? else {
            return Ok(None);
        };
        site_commands::available(&list)
    };

    Ok((!groups.is_empty()).then_some(groups))
}

/// What one of the Site's commands that only reads printed, or `None` when it failed.
async fn output_of(site: &Site, arguments: &[&str]) -> laravel::Result<Option<String>> {
    let mut command = vec!["sudo", "-n", SCRIPT, &site.name];
    command.extend_from_slice(arguments);
    let result = Process::new(command).timeout(1.minutes()).run().await?;

    Ok(result.successful().then(|| result.output().into_owned()))
}
