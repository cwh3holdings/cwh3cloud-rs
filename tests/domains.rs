use app::models::{Deployment, DeploymentKind, DeploymentStatus, SetupStatus, Site, User};
use laravel::db::Json;
use laravel::http::client;
use laravel::model::{create, update};
use laravel::process;
use laravel::testing::prelude::*;

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";

/// A Site that has been deployed before, so changing its Domains doesn't deploy it again.
async fn site(name: &str, domain: &str, port: i32) -> laravel::Result<Site> {
    let site = create!(Site {
        name: name,
        repository: format!("example/{name}"),
        domain: domain,
        port: port
    })
    .await?;
    create!(Deployment {
        site_id: site.id,
        kind: DeploymentKind::Deploy,
        status: DeploymentStatus::Succeeded,
    })
    .await?;
    Ok(site)
}

/// Fakes the scripts a setup runs, with `domains` as `cwh3-site-domains`' result.
fn scripts(domains: process::FakeResult) -> process::ProcessFake {
    process::fake()
        .with("sudo -n /opt/cwh3/bin/cwh3-site-create *", "port=8101\n")
        .with("sudo -n /opt/cwh3/bin/cwh3-site-domains *", domains)
}

async fn reload(name: &str) -> laravel::Result<Site> {
    Site::query().filter(Site::name.eq(name)).first_or_fail().await
}

#[laravel::test]
async fn an_added_domain_serves_the_site_or_redirects_to_it(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site("demo", "demo.example.com", 8101).await?;
    let processes = scripts(process::result());

    app.post("/sites/demo/domains")
        .acting_as(&user)
        .form([("domain", "WWW.Demo.Example.com"), ("role", "redirect")])
        .await
        .assert_redirect_to("/sites/demo/domains")
        .assert_session_has(
            "status",
            "Updating this Site's Domains. The Site page shows the progress.",
        );
    app.post("/sites/demo/domains")
        .acting_as(&user)
        .form([("domain", "demo.example.org"), ("role", "serve")])
        .await
        .assert_redirect_to("/sites/demo/domains");

    processes
        .assert_ran("sudo -n /opt/cwh3/bin/cwh3-site-domains demo main demo.example.com redirect www.demo.example.com");
    processes.assert_ran(
        "sudo -n /opt/cwh3/bin/cwh3-site-domains demo main demo.example.com serve demo.example.org redirect www.demo.example.com",
    );
    let site = reload("demo").await?;
    assert_eq!(site.aliases.0, vec!["demo.example.org"]);
    assert_eq!(site.redirect_domains.0, vec!["www.demo.example.com"]);
    assert_eq!(site.setup_status, Some(SetupStatus::Succeeded));
    assert!(
        site.setup_output
            .ends_with("Done. The Site already has Deployments, so it wasn't deployed again.")
    );

    Ok(())
}

#[laravel::test]
async fn a_domain_another_site_answers_on_is_refused(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site("demo", "demo.example.com", 8101).await?;
    let mut other = site("other", "other.example.com", 8102).await?;
    update!(other {
        aliases: Json(vec!["shared.example.com".to_owned()])
    })
    .await?;
    let processes = process::fake();

    for domain in [
        "other.example.com",
        "shared.example.com",
        "demo.example.com",
        "https://x.example.com",
    ] {
        app.post("/sites/demo/domains")
            .acting_as(&user)
            .from("/sites/demo/domains")
            .form([("domain", domain), ("role", "serve")])
            .await
            .assert_redirect_back_with_errors(&["domain"]);
    }

    assert!(processes.ran().is_empty());
    assert!(reload("demo").await?.aliases.0.is_empty());

    Ok(())
}

#[laravel::test]
async fn a_new_site_cannot_take_another_sites_extra_domain(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let mut other = site("other", "other.example.com", 8102).await?;
    update!(other {
        redirect_domains: Json(vec!["demo.example.com".to_owned()])
    })
    .await?;
    let _http = client::fake().with("api.github.com/repos/example/demo", 200);
    let processes = process::fake();

    app.post("/sites")
        .acting_as(&user)
        .from("/sites/create")
        .form([
            ("name", "demo"),
            ("kind", "rust"),
            ("repository", "example/demo"),
            ("branch", "main"),
            ("domain", "demo.example.com"),
        ])
        .await
        .assert_redirect_back_with_errors(&["domain"]);

    assert!(processes.ran().is_empty());

    Ok(())
}

#[laravel::test]
async fn a_change_the_server_refuses_fails_the_setup(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    site("demo", "demo.example.com", 8101).await?;
    let _processes = scripts(
        process::result()
            .error_output("cwh3-site-domains: Caddy rejected the new config, so the Domains are unchanged.\n")
            .exit_code(1),
    );

    app.post("/sites/demo/domains")
        .acting_as(&user)
        .form([("domain", "www.demo.example.com"), ("role", "redirect")])
        .await
        .assert_redirect_to("/sites/demo/domains");

    let site = reload("demo").await?;
    assert_eq!(site.setup_status, Some(SetupStatus::Failed));
    assert!(site.setup_output.contains("Caddy rejected the new config"));
    assert!(
        site.setup_output
            .ends_with("The Shared Server couldn't change the Site's Domains.")
    );

    Ok(())
}

#[laravel::test]
async fn domains_wait_while_the_site_is_busy(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let demo = site("demo", "demo.example.com", 8101).await?;
    create!(Deployment {
        site_id: demo.id,
        kind: DeploymentKind::Deploy,
        status: DeploymentStatus::Running,
    })
    .await?;
    let processes = process::fake();

    app.post("/sites/demo/domains")
        .acting_as(&user)
        .from("/sites/demo/domains")
        .form([("domain", "www.demo.example.com"), ("role", "redirect")])
        .await
        .assert_redirect_back_with_errors(&["domain"])
        .assert_invalid_messages(&[("domain", "Wait for the current setup, Deployment or Revert to finish.")]);

    processes.assert_nothing_ran();
    assert!(reload("demo").await?.redirect_domains.0.is_empty());

    Ok(())
}

#[laravel::test]
async fn removing_a_domain_leaves_the_others(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let mut demo = site("demo", "demo.example.com", 8101).await?;
    update!(demo {
        aliases: Json(vec!["demo.example.org".to_owned()]),
        redirect_domains: Json(vec!["www.demo.example.com".to_owned()])
    })
    .await?;
    let processes = scripts(process::result());

    app.delete("/sites/demo/domains/www.demo.example.com")
        .acting_as(&user)
        .await
        .assert_redirect_to("/sites/demo/domains");

    processes.assert_ran("sudo -n /opt/cwh3/bin/cwh3-site-domains demo main demo.example.com serve demo.example.org");
    let site = reload("demo").await?;
    assert_eq!(site.aliases.0, vec!["demo.example.org"]);
    assert!(site.redirect_domains.0.is_empty());

    Ok(())
}

#[laravel::test]
async fn the_page_lists_every_domain_and_the_console_has_none(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let mut demo = site("demo", "demo.example.com", 8101).await?;
    update!(demo {
        aliases: Json(vec!["demo.example.org".to_owned()])
    })
    .await?;
    site("console", "console.example.com", 8001).await?;
    let processes = process::fake();

    app.get("/sites/demo/domains")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("sites/Domains")
        .equals("site.domain", "demo.example.com")
        .equals("site.aliases.0", "demo.example.org");
    app.get("/sites/console/domains")
        .acting_as(&user)
        .await
        .assert_not_found();
    app.post("/sites/console/domains")
        .acting_as(&user)
        .form([("domain", "www.console.example.com"), ("role", "redirect")])
        .await
        .assert_not_found();

    assert!(processes.ran().is_empty());

    Ok(())
}

/// Fakes the scripts a change of main Domain runs, with the Site's `.env` as `env`.
fn main_domain_scripts(env: &str) -> process::ProcessFake {
    process::fake()
        .with("sudo -n /opt/cwh3/bin/cwh3-site-create *", "port=8101\n")
        .with("sudo -n /opt/cwh3/bin/cwh3-site-domains *", process::result())
        .with("sudo -n /opt/cwh3/bin/cwh3-site-env demo show", env)
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-env demo save *",
            "Saved the .env. The one it replaced is kept as 20261216T220000Z.\nRestarted the Site.\n",
        )
}

async fn demo_with_extra_domains() -> laravel::Result<Site> {
    let mut demo = site("demo", "demo.example.com", 8101).await?;
    update!(demo {
        aliases: Json(vec!["demo.example.org".to_owned()]),
        redirect_domains: Json(vec!["www.demo.example.com".to_owned()])
    })
    .await?;
    Ok(demo)
}

#[laravel::test]
async fn an_extra_domain_becomes_the_main_one_and_app_url_follows(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    demo_with_extra_domains().await?;
    let _http = client::fake().with("https://www.demo.example.com/up", 308);
    let processes = main_domain_scripts(
        "APP_NAME=demo\nAPP_URL=https://demo.example.com\nSESSION_DOMAIN=demo.example.com\nOTHER=api.demo.example.com\n",
    );

    app.put("/sites/demo/main-domain")
        .acting_as(&user)
        .form([("domain", "WWW.demo.example.com")])
        .await
        .assert_redirect_to("/sites/demo/domains")
        .assert_session_has(
            "status",
            "Making www.demo.example.com the main Domain. demo.example.com keeps serving the Site until you remove it.",
        );

    processes.assert_ran(
        "sudo -n /opt/cwh3/bin/cwh3-site-domains demo main www.demo.example.com serve demo.example.com serve demo.example.org",
    );
    processes.assert_ran_where(|process: &process::Invocation| {
        process
            .command()
            .starts_with("sudo -n /opt/cwh3/bin/cwh3-site-env demo save ")
            && process.input().is_some_and(|input| {
                input
                    == b"APP_NAME=demo\nAPP_URL=https://www.demo.example.com\nSESSION_DOMAIN=demo.example.com\nOTHER=api.demo.example.com\n"
            })
    });
    let site = reload("demo").await?;
    assert_eq!(site.domain, "www.demo.example.com");
    assert_eq!(site.aliases.0, vec!["demo.example.com", "demo.example.org"]);
    assert!(site.redirect_domains.0.is_empty());
    assert_eq!(site.replaced_domain, None);
    assert_eq!(site.setup_status, Some(SetupStatus::Succeeded));
    assert!(
        site.setup_output
            .contains("Set APP_URL=https://www.demo.example.com in the Site's .env.")
    );
    assert!(site.setup_output.contains(
        "1 other line in the Site's .env still names demo.example.com. It wasn't changed; check it on the Environment page."
    ));

    // The old main Domain can then be removed like any other.
    app.delete("/sites/demo/domains/demo.example.com")
        .acting_as(&user)
        .await
        .assert_redirect_to("/sites/demo/domains");
    processes
        .assert_ran("sudo -n /opt/cwh3/bin/cwh3-site-domains demo main www.demo.example.com serve demo.example.org");
    assert_eq!(reload("demo").await?.aliases.0, vec!["demo.example.org"]);

    Ok(())
}

#[laravel::test]
async fn realtime_follows_a_new_main_domain(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    demo_with_extra_domains().await?;
    let _http = client::fake().with("https://www.demo.example.com/up", 308);
    let processes = main_domain_scripts("APP_URL=https://demo.example.com\n")
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-realtime demo status",
            "enabled=yes\nstate=active\n",
        )
        .with("sudo -n /opt/cwh3/bin/cwh3-site-realtime demo on", "Realtime is on.\n");

    app.put("/sites/demo/main-domain")
        .acting_as(&user)
        .form([("domain", "www.demo.example.com")])
        .await
        .assert_redirect_to("/sites/demo/domains");

    processes.assert_ran("sudo -n /opt/cwh3/bin/cwh3-site-realtime demo on");
    assert!(
        reload("demo")
            .await?
            .setup_output
            .contains("Realtime clients connect to www.demo.example.com now.")
    );

    Ok(())
}

#[laravel::test]
async fn an_app_url_set_to_something_else_is_left_alone(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    demo_with_extra_domains().await?;
    let _http = client::fake().with("https://demo.example.org/up", 200);
    let processes = main_domain_scripts("APP_NAME=demo\nAPP_URL=https://app.example.net\n");

    app.put("/sites/demo/main-domain")
        .acting_as(&user)
        .form([("domain", "demo.example.org")])
        .await
        .assert_redirect_to("/sites/demo/domains");

    assert!(!processes.ran().iter().any(|process| {
        process
            .command()
            .starts_with("sudo -n /opt/cwh3/bin/cwh3-site-env demo save ")
    }));
    let site = reload("demo").await?;
    assert_eq!(site.domain, "demo.example.org");
    assert_eq!(site.aliases.0, vec!["demo.example.com"]);
    assert_eq!(site.redirect_domains.0, vec!["www.demo.example.com"]);
    assert_eq!(site.setup_status, Some(SetupStatus::Succeeded));
    assert!(site.setup_output.contains(
        "APP_URL in the Site's .env is https://app.example.net, not https://demo.example.com, so it was left as it is."
    ));

    Ok(())
}

#[laravel::test]
async fn an_unreadable_env_fails_the_setup_until_it_is_tried_again(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    demo_with_extra_domains().await?;
    let _http = client::fake().with("https://demo.example.org/up", 200);
    let _processes = process::fake()
        .with("sudo -n /opt/cwh3/bin/cwh3-site-create *", "port=8101\n")
        .with("sudo -n /opt/cwh3/bin/cwh3-site-domains *", process::result())
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-env demo show",
            process::result()
                .error_output("sudo: a password is required\n")
                .exit_code(1),
        );

    app.put("/sites/demo/main-domain")
        .acting_as(&user)
        .form([("domain", "demo.example.org")])
        .await
        .assert_redirect_to("/sites/demo/domains");

    let site = reload("demo").await?;
    assert_eq!(site.domain, "demo.example.org");
    assert_eq!(site.replaced_domain.as_deref(), Some("demo.example.com"));
    assert_eq!(site.setup_status, Some(SetupStatus::Failed));
    assert!(site.setup_output.ends_with(
        "demo.example.org is the main Domain now, but the Site's .env couldn't be read, so APP_URL wasn't changed. Press Try again."
    ));

    // Trying again picks up where it stopped.
    let processes = main_domain_scripts("APP_URL=https://demo.example.com\n");
    app.post("/sites/demo/setup").acting_as(&user).await;
    processes.assert_ran_where(|process: &process::Invocation| {
        process
            .command()
            .starts_with("sudo -n /opt/cwh3/bin/cwh3-site-env demo save ")
            && process.input() == Some(b"APP_URL=https://demo.example.org\n".as_slice())
    });
    let site = reload("demo").await?;
    assert_eq!(site.replaced_domain, None);
    assert_eq!(site.setup_status, Some(SetupStatus::Succeeded));

    Ok(())
}

#[laravel::test]
async fn only_a_working_extra_domain_can_become_the_main_one(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    demo_with_extra_domains().await?;
    site("other", "other.example.com", 8102).await?;
    let _http = client::fake().with("https://demo.example.org/up", client::failed_connection());
    let processes = process::fake();

    for (domain, message) in [
        ("demo.example.com", "demo.example.com is already the main Domain."),
        (
            "new.example.com",
            "Add new.example.com to this Site first, then make it the main Domain.",
        ),
        (
            "other.example.com",
            "Add other.example.com to this Site first, then make it the main Domain.",
        ),
        (
            "demo.example.org",
            "demo.example.org doesn't answer over HTTPS yet, so it can't be the main Domain. Check its DNS record and certificate on the Caddy page.",
        ),
    ] {
        app.put("/sites/demo/main-domain")
            .acting_as(&user)
            .from("/sites/demo/domains")
            .form([("domain", domain)])
            .await
            .assert_redirect_back_with_errors(&["domain"])
            .assert_invalid_messages(&[("domain", message)]);
    }
    app.put("/sites/other/main-domain")
        .acting_as(&user)
        .from("/sites/other/domains")
        .form([("domain", "")])
        .await
        .assert_redirect_back_with_errors(&["domain"]);

    processes.assert_nothing_ran();
    let site = reload("demo").await?;
    assert_eq!(site.domain, "demo.example.com");
    assert_eq!(site.replaced_domain, None);

    Ok(())
}

#[laravel::test]
async fn the_main_domain_waits_while_the_site_is_busy(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    let demo = demo_with_extra_domains().await?;
    create!(Deployment {
        site_id: demo.id,
        kind: DeploymentKind::Deploy,
        status: DeploymentStatus::Running,
    })
    .await?;
    site("console", "console.example.com", 8001).await?;
    let processes = process::fake();

    app.put("/sites/demo/main-domain")
        .acting_as(&user)
        .from("/sites/demo/domains")
        .form([("domain", "demo.example.org")])
        .await
        .assert_redirect_back_with_errors(&["domain"])
        .assert_invalid_messages(&[("domain", "Wait for the current setup, Deployment or Revert to finish.")]);
    app.put("/sites/console/main-domain")
        .acting_as(&user)
        .form([("domain", "www.console.example.com")])
        .await
        .assert_not_found();

    processes.assert_nothing_ran();
    assert_eq!(reload("demo").await?.domain, "demo.example.com");

    Ok(())
}
