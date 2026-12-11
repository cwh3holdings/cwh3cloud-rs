use laravel::console::{Console, command};
use laravel::model::create;

use crate::models::User;

/// Create the user who signs in to the Console. They set up two-factor sign-in on first login.
#[command("users:create")]
pub async fn create_user(
    /// The user's name.
    name: String,
    /// The email address they sign in with.
    email: String,
    console: &mut Console,
) -> laravel::Result<u8> {
    let email = email.to_lowercase();

    if User::first_where(User::email.eq(&email)).await?.is_some() {
        console.error(format!("A user with the email address {email} already exists."));

        return Ok(1);
    }

    let password = console.password("Choose a password").required(true).await?;

    create!(User {
        name: &name,
        email: &email,
        password: &password,
    })
    .await?;

    console.success(format!("Created {email}. Sign in to set up two-factor sign-in."));

    Ok(0)
}
