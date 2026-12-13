use laravel::inertia::{self, Page, props};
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

pub async fn show(user: Authenticated<User>) -> Page {
    inertia::render(
        "settings/Profile",
        props! {
            user_name => user.name.clone(),
            email => user.email.clone(),
        },
    )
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
