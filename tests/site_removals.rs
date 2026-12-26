use app::models::{
    Deployment, DeploymentKind, DeploymentStatus, DeploymentTrigger, ItemStatus, RemovalAction, SetupStatus, Site,
    SiteRemoval, User,
};
use laravel::model::{create, update};
use laravel::process;
use laravel::testing::prelude::*;

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";

async fn demo_site() -> laravel::Result<Site> {
    create!(Site {
        name: "demo",
        repository: "example/demo",
        domain: "demo.example.com",
        port: 8101,
        setup_status: Some(SetupStatus::Succeeded),
        storage_bucket: Some("cwh3cloud-demo-111122223333".to_owned()),
        storage_status: Some(SetupStatus::Succeeded),
    })
    .await
}

/// A Site that is offline and has its final backup.
async fn ready_to_remove() -> laravel::Result<Site> {
    let mut site = demo_site().await?;
    update!(site {
        offline_at: Some(laravel::now())
    })
    .await?;
    create!(SiteRemoval {
        site_name: "demo",
        action: RemovalAction::Backup,
        status: SetupStatus::Succeeded,
        backup: Some("20261226T190000Z".to_owned()),
        items: laravel::db::Json(SiteRemoval::new_items()),
        leftovers: laravel::db::Json(Vec::new()),
    })
    .await?;

    Ok(site)
}

async fn user() -> laravel::Result<User> {
    User::factory().with_two_factor(SECRET).create().await
}

async fn removal() -> laravel::Result<SiteRemoval> {
    SiteRemoval::query().first_or_fail().await
}

#[laravel::test]
async fn a_site_goes_offline_and_back(app: Application) -> laravel::Result<()> {
    let user = user().await?;
    demo_site().await?;
    let processes = process::fake()
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-remove demo offline",
            "Stopped the app.\n",
        )
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-remove demo status",
            "offline=yes\nbackup=\nbackups_in=s3\n",
        );

    app.post("/sites/demo/remove/offline")
        .acting_as(&user)
        .await
        .assert_redirect_to("/sites/demo/remove");

    processes.assert_ran("sudo -n /opt/cwh3/bin/cwh3-site-remove demo offline");
    assert!(Site::query().first_or_fail().await?.is_offline());
    assert_eq!(removal().await?.output, "Stopped the app.");

    let _processes = process::fake()
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-remove demo online",
            "The Site is back online.\n",
        )
        .with("sudo -n /opt/cwh3/bin/cwh3-site-remove demo status", "offline=no\n");
    app.post("/sites/demo/remove/online").acting_as(&user).await;

    assert!(!Site::query().first_or_fail().await?.is_offline());

    Ok(())
}

#[laravel::test]
async fn a_site_that_couldnt_go_offline_is_still_online(app: Application) -> laravel::Result<()> {
    let user = user().await?;
    demo_site().await?;
    let _processes = process::fake()
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-remove demo offline",
            process::result().exit_code(1).error_output("demo is still online."),
        )
        .with("sudo -n /opt/cwh3/bin/cwh3-site-remove demo status", "offline=no\n");

    app.post("/sites/demo/remove/offline").acting_as(&user).await;

    assert!(!Site::query().first_or_fail().await?.is_offline());
    let removal = removal().await?;
    assert_eq!(removal.status, SetupStatus::Failed);
    assert_eq!(removal.output, "demo is still online.");

    Ok(())
}

#[laravel::test]
async fn a_site_with_a_deployment_running_stays_online(app: Application) -> laravel::Result<()> {
    let user = user().await?;
    let site = demo_site().await?;
    create!(Deployment {
        site_id: site.id,
        kind: DeploymentKind::Deploy,
        trigger: DeploymentTrigger::Manual,
        status: DeploymentStatus::Running,
    })
    .await?;
    let processes = process::fake();

    app.post("/sites/demo/remove/offline").acting_as(&user).await;

    processes.assert_nothing_ran();
    assert!(!Site::query().first_or_fail().await?.is_offline());

    Ok(())
}

#[laravel::test]
async fn an_offline_site_isnt_deployed_or_changed(app: Application) -> laravel::Result<()> {
    let user = user().await?;
    ready_to_remove().await?;
    let processes = process::fake();

    for path in ["deployments", "commands", "queue", "scheduler", "storage", "setup"] {
        app.post(format!("/sites/demo/{path}"))
            .acting_as(&user)
            .form([("action", "on"), ("command", "migrate:status")])
            .await
            .assert_redirect();
    }

    processes.assert_nothing_ran();
    assert_eq!(Deployment::query().count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn removing_needs_the_name_the_password_and_a_backup(app: Application) -> laravel::Result<()> {
    let user = user().await?;
    let mut site = ready_to_remove().await?;
    let processes = process::fake();

    for (name, password) in [("other", "password"), ("demo", "wrong-password")] {
        app.post("/sites/demo/remove")
            .acting_as(&user)
            .form([("name", name), ("password", password)])
            .await;
    }
    let mut removal = removal().await?;
    update!(removal { backup: None }).await?;
    app.post("/sites/demo/remove")
        .acting_as(&user)
        .form([("name", "demo"), ("password", "password")])
        .await;
    update!(removal {
        backup: Some("20261226T190000Z".to_owned())
    })
    .await?;
    update!(site { offline_at: None }).await?;
    app.post("/sites/demo/remove")
        .acting_as(&user)
        .form([("name", "demo"), ("password", "password")])
        .await;

    processes.assert_nothing_ran();
    assert_eq!(Site::query().count().await?, 1);

    Ok(())
}

#[laravel::test]
async fn removing_stops_at_a_failure_and_goes_on_from_there(app: Application) -> laravel::Result<()> {
    let user = user().await?;
    ready_to_remove().await?;
    let _processes = process::fake()
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-remove demo remove web",
            process::result().exit_code(1).error_output("Caddy rejects its config."),
        )
        .with("sudo -n /opt/cwh3/bin/cwh3-site-remove demo remove *", "Removed.\n");

    let response = app
        .post("/sites/demo/remove")
        .acting_as(&user)
        .form([("name", "demo"), ("password", "password")])
        .await;
    let page = format!("/removals/{}", removal().await?.id);
    response.assert_redirect_to(&page);

    let stopped = removal().await?;
    let statuses: Vec<ItemStatus> = stopped.items.0.iter().map(|item| item.status).collect();
    assert_eq!(
        statuses[..3],
        [ItemStatus::Removed, ItemStatus::Removed, ItemStatus::Failed]
    );
    assert!(statuses[3..].iter().all(|status| *status == ItemStatus::Waiting));
    assert_eq!(stopped.items.0[2].detail.as_deref(), Some("Caddy rejects its config."));
    assert_eq!(Site::query().count().await?, 1);

    let processes = process::fake()
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-remove demo status",
            "offline=yes\nkept=/var/lib/cwh3/removed/demo-20261226T190000Z\n",
        )
        .with("sudo -n /opt/cwh3/bin/cwh3-site-remove demo remove *", "Removed.\n");
    app.post(format!("{page}/retry"))
        .acting_as(&user)
        .await
        .assert_redirect_to(&page);

    processes.assert_not_ran("sudo -n /opt/cwh3/bin/cwh3-site-remove demo remove services");
    processes.assert_ran("sudo -n /opt/cwh3/bin/cwh3-site-remove demo remove record");
    let done = removal().await?;
    assert!(done.removed_at.is_some());
    assert!(done.items.0.iter().all(|item| item.status == ItemStatus::Removed));
    assert_eq!(
        done.kept_folder.as_deref(),
        Some("/var/lib/cwh3/removed/demo-20261226T190000Z")
    );
    assert_eq!(Site::query().count().await?, 0);
    // The report outlives the Site, and says what is still in AWS.
    app.get(&page)
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_see("cwh3cloud-demo-111122223333");

    Ok(())
}

#[laravel::test]
async fn the_console_cant_be_removed(app: Application) -> laravel::Result<()> {
    let user = user().await?;
    create!(Site {
        name: "console",
        repository: "example/console",
        domain: "console.example.com",
        port: 8001,
        offline_at: Some(laravel::now()),
    })
    .await?;
    let processes = process::fake();

    app.get("/sites/console/remove")
        .acting_as(&user)
        .await
        .assert_not_found();
    for path in ["", "/offline", "/online", "/backup", "/skip-backup"] {
        app.post(format!("/sites/console/remove{path}"))
            .acting_as(&user)
            .form([("name", "console"), ("password", "password")])
            .await
            .assert_not_found();
    }
    processes.assert_nothing_ran();

    Ok(())
}
