use laravel::db::Json;
use laravel::model::model;
use laravel::time::Timestamp;

/// A passkey a user signs in with instead of their password and two-factor code. The browser or
/// phone that made it keeps its private key; the Console keeps only the public half, in
/// `credential`.
#[model]
pub struct Passkey {
    pub id: u64,
    pub user_id: u64,
    /// What the user called it, such as "MacBook".
    pub name: String,
    /// The credential's id, in hex, so a sign-in can find it.
    #[serde(skip)]
    pub credential_id: String,
    #[serde(skip)]
    pub credential: Json<webauthn_rs::prelude::Passkey>,
    pub last_used_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
