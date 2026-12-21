use laravel::crypt::Encrypted;
use laravel::model::model;
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum SiteCommandStatus {
    Queued,
    Running,
    Succeeded,
    Failed,
}

/// One console command run in a Site's live Deployment from the Commands page, with its output.
#[model]
pub struct SiteCommand {
    pub id: u64,
    pub site_id: u64,
    /// The command as it is shown and put back in the box by "Use again", with the values of
    /// secret options such as `--password` hidden.
    pub command: String,
    /// The arguments it runs with, the command's name first, encrypted since they can hold
    /// passwords. `None` for commands recorded before they were encrypted.
    #[serde(skip)]
    pub arguments: Option<Encrypted<Vec<String>>>,
    pub status: SiteCommandStatus,
    pub output: Option<String>,
    pub exit_code: Option<i32>,
    pub started_at: Option<Timestamp>,
    pub finished_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl SiteCommand {
    pub fn is_finished(&self) -> bool {
        matches!(self.status, SiteCommandStatus::Succeeded | SiteCommandStatus::Failed)
    }
}
