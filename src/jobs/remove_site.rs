use laravel::db::Json;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::process::Process;
use laravel::queue::{Queueable, job};

use crate::models::{ItemStatus, RemovalAction, SetupStatus, Site, SiteRemoval};
use crate::support::site_removal::{self, SCRIPT};

/// Does one step of taking a Site offline or removing it, with `cwh3-site-remove` on the Shared
/// Server. Removing goes through the items one by one and stops at one that fails; every item is
/// safe to repeat, so trying again goes on from there.
#[derive(Queueable)]
pub struct RemoveSite {
    pub removal: SiteRemoval,
}

impl RemoveSite {
    /// Records what to do next with the Site and queues it for the worker.
    pub async fn queue(site: &mut Site, action: RemovalAction) -> laravel::Result<SiteRemoval> {
        let mut removal = match SiteRemoval::current(&site.name).await? {
            Some(removal) => removal,
            None => {
                create!(SiteRemoval {
                    site_name: site.name.clone(),
                    action: action,
                    status: SetupStatus::Queued,
                    items: Json(SiteRemoval::new_items()),
                    leftovers: Json(Vec::new()),
                })
                .await?
            }
        };
        match action {
            // From this moment pushes don't deploy the Site and its alerts are paused.
            RemovalAction::TakeOffline => {
                update!(removal {
                    output: String::new(),
                    backup: None
                })
                .await?;
                update!(site {
                    offline_at: Some(laravel::now())
                })
                .await?;
            }
            RemovalAction::Remove => {
                update!(removal {
                    removing_at: Some(laravel::now()),
                    leftovers: Json(site_removal::leftovers(site)),
                })
                .await?;
            }
            _ => {}
        }
        Self::start(&mut removal, action).await?;

        Ok(removal)
    }

    /// Goes on with a removal in which an item failed. The Site's row may be gone already.
    pub async fn retry(removal: &mut SiteRemoval) -> laravel::Result<()> {
        Self::start(removal, RemovalAction::Remove).await
    }

    async fn start(removal: &mut SiteRemoval, action: RemovalAction) -> laravel::Result<()> {
        update!(removal {
            action: action,
            status: SetupStatus::Queued,
        })
        .await?;
        RemoveSite {
            removal: removal.clone(),
        }
        .dispatch()
        .await?;

        Ok(())
    }
}

#[job(timeout = 40.minutes())]
impl RemoveSite {
    async fn handle(self) -> laravel::Result<()> {
        let mut removal = SiteRemoval::find_or_fail(self.removal.id).await?;
        if removal.status != SetupStatus::Queued {
            return Ok(());
        }
        update!(removal {
            status: SetupStatus::Running
        })
        .await?;

        let status = match removal.action {
            RemovalAction::Remove => remove(&mut removal).await?,
            action => {
                let command = match action {
                    RemovalAction::TakeOffline => "offline",
                    RemovalAction::PutOnline => "online",
                    RemovalAction::Backup => "backup",
                    _ => "no-backup",
                };
                let result = run(&removal, &[command]).await?;
                log(&mut removal, result.as_ref().unwrap_or_else(|reason| reason)).await?;
                follow_server(&mut removal).await?;
                outcome(result.is_ok())
            }
        };

        update!(removal { status: status }).await
    }

    async fn failed(self, error: &laravel::Error) -> laravel::Result<()> {
        let mut removal = SiteRemoval::find_or_fail(self.removal.id).await?;
        if !removal.is_busy() {
            return Ok(());
        }
        let mut items = removal.items.0.clone();
        for item in items.iter_mut().filter(|item| item.status == ItemStatus::Removing) {
            item.status = ItemStatus::Failed;
        }
        log(&mut removal, &format!("This stopped: {error}")).await?;
        update!(removal {
            items: Json(items),
            status: SetupStatus::Failed,
        })
        .await
    }
}

fn outcome(worked: bool) -> SetupStatus {
    if worked {
        SetupStatus::Succeeded
    } else {
        SetupStatus::Failed
    }
}

/// Runs the script for the Site. `Err` holds what it said when it failed.
async fn run(removal: &SiteRemoval, arguments: &[&str]) -> laravel::Result<Result<String, String>> {
    let mut command = vec!["sudo", "-n", SCRIPT, &removal.site_name];
    command.extend(arguments);
    let result = Process::new(command).timeout(30.minutes()).run().await?;
    let said = format!("{}{}", result.output(), result.error_output())
        .trim()
        .to_owned();
    if result.failed() {
        tracing::error!(site = %removal.site_name, ?arguments, "cwh3-site-remove failed");
        return Ok(Err(if said.is_empty() {
            "The Shared Server couldn't do this.".to_owned()
        } else {
            said
        }));
    }

    Ok(Ok(said))
}

/// Records whether the Site is offline and has its final backup, as the server has it, since a
/// step that failed may have done part of its work.
async fn follow_server(removal: &mut SiteRemoval) -> laravel::Result<()> {
    let Some(server) = site_removal::server_state(&removal.site_name).await? else {
        return Ok(());
    };
    update!(removal {
        backup: server.backup,
        backup_in_s3: server.backups_in_s3,
    })
    .await?;
    if let Some(mut site) = Site::first_where(Site::name.eq(removal.site_name.as_str())).await?
        && site.is_offline() != server.offline
    {
        update!(site {
            offline_at: server.offline.then(laravel::now)
        })
        .await?;
    }

    Ok(())
}

/// Removes the items that are still there, and says how it ended.
async fn remove(removal: &mut SiteRemoval) -> laravel::Result<SetupStatus> {
    for index in 0..removal.items.0.len() {
        if removal.items.0[index].status == ItemStatus::Removed {
            continue;
        }
        set_item(removal, index, ItemStatus::Removing, None).await?;

        let key = removal.items.0[index].key.clone();
        if key == "console" {
            // The Site's Deployments, commands and agent tokens go with its row.
            if let Some(site) = Site::first_where(Site::name.eq(removal.site_name.as_str())).await? {
                site.delete().await?;
            }
            set_item(removal, index, ItemStatus::Removed, None).await?;
            continue;
        }

        let result = run(removal, &["remove", &key]).await?;
        if key == "files"
            && let Some(server) = site_removal::server_state(&removal.site_name).await?
        {
            update!(removal {
                kept_folder: server.kept_folder
            })
            .await?;
        }
        match result {
            Ok(said) => set_item(removal, index, ItemStatus::Removed, Some(said)).await?,
            Err(reason) => {
                set_item(removal, index, ItemStatus::Failed, Some(reason)).await?;
                return Ok(SetupStatus::Failed);
            }
        }
    }
    update!(removal {
        removed_at: Some(laravel::now())
    })
    .await?;

    Ok(SetupStatus::Succeeded)
}

async fn set_item(
    removal: &mut SiteRemoval,
    index: usize,
    status: ItemStatus,
    detail: Option<String>,
) -> laravel::Result<()> {
    let mut items = removal.items.0.clone();
    items[index].status = status;
    items[index].detail = detail;
    update!(removal { items: Json(items) }).await
}

async fn log(removal: &mut SiteRemoval, line: &str) -> laravel::Result<()> {
    let output = format!("{}\n{line}", removal.output).trim().to_owned();
    update!(removal { output: output }).await
}
