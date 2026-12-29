use laravel::auth::{Authenticate, RedirectIfAuthenticated};
use laravel::http::middleware::PreventRequestForgery;
use laravel::prelude::*;

use crate::http::handlers::auth::{confirm_password, session, two_factor_challenge};
use crate::http::handlers::settings::{appearance, password, profile, recovery_codes, security, two_factor};
use crate::http::handlers::{
    agents, alert_settings, alerts, auto_deploy, backups, cdn, certificates, commands, console_name, console_queue,
    dashboard, database, database_data, deployments, domains, email, environment, github_app, github_webhook, logs,
    main_domain, maintenance, oauth, passkeys, queue, realtime, scheduler, security_updates, server_caddy, server_cpu,
    server_memory, server_packages, server_postgres, server_restart, server_updates, site_moves, site_removals, sites,
    skills, storage,
};
use crate::http::middleware::{
    require_moved_in_site, require_online_site, require_password_confirmation, require_two_factor,
};

pub fn routes(route: &mut Router) {
    // The GitHub App's webhook deliveries, checked by their signature instead of a login.
    route
        .post("/github/webhook", github_webhook::handle)
        .without_middleware::<PreventRequestForgery>();

    // Public, so that a Claude session in a Site's repo can install the skills from a URL...
    route.get("/skills", skills::index);
    route.get("/skills/install.sh", skills::install);
    route.get("/skills/{skill}/SKILL.md", skills::show);
    // Tells password managers where passkeys are added and managed.
    route.get("/.well-known/passkey-endpoints", passkeys::well_known);

    route.middleware(RedirectIfAuthenticated).group(|route| {
        route.get("/login", session::create);
        route.post("/login", session::store);
        route.get("/two-factor-challenge", two_factor_challenge::create);
        route.post("/two-factor-challenge", two_factor_challenge::store);
        route.post("/passkeys/login/options", passkeys::login_options);
        route.post("/passkeys/login", passkeys::login);
    });

    route.middleware(Authenticate).group(|route| {
        route.post("/logout", session::destroy);
        route.post("/confirm-password", confirm_password::store);
        route.post("/passkeys/confirm/options", passkeys::confirm_options);
        route.post("/passkeys/confirm", passkeys::confirm);

        // Reachable before two-factor sign-in is set up, so that it can be set up...
        route.middleware(require_password_confirmation).group(|route| {
            route.get("/settings/security", security::show);
            route.put("/settings/password", password::update);
            route.post("/settings/two-factor", two_factor::store);
            route.put("/settings/two-factor", two_factor::update);
            route.delete("/settings/two-factor", two_factor::destroy);
            route.post("/settings/recovery-codes", recovery_codes::store);
            route.post("/settings/passkeys/options", passkeys::registration_options);
            route.post("/settings/passkeys", passkeys::store);
            route.delete("/settings/passkeys/{passkey}", passkeys::destroy);
        });

        route.middleware(require_two_factor).group(|route| {
            route.get("/", dashboard::show);
            route.redirect("/settings", "/settings/profile");
            route.get("/settings/profile", profile::show);
            route.put("/settings/profile", profile::update);
            route.delete("/settings/profile", profile::destroy);
            route.get("/settings/appearance", appearance::show);
            route.get("/alerts", alerts::index);
            route.get("/alerts/settings", alert_settings::show);
            route.put("/alerts/settings", alert_settings::update);
            route.delete("/alerts/settings", alert_settings::destroy);
            route.post("/alerts/settings/test", alert_settings::send_test);
            // Where alert emails sent earlier link to.
            route.redirect("/settings/alerts", "/alerts/settings");
            route.post("/server/restart", server_restart::store);
            route.get("/server/caddy", server_caddy::show);
            route.post("/server/caddy/restart", server_caddy::restart);
            route.get("/server/cpu", server_cpu::show);
            route.get("/server/queue-worker", console_queue::show);
            route.delete("/server/queue-worker/failed", console_queue::dismiss_all);
            route.delete("/server/queue-worker/failed/{job}", console_queue::dismiss);
            route.get("/server/memory", server_memory::show);
            route.get("/server/packages", server_packages::show);
            route.post("/server/packages/{package}", server_packages::store);
            route.delete("/server/packages/{package}", server_packages::destroy);
            route.get("/server/postgres", server_postgres::show);
            route.get("/server/updates", server_updates::show);
            route.get("/server/updates/updating", server_updates::updating);
            route.post("/server/updates", server_updates::store);
            route.post("/server/updates/ubuntu", server_updates::install_ubuntu);
            route.get("/sites/create", sites::create);
            route.get("/moves/create", site_moves::create);
            route.post("/moves", site_moves::store);
            route.get("/moves/{site_move}", site_moves::show);
            route.post("/moves/{site_move}/copy", site_moves::copy);
            route.post("/moves/{site_move}/switch", site_moves::switch);
            route.post("/moves/{site_move}/key", site_moves::renew_key);
            route.delete("/moves/{site_move}", site_moves::destroy);
            route.get("/repositories/kind", sites::detect_kind);
            route.post("/sites", sites::store);
            route.post("/sites/connect", sites::connect);
            route.get("/sites/{site}", sites::show);
            route.put("/sites/{site}/auto-deploy", auto_deploy::update);
            route.put("/sites/{site}/repository", sites::update_repository);
            route.post("/console/update", deployments::update_console);
            route.get("/console/update", deployments::console_update_status);
            route.get("/sites/{site}/logs", logs::show);
            route.get("/sites/{site}/agents", agents::show);
            route.post("/sites/{site}/agents", agents::store);
            route.delete("/sites/{site}/agents/{token}", agents::destroy);
            route.delete("/sites/{site}/agents/apps/{grant}", agents::destroy_app);
            route.get("/oauth/authorize", oauth::authorize_show);
            route.post("/oauth/authorize", oauth::authorize_store);
            route.get("/sites/{site}/domains", domains::show);
            route.get("/sites/{site}/domains/progress", domains::progress);
            route.get("/sites/{site}/domains/{domain}/certificate", certificates::show);
            route.get("/sites/{site}/commands", commands::show);
            route.get("/sites/{site}/database", database::show);
            route.get("/sites/{site}/backups", backups::index);
            route.post("/sites/{site}/backups", backups::store);
            route.get("/sites/{site}/queue", queue::show);
            route.get("/sites/{site}/realtime", realtime::show);
            route.get("/sites/{site}/scheduler", scheduler::show);
            route.get("/sites/{site}/cdn", cdn::show);
            route.get("/sites/{site}/email", email::show);
            route.get("/sites/{site}/storage", storage::show);
            route.get("/sites/{site}/security-updates", security_updates::show);
            route.post("/sites/{site}/security-updates/check", security_updates::check);

            route.get("/sites/{site}/remove", site_removals::show);
            route.post("/sites/{site}/remove/offline", site_removals::take_offline);
            route.post("/sites/{site}/remove/online", site_removals::put_online);
            route.post("/sites/{site}/remove/backup", site_removals::back_up);
            route.post("/sites/{site}/remove/skip-backup", site_removals::skip_backup);
            route.post("/sites/{site}/remove", site_removals::destroy);
            route.get("/removals/{site_removal}", site_removals::progress);
            route.post("/removals/{site_removal}/retry", site_removals::retry);
            route.post("/removals/{site_removal}/keep/{item}", site_removals::keep);

            // Would start the Site, or need it running.
            route.middleware(require_online_site).group(|route| {
                route.post("/sites/{site}/deployments", deployments::store);
                route.post("/sites/{site}/deployments/{deployment}/revert", deployments::revert);
                route.post("/sites/{site}/maintenance", maintenance::update);
                route.post("/sites/{site}/commands", commands::store);
                route.post("/sites/{site}/backups/restore", backups::restore);

                // Would make a trial copy act as the real Site, which runs on another server.
                route.middleware(require_moved_in_site).group(|route| {
                    route.post("/sites/{site}/setup", sites::retry_setup);
                    route.post("/sites/{site}/domains", domains::store);
                    route.delete("/sites/{site}/domains/{domain}", domains::destroy);
                    route.put("/sites/{site}/main-domain", main_domain::update);
                    route.post("/sites/{site}/queue", queue::update);
                    route.post("/sites/{site}/realtime", realtime::update);
                    route.post("/sites/{site}/scheduler", scheduler::update);
                    route.post("/sites/{site}/cdn", cdn::set_up);
                    route.post("/sites/{site}/cdn/clear-cache", cdn::clear_cache);
                    route.post("/sites/{site}/email", email::set_up);
                    route.post("/sites/{site}/storage", storage::set_up);
                });
            });

            // Shows or rewrites secrets (a .env, or a database's rows), so it asks for the password again (every 3 hours at most).
            route.middleware(require_password_confirmation).group(|route| {
                route.get("/sites/{site}/environment", environment::show);
                route.put("/sites/{site}/environment", environment::update);
                route.get("/sites/{site}/database/data", database_data::show);
                route.post("/sites/{site}/database/queries", database_data::store);
                route.get("/server/name", console_name::show);
                route.put("/server/name", console_name::update);
                route.get("/server/name/restarting", console_name::restarting);
                route.get("/server/github", github_app::show);
                route.get("/server/github/callback", github_app::callback);
                route.get("/server/github/accounts/{login}", github_app::account);
            });
        });
    });

    route.fallback(async || laravel::abort(404));
}
