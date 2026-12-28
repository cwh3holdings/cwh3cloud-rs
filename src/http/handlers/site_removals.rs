use laravel::hash::Password;
use laravel::inertia::{self, Page, props};
use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::invalid;

use laravel::db::Json;
use serde::Deserialize;

use crate::jobs::RemoveSite;
use crate::jobs::remove_site;
use crate::models::{
    ItemStatus, RemovalAction, SetupStatus, Site, SiteCommand, SiteCommandStatus, SiteMove, SiteRemoval,
};
use crate::support::site_aws::RemoveAccess;
use crate::support::site_removal;

/// The Remove Site page: what the Site has, then taking it offline, its final backup, and removing
/// it. Once removing has started, the removal's own page takes over.
pub async fn show(site: Site) -> laravel::Result<Response> {
    if site.is_console() {
        return Err(laravel::abort(404));
    }
    let removal = SiteRemoval::current(&site.name).await?;
    let is_busy = removal.as_ref().is_some_and(SiteRemoval::is_busy);
    if let Some(removal) = &removal
        && removal.removing_at.is_some()
    {
        return Ok(redirect!(progress, removal).into_response());
    }

    // Not while a step runs, when the page asks for its progress every other second.
    let aws = if is_busy {
        None
    } else {
        site_removal::aws_access().await
    };
    let aws_checks = match &aws {
        Some(access) => Some(site_removal::checks(&site, *access == RemoveAccess::Ready).await),
        None => None,
    };

    Ok(inertia::render(
        "sites/Remove",
        props! {
            aws,
            aws_checks,
            aws_items => SiteRemoval::AWS_ITEMS.map(|(key, _)| key),
            is_backed_up => site.is_offline() && removal.as_ref().is_some_and(SiteRemoval::is_backed_up),
            is_busy,
            items => SiteRemoval::ITEMS.map(|(_, label)| label),
            leftovers => site_removal::leftovers(&site),
            removal,
            server => site_removal::server_state(&site.name).await?,
            site,
        },
    )
    .into_response())
}

pub async fn take_offline(site: Site, session: Session) -> laravel::Result<Redirect> {
    if !site.is_console() && site.is_offline() {
        return Ok(redirect!(show, &site));
    }
    if let Some(problem) = still_working(&site).await? {
        session.flash("status", problem.to_owned());
        return Ok(redirect!(show, &site));
    }

    step(site, session, RemovalAction::TakeOffline).await
}

pub async fn put_online(site: Site, session: Session) -> laravel::Result<Redirect> {
    offline_step(site, session, RemovalAction::PutOnline).await
}

pub async fn back_up(site: Site, session: Session) -> laravel::Result<Redirect> {
    offline_step(site, session, RemovalAction::Backup).await
}

pub async fn skip_backup(site: Site, session: Session) -> laravel::Result<Redirect> {
    offline_step(site, session, RemovalAction::SkipBackup).await
}

#[laravel::input]
#[validate(authenticated)]
pub struct ConfirmRemoval {
    #[validate(required)]
    name: String,
    #[validate(required, current_password)]
    password: Password,
    /// What to remove in AWS as well (`SiteRemoval::AWS_ITEMS`).
    #[serde(default)]
    dns: bool,
    #[serde(default)]
    cdn: bool,
    #[serde(default)]
    user: bool,
}

/// Removes the Site from the Shared Server for good, and what was chosen in AWS.
pub async fn destroy(mut site: Site, Valid(form): Valid<ConfirmRemoval>) -> laravel::Result<Redirect> {
    if site.is_console() {
        return Err(laravel::abort(404));
    }
    if form.name.trim() != site.name {
        invalid!(name => format!("Type {} to remove it.", site.name));
    }
    let removal = SiteRemoval::current(&site.name).await?;
    let is_ready = site.is_offline()
        && removal
            .as_ref()
            .is_some_and(|removal| removal.is_backed_up() && !removal.is_busy() && removal.removing_at.is_none());
    if !is_ready {
        invalid!(name => "Take the Site offline and take its final backup first.");
    }
    let leftovers = site_removal::leftovers(&site);
    let chosen: Vec<&str> = [("dns", form.dns), ("cdn", form.cdn), ("user", form.user)]
        .into_iter()
        .filter(|(key, is_chosen)| *is_chosen && leftovers.iter().any(|leftover| leftover.key == *key))
        .map(|(key, _)| key)
        .collect();
    if !chosen.is_empty() && site_removal::aws_access().await != Some(RemoveAccess::Ready) {
        invalid!(name => "The Console may not remove things in AWS yet. Untick them, or give it the permission first.");
    }
    let removal = RemoveSite::queue_removal(&mut site, &chosen).await?;

    Ok(redirect!(progress, &removal))
}

/// A removal that has started: what is removed so far, then the report. It stays after the Site is
/// gone.
pub async fn progress(removal: SiteRemoval) -> laravel::Result<Page> {
    if removal.removing_at.is_none() {
        return Err(laravel::abort(404));
    }

    Ok(inertia::render(
        "Removal",
        props! {
            is_busy => removal.is_busy(),
            removal,
        },
    ))
}

pub async fn retry(mut removal: SiteRemoval) -> laravel::Result<Redirect> {
    if removal.removing_at.is_some() && removal.status == SetupStatus::Failed {
        RemoveSite::retry(&mut removal).await?;
    }

    Ok(redirect!(progress, &removal))
}

#[derive(Deserialize)]
pub struct KeepItem {
    item: String,
}

/// Goes on without removing something in AWS that failed. It is listed among what is left.
pub async fn keep(mut removal: SiteRemoval, Params(params): Params<KeepItem>) -> laravel::Result<Redirect> {
    let position = removal
        .items
        .0
        .iter()
        .position(|item| item.key == params.item && item.is_in_aws() && item.status == ItemStatus::Failed);
    if let Some(index) = position
        && removal.removing_at.is_some()
        && removal.status == SetupStatus::Failed
        && let Some(site) = Site::first_where(Site::name.eq(removal.site_name.as_str())).await?
    {
        let left = site_removal::leftovers(&site)
            .into_iter()
            .find(|leftover| leftover.key == params.item);
        if let Some(left) = left {
            remove_site::leave(&mut removal, left).await?;
        }
        let mut items = removal.items.0.clone();
        items[index].status = ItemStatus::Kept;
        update!(removal { items: Json(items) }).await?;
        RemoveSite::retry(&mut removal).await?;
    }

    Ok(redirect!(progress, &removal))
}

/// Queues a step that only makes sense while the Site is offline.
async fn offline_step(site: Site, session: Session, action: RemovalAction) -> laravel::Result<Redirect> {
    if !site.is_console() && !site.is_offline() {
        return Ok(redirect!(show, &site));
    }

    step(site, session, action).await
}

async fn step(mut site: Site, session: Session, action: RemovalAction) -> laravel::Result<Redirect> {
    if site.is_console() {
        return Err(laravel::abort(404));
    }
    match SiteRemoval::current(&site.name).await? {
        Some(removal) if removal.is_busy() => {
            session.flash("status", "Wait for the current step to finish.".to_owned());
        }
        Some(removal) if removal.removing_at.is_some() => {}
        _ => {
            RemoveSite::queue(&mut site, action).await?;
        }
    }

    Ok(redirect!(show, &site))
}

/// What the Console is still doing for the Site, which has to finish before it goes offline.
async fn still_working(site: &Site) -> laravel::Result<Option<&'static str>> {
    if site.is_busy().await? {
        return Ok(Some("Wait for the current setup, Deployment or Revert to finish."));
    }
    if site.is_setting_up_storage() || site.is_setting_up_email() || site.is_setting_up_cdn() {
        return Ok(Some("Wait for the Service that is being set up."));
    }
    if SiteMove::first_where(SiteMove::site_name.eq(site.name.as_str()))
        .await?
        .is_some_and(|site_move| site_move.is_switching())
    {
        return Ok(Some("Wait until the Site has been switched over to this server."));
    }
    let runs_command = SiteCommand::query()
        .filter(SiteCommand::site_id.eq(site.id))
        .filter(SiteCommand::status.is_in([SiteCommandStatus::Queued, SiteCommandStatus::Running]))
        .exists()
        .await?;

    Ok(runs_command.then_some("Wait for the Site's command to finish."))
}
