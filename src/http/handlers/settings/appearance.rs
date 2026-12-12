use laravel::inertia::{self, Page, props};

/// Light, dark or the system's choice. The choice is kept in the browser, so this only renders the page.
pub async fn show() -> Page {
    inertia::render("settings/Appearance", props! {})
}
