pub mod confirm_password;
pub mod session;
pub mod two_factor_challenge;

/// The user who passed the password check and still owes a two-factor code...
pub(crate) const PENDING_USER_ID: &str = "login.id";
pub(crate) const PENDING_REMEMBER: &str = "login.remember";
