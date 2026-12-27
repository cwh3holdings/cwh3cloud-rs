use laravel::prelude::*;

use super::sites;
use crate::models::Site;
use crate::support::site_maintenance;

#[laravel::input]
#[validate(authenticated)]
pub struct SwitchMaintenance {
    #[validate(required, regex(r"\A(on|off)\z"))]
    action: String,
}

/// Puts the Site in maintenance mode, or takes it out. The Console can't be: its switch would be
/// behind the maintenance page.
pub async fn update(
    mut site: Site,
    session: Session,
    Valid(form): Valid<SwitchMaintenance>,
) -> laravel::Result<Redirect> {
    if site.is_console() {
        return Err(laravel::abort(404));
    }
    let result = site_maintenance::switch(&mut site, form.action == "on").await?;
    session.flash(
        "status",
        super::script_message(&result, "The Shared Server couldn't switch maintenance mode."),
    );

    Ok(redirect!(sites::show, &site))
}
