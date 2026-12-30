use laravel::crypt::Encrypted;
use laravel::db::Json;
use laravel::model::model;
use laravel::time::Timestamp;

use crate::models::{SetupStatus, Site};
use crate::support::site_move::Facts;

/// How far switching a Site's visitors over to this server has come (`jobs::SwitchSiteHere`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, laravel::prelude::Enum)]
#[serde(rename_all = "snake_case")]
pub enum SwitchStep {
    /// The Site is paused on the other server while its last copy is loaded here.
    Copy,
    /// That copy is being deployed.
    Deploy,
    /// The main Domain is being pointed here.
    Dns,
    /// Waiting for its HTTPS certificate here. Until it is there, no visitor can use the Site here,
    /// so everything up to this step can be undone.
    Certificate,
    /// The Site runs here. What is left is started and handed over.
    Settle,
}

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
    /// Where switching visitors over stands. `None` before it starts.
    pub switch_status: Option<SetupStatus>,
    pub switch_step: Option<SwitchStep>,
    /// What switching did, newest line last.
    #[default]
    pub switch_output: String,
    /// When the current step started.
    pub switch_step_at: Option<Timestamp>,
    /// The Site's settings from just before it was paused for the switch, which turned its queue
    /// worker and scheduler off there.
    #[serde(skip)]
    pub facts: Option<Json<Facts>>,
    /// Where the Site's Domains pointed before the switch.
    pub old_address: Option<String>,
    /// When the Site started running here instead of on the other server. There is no way back
    /// after that, because its data changes here.
    pub switched_at: Option<Timestamp>,
    /// Where giving the Site a new AWS key stands, after the switch (`jobs::RenewSiteKey`).
    pub key_status: Option<SetupStatus>,
    /// The new key's id, noted before the Site gets it.
    #[serde(skip)]
    pub key_id: Option<String>,
    /// How that went.
    #[default]
    pub key_output: String,
    /// When the copy left on the other server was seen to be gone.
    pub copy_removed_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl SiteMove {
    pub fn is_copying(&self) -> bool {
        matches!(self.copy_status, Some(SetupStatus::Queued | SetupStatus::Running))
    }

    pub fn is_switching(&self) -> bool {
        self.switch_status == Some(SetupStatus::Running)
    }

    /// Whether the Site runs here and nothing of the switch is left to do.
    pub fn is_switched(&self) -> bool {
        self.switched_at.is_some() && self.switch_status == Some(SetupStatus::Succeeded)
    }

    /// Whether the Site's AWS key, which the copy left on the other server has too, is still to be replaced.
    pub fn needs_new_key(&self, site: &Site) -> bool {
        self.key_status != Some(SetupStatus::Succeeded)
            && (site.storage_bucket.is_some() || !site.email_domains.0.is_empty())
    }

    /// The Site on this server, once it was switched over.
    pub async fn moved_site(&self) -> laravel::Result<Option<Site>> {
        if self.switched_at.is_none() {
            return Ok(None);
        }

        Ok(Site::first_where(Site::name.eq(self.site_name.as_str()))
            .await?
            .filter(|site| site.moving_from.is_none()))
    }

    /// The trial copy on this server, once it was made.
    pub async fn trial_copy(&self) -> laravel::Result<Option<Site>> {
        Ok(Site::first_where(Site::name.eq(self.site_name.as_str()))
            .await?
            .filter(|site| site.moving_from.as_deref() == Some(self.from_console.as_str())))
    }
}
