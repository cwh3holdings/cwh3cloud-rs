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
}

/// One thing the Shared Server removes, named as `cwh3-site-remove` names it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RemovalItem {
    pub key: String,
    pub label: String,
    pub status: ItemStatus,
    /// What the server said about it.
    pub detail: Option<String>,
}

/// Something a removed Site leaves behind outside the Shared Server.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Leftover {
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
        Self::ITEMS
            .iter()
            .map(|(key, label)| RemovalItem {
                key: (*key).to_owned(),
                label: (*label).to_owned(),
                status: ItemStatus::Waiting,
                detail: None,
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
