use laravel::model::model;
use laravel::time::Timestamp;

/// Where alerts about the Shared Server and its Sites go. There is at most one row; without it,
/// alerts only show on the Dashboard.
#[model]
pub struct AlertSettings {
    pub id: u64,
    pub email: String,
    /// The address alerts come from, `alerts@` the Console's own sending domain.
    pub from_address: String,
    /// An outside service's address, asked for every minute, that notices when the server is down.
    pub outside_check_url: Option<String>,
    /// When a test email to `email` was last accepted.
    pub tested_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl AlertSettings {
    pub async fn current() -> laravel::Result<Option<AlertSettings>> {
        AlertSettings::query().order_by(AlertSettings::id).first().await
    }
}
