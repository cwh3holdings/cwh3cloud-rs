use laravel::console::{Console, command};
use laravel::model::{create, update};

use crate::models::{Site, console_release_commit, running_console_release};
use crate::support::console_update;

/// List the Console as a Site, so it is deployed and reverted like the others. bootstrap.sh runs
/// this from the Release it just installed.
#[command("sites:register-console")]
pub async fn register_console(
    /// The Console's domain.
    domain: String,
    /// The local port the Console listens on.
    port: i32,
    /// The GitHub repository its Builds come from, as `owner/name`.
    repository: String,
    console: &mut Console,
) -> laravel::Result<u8> {
    let release = running_console_release();
    let commit = release.as_deref().and_then(console_release_commit);

    match Site::first_where(Site::name.eq(Site::CONSOLE)).await? {
        Some(mut site) => {
            if release.is_some() && site.live_release != release {
                update!(site {
                    live_release: release,
                    live_commit: commit,
                    deployed_at: Some(laravel::now()),
                })
                .await?;
                console_update::forget().await;
            }
            update!(site {
                domain: &domain,
                port: port,
                repository: &repository,
            })
            .await?;
        }
        None => {
            create!(Site {
                name: Site::CONSOLE,
                repository: &repository,
                domain: &domain,
                port: port,
                deployed_at: release.as_ref().map(|_| laravel::now()),
                live_release: release,
                live_commit: commit,
            })
            .await?;
        }
    }

    console.success(format!("The Console is listed as a Site at {domain}."));

    Ok(0)
}
