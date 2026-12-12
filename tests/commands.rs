use app::models::User;
use laravel::testing::prelude::*;

#[laravel::test]
async fn it_creates_the_console_user(app: Application) -> laravel::Result<()> {
    let shouted_email = "someone@example.com".to_uppercase();

    app.command(&format!("users:create Someone {shouted_email}"))
        .expects_password("Choose a password", "a-long-password")
        .await
        .assert_successful();

    let user = User::first_where(User::email.eq("someone@example.com")).await?;
    assert!(user.is_some_and(|user| !user.has_two_factor()));

    Ok(())
}

#[laravel::test]
async fn it_refuses_an_email_that_is_taken(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.command(&format!("users:create Someone {}", user.email))
        .await
        .assert_exit_code(1);

    Ok(())
}

#[laravel::test]
async fn it_lists_the_console_as_a_site(app: Application) -> laravel::Result<()> {
    app.command("sites:register-console console.example.com 8001 example/console")
        .await
        .assert_successful();
    app.command("sites:register-console new.example.com 8001 example/console")
        .await
        .assert_successful();

    let sites = app::models::Site::query().get().await?;
    assert_eq!(sites.len(), 1);
    assert_eq!(sites[0].name, "console");
    assert_eq!(sites[0].domain, "new.example.com");
    assert_eq!(sites[0].port, 8001);

    Ok(())
}
