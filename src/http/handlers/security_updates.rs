use laravel::inertia::{self, Page, props};
use laravel::prelude::*;

use crate::models::Site;
use crate::support::package_check;

/// The Site's packages with known security holes, and how to fix them.
pub async fn show(site: Site) -> laravel::Result<Page> {
    let check = site.package_check.as_ref().map(|check| check.0.clone());
    let instructions = check
        .as_ref()
        .filter(|check| !check.packages.is_empty())
        .map(|check| package_check::instructions(&site, &check.packages));

    Ok(inertia::render(
        "sites/SecurityUpdates",
        props! {
            is_watched => package_check::is_watched(&site),
            check,
            instructions,
            site,
        },
    ))
}

/// Checks the Site's packages now, as **Check again** and the open page do.
pub async fn check(mut site: Site) -> laravel::Result<Redirect> {
    if package_check::is_watched(&site) {
        package_check::run(&mut site).await?;
    }

    Ok(redirect!(show, &site))
}
