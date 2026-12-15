use laravel::inertia::{self, Page, props};
use laravel::prelude::*;

use crate::jobs::SetUpSiteStorage;
use crate::models::Site;
use crate::support::aws::Aws;
use crate::support::site_aws::SiteAws;
use crate::support::site_storage;

/// The Site's Storage Service: what setting it up does, its bucket and its setup log.
pub async fn show(site: Site) -> laravel::Result<Page> {
    if site.is_console() {
        return Err(laravel::abort(404));
    }
    let is_configured = Aws::from_config().is_some();
    let bucket = bucket(&site).await;

    Ok(inertia::render(
        "sites/Storage",
        props! {
            bucket,
            can_use_storage => site.can_use_storage(),
            domains => site.served_domains(),
            is_busy => site.is_setting_up_storage(),
            is_configured,
            site,
        },
    ))
}

/// Sets up the Storage Service, or runs it again.
pub async fn set_up(mut site: Site, session: Session) -> laravel::Result<Redirect> {
    if site.is_console() {
        return Err(laravel::abort(404));
    }
    if !site.can_use_storage() {
        session.flash(
            "status",
            "Storage can be set up once the Site itself has been set up.".to_owned(),
        );
    } else if Aws::from_config().is_none() {
        session.flash(
            "status",
            "The Console has no AWS key, so it can't reach Amazon S3.".to_owned(),
        );
    } else if !site.is_setting_up_storage() {
        SetUpSiteStorage::queue(&mut site).await?;
    }

    Ok(redirect!(show, &site))
}

/// The bucket the Site has, or would get. Working it out asks AWS for the account ID, so it falls
/// back to a placeholder when AWS can't answer.
async fn bucket(site: &Site) -> String {
    if let Some(bucket) = &site.storage_bucket {
        return bucket.clone();
    }
    let account = match Aws::from_config() {
        Some(aws) => SiteAws::new(aws).account_id().await.ok(),
        None => None,
    };
    site_storage::bucket_name(site, account.as_deref().unwrap_or("<account ID>"))
}
