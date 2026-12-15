use laravel::auth::Auth;
use laravel::hash::Password;
use laravel::inertia::{self, Inertia, Page, props};
use laravel::model::update;
use laravel::prelude::*;

use crate::models::User;

#[laravel::input]
#[validate(authenticated)]
pub struct UpdateProfile {
    #[validate(required, max_length(255))]
    name: String,
    #[transform(lowercase)]
    #[validate(required, email, max_length(255), unique(User::email, ignore = user))]
    email: String,
}

#[laravel::input]
#[validate(authenticated)]
pub struct DeleteAccount {
    #[validate(required, current_password)]
    password: Password,
}

pub async fn show(user: Authenticated<User>) -> laravel::Result<Page> {
    Ok(inertia::render(
        "settings/Profile",
        props! {
            user_name => user.name.clone(),
            email => user.email.clone(),
            only_account => User::query().count().await? <= 1,
        },
    ))
}

/// Changes the name and email address the signed-in user is shown and signs in with.
pub async fn update(
    Authenticated(mut user): Authenticated<User>,
    session: Session,
    Valid(form): Valid<UpdateProfile>,
) -> laravel::Result<Redirect> {
    let name = form.name.trim().to_owned();

    if name.is_empty() {
        laravel::validation::invalid!(name => "Enter your name.");
    }

    update!(user {
        name: name,
        email: form.email.trim().to_owned(),
    })
    .await?;

    session.flash("status", "Profile updated.".to_owned());

    Ok(redirect!(show))
}

/// Deletes the signed-in user's account and signs them out. Sites, Deployments and agent
/// tokens belong to the Console, not to an account, so they stay; only the account's own
/// connected apps go with it.
pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    auth: Auth<User>,
    inertia: Inertia,
    Valid(_form): Valid<DeleteAccount>,
) -> laravel::Result<Redirect> {
    // Without an account, nobody could sign in to the Console again until someone made one
    // on the server, so the last one stays.
    if User::query().count().await? <= 1 {
        laravel::validation::invalid!(password => "This is the Console's only account, so it can't be deleted: nobody could sign in afterwards. Create another account on the server with users:create first.");
    }

    auth.logout().await?;
    user.delete().await?;
    inertia.clear_history();

    Ok(Redirect::to("/"))
}
