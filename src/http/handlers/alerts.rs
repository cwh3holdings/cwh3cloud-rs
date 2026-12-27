use laravel::inertia::{self, Page, props};

use crate::models::AlertSettings;
use crate::support::alerts::{self, SenderState};

/// The alerts that have fired: those still open, then those that are over, and whether they are
/// emailed to anyone.
pub async fn index() -> laravel::Result<Page> {
    let state = alerts::state().await;
    let settings = AlertSettings::current().await?;
    // Asks Amazon SES, so only when it matters.
    let can_send = settings.is_some() && alerts::sender_state().await? == SenderState::Ready;

    Ok(inertia::render(
        "alerts/Index",
        props! {
            is_on => settings.is_some(),
            can_send,
            email => settings.map(|settings| settings.email),
            open => state.open().cloned().collect::<Vec<_>>(),
            past => state.past.iter().rev().cloned().collect::<Vec<_>>(),
            send_error => state.send_error,
            checked_at => state.checked_at,
        },
    ))
}
