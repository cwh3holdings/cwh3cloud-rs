use laravel::crypt::Encrypted;
use laravel::model::model;
use laravel::time::Timestamp;

use crate::models::{SetupStatus, Site};

/// A Site being moved here from another server in the same AWS account, whose Console is asked
/// about it with the token it gave for a Move Code.
#[model]
pub struct SiteMove {
    pub id: u64,
    pub site_name: String,
    /// The other Console's domain.
    pub from_console: String,
    #[serde(skip)]
    pub token: Encrypted<String>,
    /// Where the trial copy stands. `None` before the first.
    pub copy_status: Option<SetupStatus>,
    /// What copying printed, newest line last.
    #[default]
    pub copy_output: String,
    pub copy_started_at: Option<Timestamp>,
    /// Whether the other Console was asked for the copy that is being made.
    #[default]
    pub handover_asked: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl SiteMove {
    pub fn is_copying(&self) -> bool {
        matches!(self.copy_status, Some(SetupStatus::Queued | SetupStatus::Running))
    }

    /// The trial copy on this server, once it was made.
    pub async fn trial_copy(&self) -> laravel::Result<Option<Site>> {
        Ok(Site::first_where(Site::name.eq(self.site_name.as_str()))
            .await?
            .filter(|site| site.moving_from.as_deref() == Some(self.from_console.as_str())))
    }
}
