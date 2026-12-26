use laravel::db::Json;
use laravel::model::model;
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::models::SetupStatus;

/// What the queue worker does, or did last, for a Site's removal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum RemovalAction {
    TakeOffline,
    PutOnline,
    Backup,
    SkipBackup,
    Remove,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemStatus {
    Waiting,
    Removing,
    Removed,
    Failed,
    /// It is still there: the Console leaves it alone, or it couldn't be removed and a person chose
    /// to go on without that.
    Kept,
}

/// One thing that removing a Site removes: in AWS, or on the Shared Server, where it is named as
/// `cwh3-site-remove` names it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RemovalItem {
    pub key: String,
    pub label: String,
    pub status: ItemStatus,
    /// What the server or AWS said about it.
    pub detail: Option<String>,
    /// Since when AWS has needed time to finish it.
    #[serde(default)]
    pub waiting_since: Option<Timestamp>,
}

/// Something a removed Site leaves behind outside the Shared Server.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Leftover {
    /// Which one it is, such as `dns` or `bucket`. Empty in reports from before this was kept.
    #[serde(default)]
    pub key: String,
    pub label: String,
    pub names: Vec<String>,
    /// Where to look at it, or remove it by hand.
    pub url: Option<String>,
}

/// Taking a Site offline, and removing it: how far it is, and afterwards the report. It names the
/// Site rather than pointing to its row, which is gone by then.
#[model]
pub struct SiteRemoval {
    pub id: u64,
    pub site_name: String,
    pub action: RemovalAction,
    pub status: SetupStatus,
    /// What the steps printed, newest line last.
    #[default]
    pub output: String,
    /// The final backup's name. `None` until it is taken, and when it was skipped.
    pub backup: Option<String>,
    #[default]
    pub backup_in_s3: bool,
    /// Where the Shared Server keeps the Site's `.env` and storage for 30 days.
    pub kept_folder: Option<String>,
    pub items: Json<Vec<RemovalItem>>,
    pub leftovers: Json<Vec<Leftover>>,
    /// When removing started. From then on the Site can't be put back online.
    pub removing_at: Option<Timestamp>,
    pub removed_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl RemovalItem {
    pub fn is_in_aws(&self) -> bool {
        SiteRemoval::AWS_ITEMS.iter().any(|(key, _)| *key == self.key)
    }
}

impl SiteRemoval {
    /// What removing a Site removes, in order. The Console's own record of it comes last.
    pub const ITEMS: [(&str, &str); 7] = [
        ("services", "App, queue worker and scheduler"),
        ("realtime", "Realtime"),
        ("web", "Domains in Caddy, and the request log"),
        ("database", "Database"),
        ("files", "Files and Linux user"),
        ("record", "The server's record of the Site"),
        ("console", "Deployments, commands and agent tokens in the Console"),
    ];

    /// What a Site has in AWS that can be removed along with it, in order. DNS goes first, so no
    /// address is left pointing at something that is gone.
    pub const AWS_ITEMS: [(&str, &str); 3] = [
        ("dns", "DNS records"),
        ("cdn", "CDN, with its DNS records and certificate"),
        ("user", "AWS user and its key"),
    ];

    /// The removal of the Site that has this name now, if it was taken offline and isn't gone.
    pub async fn current(site_name: &str) -> laravel::Result<Option<Self>> {
        Self::query()
            .filter(SiteRemoval::site_name.eq(site_name))
            .filter(SiteRemoval::removed_at.is_null())
            .order_by(SiteRemoval::id.desc())
            .first()
            .await
    }

    pub fn new_items() -> Vec<RemovalItem> {
        Self::items_with(&[])
    }

    /// The chosen AWS items, then everything on the Shared Server.
    pub fn items_with(chosen: &[&str]) -> Vec<RemovalItem> {
        Self::AWS_ITEMS
            .iter()
            .filter(|(key, _)| chosen.contains(key))
            .chain(Self::ITEMS.iter())
            .map(|(key, label)| RemovalItem {
                key: (*key).to_owned(),
                label: (*label).to_owned(),
                status: ItemStatus::Waiting,
                detail: None,
                waiting_since: None,
            })
            .collect()
    }

    /// Whether the queue worker has something to do for it.
    pub fn is_busy(&self) -> bool {
        matches!(self.status, SetupStatus::Queued | SetupStatus::Running)
    }

    /// Whether the last thing to do was `action`, and it worked.
    pub fn has_done(&self, action: RemovalAction) -> bool {
        self.action == action && self.status == SetupStatus::Succeeded
    }

    /// Whether the final backup is taken, or was skipped, so the Site can be removed.
    pub fn is_backed_up(&self) -> bool {
        self.backup.is_some() || self.has_done(RemovalAction::SkipBackup)
    }
}
