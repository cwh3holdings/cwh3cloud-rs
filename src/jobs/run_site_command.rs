use laravel::crypt::Encrypted;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::process::Process;
use laravel::queue::{Queueable, job};

use crate::models::{Site, SiteCommand, SiteCommandStatus};
use crate::support::{site_commands, site_maintenance};

const SCRIPT: &str = "/opt/cwh3/bin/cwh3-site-command";

/// The most output kept from one command: its end, where errors usually are.
const MAX_OUTPUT_BYTES: usize = 65_536;

/// The exit code `timeout` gives when the server script stops a command after 10 minutes.
const TIMED_OUT: i32 = 124;

/// Runs a console command in a Site's live Deployment, as the Site's own Linux user, and records its output.
#[derive(Queueable)]
pub struct RunSiteCommand {
    pub command: SiteCommand,
}

impl RunSiteCommand {
    /// Records the command and queues it for the worker.
    pub async fn queue(site: &Site, arguments: Vec<String>) -> laravel::Result<SiteCommand> {
        let (shown, _) = site_commands::redacted(&arguments);
        let command = create!(SiteCommand {
            site_id: site.id,
            command: site_commands::line(&shown),
            arguments: Some(arguments),
            status: SiteCommandStatus::Queued,
        })
        .await?;
        RunSiteCommand {
            command: command.clone(),
        }
        .dispatch()
        .await?;

        Ok(command)
    }
}

#[job(timeout = 12.minutes())]
impl RunSiteCommand {
    async fn handle(self) -> laravel::Result<()> {
        // Reloaded, since the arguments are encrypted and never in the job's payload.
        let mut command = SiteCommand::find_or_fail(self.command.id).await?;
        if command.status != SiteCommandStatus::Queued {
            return Ok(());
        }
        let mut site = Site::find_or_fail(command.site_id).await?;
        let Some(arguments) = command.arguments.clone().map(Encrypted::into_inner) else {
            update!(command {
                status: SiteCommandStatus::Failed,
                output: Some("This command was queued before the Console was updated. Run it again.\n".to_owned()),
                finished_at: Some(laravel::now()),
            })
            .await?;
            return Ok(());
        };
        let (_, secrets) = site_commands::redacted(&arguments);
        update!(command {
            status: SiteCommandStatus::Running,
            started_at: laravel::now()
        })
        .await?;

        // The arguments go on stdin, each ending in NUL, so passwords stay out of sudo's log.
        let input: String = arguments.iter().map(|argument| format!("{argument}\0")).collect();
        let result = Process::new(["sudo", "-n", SCRIPT, &site.name, "-"])
            .input(input)
            .timeout(11.minutes())
            .run()
            .await;

        let (status, output, exit_code) = match result {
            Ok(result) => {
                let mut output = result.output().into_owned();
                output.push_str(&result.error_output());
                if result.exit_code() == Some(TIMED_OUT) {
                    output.push_str("\nStopped after 10 minutes.\n");
                }
                let status = if result.successful() {
                    SiteCommandStatus::Succeeded
                } else {
                    SiteCommandStatus::Failed
                };
                (status, output, result.exit_code())
            }
            Err(error) => (
                SiteCommandStatus::Failed,
                format!("The command didn't finish: {error}\n"),
                None,
            ),
        };

        update!(command {
            status: status,
            output: Some(tail(&site_commands::hide_secrets(&output, &secrets))),
            exit_code: exit_code,
            finished_at: Some(laravel::now()),
        })
        .await?;
        if site.is_php() && matches!(arguments.first().map(String::as_str), Some("down" | "up")) {
            site_maintenance::follow_server(&mut site).await?;
        }

        Ok(())
    }
}

/// The end of the output, at most `MAX_OUTPUT_BYTES`, cut at a character boundary.
fn tail(output: &str) -> String {
    if output.len() <= MAX_OUTPUT_BYTES {
        return output.to_owned();
    }

    let mut start = output.len() - MAX_OUTPUT_BYTES;
    while !output.is_char_boundary(start) {
        start += 1;
    }
    format!("(Only the end of the output is kept.)\n…{}", &output[start..])
}

#[cfg(test)]
mod tests {
    use super::{MAX_OUTPUT_BYTES, tail};

    #[test]
    fn keeps_the_end_of_long_output() {
        let output = format!("{}é{}", "a".repeat(10), "b".repeat(MAX_OUTPUT_BYTES));

        let kept = tail(&output);

        assert!(kept.ends_with(&"b".repeat(MAX_OUTPUT_BYTES)));
        assert!(kept.starts_with("(Only the end"));
        assert_eq!(tail("short"), "short");
    }
}
