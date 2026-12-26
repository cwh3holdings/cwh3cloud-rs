use laravel::db::Json;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::process::Process;
use laravel::queue::{Attempt, Queueable, job};
use laravel::time::Timestamp;

use crate::models::{ItemStatus, RemovalAction, SetupStatus, Site, SiteRemoval};
use crate::support::site_removal::{self, AwsRemoval, SCRIPT};

/// How soon to look again at something AWS needs time for.
const AWS_WAIT_SECONDS: i64 = 30;
/// How long AWS may take before the item counts as failed.
const AWS_WAIT_MINUTES: i64 = 60;

/// Does one step of taking a Site offline or removing it, with `cwh3-site-remove` on the Shared
/// Server and, for what was chosen, in AWS. Removing goes through the items one by one. One that
/// fails on the server stops the ones after it there; one that fails in AWS doesn't, but the
/// Console keeps its record of the Site until all are done. Every item is safe to repeat, so
/// trying again goes on from there. While AWS needs time, the job makes room for others and
/// looks again later.
#[derive(Queueable)]
pub struct RemoveSite {
    pub removal: SiteRemoval,
}

impl RemoveSite {
    /// Records what to do next with the Site and queues it for the worker.
    pub async fn queue(site: &mut Site, action: RemovalAction) -> laravel::Result<SiteRemoval> {
        Self::queue_with(site, action, &[]).await
    }

    /// Queues removing the Site, along with the chosen [`SiteRemoval::AWS_ITEMS`].
    pub async fn queue_removal(site: &mut Site, chosen: &[&str]) -> laravel::Result<SiteRemoval> {
        Self::queue_with(site, RemovalAction::Remove, chosen).await
    }

    async fn queue_with(site: &mut Site, action: RemovalAction, chosen: &[&str]) -> laravel::Result<SiteRemoval> {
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
                    items: Json(SiteRemoval::items_with(chosen)),
                    leftovers: Json(
                        site_removal::leftovers(site)
                            .into_iter()
                            .filter(|leftover| !chosen.contains(&leftover.key.as_str()))
                            .collect()
                    ),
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
        let mut items = removal.items.0.clone();
        for item in items.iter_mut().filter(|item| item.status == ItemStatus::Failed) {
            item.status = ItemStatus::Waiting;
            item.waiting_since = None;
        }
        update!(removal { items: Json(items) }).await?;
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

#[job(retry_for = 4.hours(), max_errors = 1, timeout = 40.minutes())]
impl RemoveSite {
    async fn handle(self, attempt: &Attempt) -> laravel::Result<()> {
        let mut removal = SiteRemoval::find_or_fail(self.removal.id).await?;
        if removal.status != SetupStatus::Queued {
            return Ok(());
        }
        update!(removal {
            status: SetupStatus::Running
        })
        .await?;

        let status = match removal.action {
            RemovalAction::Remove => match remove(&mut removal).await? {
                Some(status) => status,
                None => {
                    // Still queued, so the next run goes on with it.
                    attempt.release(AWS_WAIT_SECONDS.seconds());
                    SetupStatus::Queued
                }
            },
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

/// Removes the items that are still there, and says how it ended: `None` while AWS needs time.
async fn remove(removal: &mut SiteRemoval) -> laravel::Result<Option<SetupStatus>> {
    let mut has_failed = false;
    let mut server_failed = false;
    let mut waits = false;
    for index in 0..removal.items.0.len() {
        let item = removal.items.0[index].clone();
        match item.status {
            ItemStatus::Removed | ItemStatus::Kept => continue,
            // Earlier in this same removal, while AWS needed time for another item.
            ItemStatus::Failed => {
                has_failed = true;
                server_failed |= !item.is_in_aws();
                continue;
            }
            ItemStatus::Waiting | ItemStatus::Removing => {}
        }

        if item.is_in_aws() {
            match remove_from_aws(removal, index).await? {
                ItemStatus::Failed => has_failed = true,
                ItemStatus::Removing => waits = true,
                _ => {}
            }
            continue;
        }
        if server_failed {
            continue;
        }
        if item.key == "console" {
            // The Site's row says what it has in AWS, so it stays until all of that is dealt with.
            if has_failed || waits {
                continue;
            }
            // The Site's Deployments, commands and agent tokens go with its row.
            if let Some(site) = Site::first_where(Site::name.eq(removal.site_name.as_str())).await? {
                site.delete().await?;
            }
            set_item(removal, index, ItemStatus::Removed, None).await?;
            continue;
        }

        set_item(removal, index, ItemStatus::Removing, None).await?;
        let result = run(removal, &["remove", &item.key]).await?;
        if item.key == "files"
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
                has_failed = true;
                server_failed = true;
            }
        }
    }
    if waits {
        return Ok(None);
    }
    if has_failed {
        return Ok(Some(SetupStatus::Failed));
    }
    update!(removal {
        removed_at: Some(laravel::now())
    })
    .await?;

    Ok(Some(SetupStatus::Succeeded))
}

/// Removes one item in AWS, and returns its status: still `Removing` while AWS needs time.
async fn remove_from_aws(removal: &mut SiteRemoval, index: usize) -> laravel::Result<ItemStatus> {
    let item = removal.items.0[index].clone();
    set_item(removal, index, ItemStatus::Removing, item.detail).await?;
    let site = Site::query()
        .filter(Site::name.eq(removal.site_name.as_str()))
        .first_or_fail()
        .await?;

    let (status, detail) = match site_removal::remove_from_aws(&site, &item.key).await {
        AwsRemoval::Removed { note, domains_left } => {
            if !domains_left.is_empty() {
                leave(removal, &site, &item.key, Some(domains_left)).await?;
            }
            (ItemStatus::Removed, note)
        }
        AwsRemoval::Failed(reason) => (ItemStatus::Failed, Some(reason)),
        AwsRemoval::Waits(reason) => {
            let now = Timestamp::now();
            let since = item.waiting_since.unwrap_or(now);
            if now.as_second() - since.as_second() > AWS_WAIT_MINUTES * 60 {
                let reason = format!("AWS hasn't finished after {AWS_WAIT_MINUTES} minutes. {reason}");
                (ItemStatus::Failed, Some(reason))
            } else {
                let mut items = removal.items.0.clone();
                items[index].waiting_since = Some(since);
                update!(removal { items: Json(items) }).await?;
                (ItemStatus::Removing, Some(reason))
            }
        }
    };
    set_item(removal, index, status, detail).await?;

    Ok(status)
}

/// Lists something in AWS among what the removed Site leaves behind, under these names if given.
pub async fn leave(
    removal: &mut SiteRemoval,
    site: &Site,
    key: &str,
    names: Option<Vec<String>>,
) -> laravel::Result<()> {
    let mut leftovers = removal.leftovers.0.clone();
    leftovers.retain(|leftover| leftover.key != key);
    if let Some(mut leftover) = site_removal::leftovers(site)
        .into_iter()
        .find(|leftover| leftover.key == key)
    {
        if let Some(names) = names {
            leftover.names = names;
        }
        leftovers.insert(0, leftover);
    }
    update!(removal {
        leftovers: Json(leftovers)
    })
    .await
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
