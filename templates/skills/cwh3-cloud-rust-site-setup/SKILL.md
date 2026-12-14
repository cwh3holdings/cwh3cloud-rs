---
name: cwh3-cloud-rust-site-setup
description: Prepares a Laravel Rust app so CWH3 Cloud can deploy and run it as a Site, or finds why a Site's Deployment failed. Use when starting a Site repo, getting one ready for its first Deployment, or fixing a Deployment that didn't go live.
---

# Setting up a Laravel Rust app as a CWH3 Cloud Site

CWH3 Cloud runs Laravel Rust apps only. Each Site is one compiled binary that runs as its own Linux user behind Caddy on a shared Ubuntu 24.04 server. The server never compiles anything: GitHub Actions builds the app, and the Console downloads that Build from a GitHub release when you deploy.

## What the repo needs

1. **The build workflow.** Copy `templates/site/.github/workflows/build.yml` from the cwh3cloud-rs repo into the app's repo, unchanged. On every push to `main` it audits the Rust dependencies, builds the frontend, compiles the binary in release mode and attaches `site-build.tar.gz` to a release named `build-<first 12 characters of the commit>`, with a `branch=<name>` line in its notes. The Console deploys a Site only from Builds of the Site's branch, so add any other branch a Site deploys from to the workflow's `branches` list. Keep the file name and the asset name: the Console looks for both.
2. **A `/up` route that answers 200.** The Laravel Rust starter has one. A Deployment waits for it before the new Release goes live, and the dashboard uses it for the Site's health.
3. **Migrations that run with `./app migrate --force`.** They run as the Site's user before the switch. A migration that fails stops the Deployment and the live Release keeps running.
4. **No `.env` in the repo, and no keys.** The Console writes the Site's `.env` on the server with `APP_KEY`, `SERVER_PORT` and `DATABASE_URL`. A Build that contains an `.env` file, a `.pem` or `.key` file, or a symlink is refused by the workflow and again by the server.
5. **`APP_DEBUG` off in production.** The Console writes `APP_DEBUG=false` into a new Site's `.env`. Leave it off, because debug pages show secrets.
6. **A pinned framework version.** Pin `laravel-rust` to an exact version (`=0.x.y`) and upgrade it on purpose in its own pull request.

## What a Build holds

`app` (the binary), `public/`, `resources/views/` and `build.json` with the commit and build time. Anything the app reads at run time from other folders won't be there: embed it in the binary instead.

## How the Site runs

- The service `cwh3-site-<site>` runs `current/app` on `127.0.0.1:<port>` with `APP_BASE_PATH` set to `current`, a 192 MB memory limit and `Restart=on-failure`. Keep memory use small.
- The app can read its own folder but only write to `storage` (shared between Releases). Write uploads, caches and logs there.
- Logs go to the journal. Read them on the Site's Logs page in the Console.
- Postgres 16 runs on the same server, one database and role per Site. Use `DATABASE_URL`; don't hard-code connection details.
- Optional Services: a database-backed queue (a new Site's `.env` already has `QUEUE_CONNECTION=database`; the worker starts only when a job is due) and a scheduler that runs `./app schedule:run` every minute. Turn them on from the Site's pages in the Console.

## Creating and deploying

1. Push the repo with the workflow and wait for the first Build to appear under the repo's releases.
2. In the Console, create the Site with the repo and its main Domain. Point the Domain's DNS at the Shared Server.
3. Install the Console's GitHub App on the repo, then press Deploy, or turn on auto-deploy so each push to the Site's branch deploys once its Build is published.

## When a Deployment fails

Open the Deployment's output on the Site's page, then check in this order:

1. **No Build found:** the workflow didn't run or failed. Check the repo's Actions tab and that the release has `site-build.tar.gz`.
2. **Build refused:** remove the `.env`, key file or symlink it names.
3. **Migration failed:** run the migration locally against Postgres 16 and fix it. Nothing was switched.
4. **`/up` never answered:** read the Site's Logs page. Usual causes are a missing `.env` value, binding to something other than `SERVER_PORT`, or going over the memory limit.
5. **Works locally, not on the server:** the server is Ubuntu 24.04 and the workflow builds on the same release, so look for files the app expects outside `public/`, `resources/views/` and `storage`.

A Revert switches back to an earlier Release from the Site's page. It doesn't undo migrations.
