use laravel::crypt::Encrypted;
use laravel::model::model;
use laravel::time::Timestamp;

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
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
