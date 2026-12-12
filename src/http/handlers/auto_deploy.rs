use laravel::model::update;
use laravel::prelude::*;

use super::sites;
use crate::models::Site;

/// Turns auto-deploy on or off: when it's on, each new Build of the branch deploys by itself.
pub async fn update(mut site: Site) -> laravel::Result<Redirect> {
    let auto_deploy = !site.auto_deploy;
    update!(site {
        auto_deploy: auto_deploy
    })
    .await?;

    Ok(redirect!(sites::show, &site))
}
