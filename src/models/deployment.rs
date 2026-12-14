use laravel::model::model;
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

/// Whether a Deployment installs a new Build or switches back to an earlier Release.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum DeploymentKind {
    Deploy,
    Revert,
}

/// Who started a Deployment: someone in the Console, or a push to the Site's branch with auto-deploy on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum DeploymentTrigger {
    #[default]
    Manual,
    Push,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum DeploymentStatus {
    Queued,
    Running,
    Succeeded,
    Failed,
}

/// One Deploy or Revert of a Site, with the log the server scripts printed.
#[model]
pub struct Deployment {
    pub id: u64,
    pub site_id: u64,
    pub kind: DeploymentKind,
    #[default]
    pub trigger: DeploymentTrigger,
    pub status: DeploymentStatus,
    pub build_tag: Option<String>,
    pub commit: Option<String>,
    /// The pushed commit's message, from GitHub's webhook.
    pub commit_message: Option<String>,
    /// The Release it made live, such as `20261212230000-0123456789ab`. A Revert sets it up front.
    pub release: Option<String>,
    pub output: Option<String>,
    pub started_at: Option<Timestamp>,
    pub finished_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl Deployment {
    pub fn is_finished(&self) -> bool {
        matches!(self.status, DeploymentStatus::Succeeded | DeploymentStatus::Failed)
    }
}
