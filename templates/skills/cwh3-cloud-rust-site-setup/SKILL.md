---
name: cwh3-cloud-rust-site-setup
description: Prepares a Laravel app, Laravel Rust or Laravel PHP, so CWH3 Cloud can deploy and run it as a Site, or finds why a Site's Deployment failed. Use when starting a Site repo, getting one ready for its first Deployment, using its Domains, .env, Storage, Email, CDN, Commands page or backups, or fixing a Deployment that didn't go live.
---

# Setting up a Laravel app as a CWH3 Cloud Site

CWH3 Cloud runs two kinds of Laravel app, each Site as its own Linux user behind Caddy on a shared Ubuntu 24.04 server:

- A **Rust Site** is a Laravel Rust app: one compiled binary.
- A **PHP Site** is a Laravel PHP app, on PHP 8.5 in a PHP-FPM service of its own.

The Console works out which one a repo is when the Site is created, from a `Cargo.toml` that uses `laravel-rust` or a `composer.json` that requires `laravel/framework`, and it never changes after that. The server never builds anything: GitHub Actions builds the app, and the Console downloads that Build from a GitHub release when you deploy.

Read the section for your kind of Site below. The rest holds for both, and says so where they differ.

## What a Rust Site's repo needs

1. **The build workflow.** Copy `templates/site/.github/workflows/build.yml` from the cwh3cloud-rs repo into the app's repo, unchanged. On every push to `main` it audits the Rust dependencies, builds the frontend, compiles the binary in release mode and attaches `site-build.tar.gz` to a release named `build-<first 12 characters of the commit>`, with a `branch=<name>` line in its notes. The Console deploys a Site only from Builds of the Site's branch, so add any other branch a Site deploys from to the workflow's `branches` list. Keep the file name and the asset name: the Console looks for both.
2. **A `/up` route that answers 200.** The Laravel Rust starter has one. A Deployment waits for it before the new Release goes live, and the dashboard uses it for the Site's health.
3. **Migrations that run with `./app migrate --force`.** They run as the Site's user before the switch. A migration that fails stops the Deployment and the live Release keeps running.
4. **No `.env` in the repo, and no keys.** The Console writes the Site's `.env` on the server with `APP_KEY`, `SERVER_PORT` and `DATABASE_URL`. A Build that contains an `.env` file, a `.pem` or `.key` file, or a symlink is refused by the workflow and again by the server.
5. **`APP_DEBUG` off in production.** The Console writes `APP_DEBUG=false` into a new Site's `.env`. Leave it off, because debug pages show secrets.
6. **A pinned framework version.** Pin `laravel-rust` to an exact version (`=0.x.y`) and upgrade it on purpose in its own pull request.

Its Build holds `app` (the binary), `public/`, `resources/views/` and `build.json` with the commit and build time. Anything the app reads at run time from other folders won't be there: embed it in the binary instead.

## What a PHP Site's repo needs

1. **The build workflow for PHP Sites.** Copy `templates/site-php/.github/workflows/build.yml` from the cwh3cloud-rs repo into the app's repo, unchanged. It calls the shared `build-php-site.yml` workflow in that repo. On every push to `main` that checks for secrets, installs the Composer packages without the dev ones, audits them, builds the frontend when `package.json` has a `build` script, and attaches `site-build.tar.gz` to a release named `build-<first 12 characters of the commit>`, with a `branch=<name>` line in its notes. The Console deploys a Site only from Builds of the Site's branch, so add any other branch a Site deploys from to the workflow's `branches` list. If the repo already has a `build.yml` for something else, name it `cwh3-build.yml`.
2. **The app at the top of the repo**, so `artisan`, `composer.json` and `public/` are there, with `composer.lock` committed (and `package-lock.json` when there is a frontend to build). Don't commit `vendor/` or `public/build/`.
3. **PHP 8.5 and only the server's extensions:** PHP's built-in ones, and pgsql, mbstring, xml, curl, zip, intl, bcmath and gd. There is no Redis and no SQLite. The Build fails if a package needs another.
4. **An app that starts without a `.env` or a database**, because Composer runs `php artisan package:discover` while building. Don't query the database in a service provider.
5. **`env()` only inside `config/`.** A Deployment runs `php artisan optimize`, after which `env()` gives null anywhere else.
6. **The `/up` health page**, which new Laravel apps have (`health: '/up'` in `bootstrap/app.php`). A Release whose `/up` gives a server error doesn't go live. Without the page the app still deploys, but the Console shows it as not answering.
7. **Laravel's default migrations** for users, sessions, cache and jobs: the Site's `.env` uses the database for all of them.
8. **No `.env`, keys or live credentials in the repo**, and nothing in `public/` that shouldn't be public. The workflow lists what it finds and publishes nothing.

A Deployment unpacks the Build, links the Site's `storage/` and `.env` into it, runs `php artisan migrate --force`, `optimize` and, when `public/storage` is missing, `storage:link`, asks the new Release for `/up`, and only then makes it live. A step that fails leaves the live Release running. It stops before all that when the Site's `.env` has `APP_DEBUG` on, an `APP_ENV` other than `production`, or no `APP_KEY`.

Vite writes the settings whose names start with `VITE_` into the frontend while it builds, and the Site's `.env` isn't there. Add the ones the app needs in the repo on GitHub, under Settings > Secrets and variables > Actions > Variables, and never put a secret in one: visitors can read them.

## Security updates

Copy `cwh3-security-updates.yml` too, from the same template folder's `.github/workflows/`, for either kind of Site. Every day it has GitHub look for packages with known security holes and push an updated lock file to the branch `cwh3-security-updates/<branch>`, ready to merge. The Console warns the owner about serious holes, and the Site's Security updates page links to that branch. A fix that needs a newer version than `composer.json` or `Cargo.toml` allows has to be made in the app.

## How a Rust Site runs

- The service `cwh3-site-<site>` runs `current/app` on `127.0.0.1:<port>` with `APP_BASE_PATH` set to `current`, a 192 MB memory limit and `Restart=on-failure`. Keep memory use small.
- The app can read its own folder but only write to `storage` (shared between Releases). Write uploads, caches and logs there.
- Logs go to the journal. Read them on the Site's Logs page in the Console.
- Postgres 16 runs on the same server, one database and role per Site. Use `DATABASE_URL`; don't hard-code connection details.
- Optional Services: a database-backed queue (a new Site's `.env` already has `QUEUE_CONNECTION=database`; the worker starts within seconds of a job being due and stops when there are none left, so don't rely on it staying running, such as for `with_ticks` work) and a scheduler that runs `./app schedule:run` every minute. Turn them on from the Site's pages in the Console.

## How a PHP Site runs

- Its service `cwh3-site-<site>` is a PHP-FPM of its own with a 192 MB memory limit. PHP processes (at most 5) start when requests arrive and stop 10 seconds after the last one. One request may use 128 MB and take 60 seconds, and uploads go up to 64 MB. Send bigger files straight to S3 (see Files below).
- Caddy serves the files in `public/` itself and sends everything else to `public/index.php`. It never serves hidden files, apart from `/.well-known/`.
- The app can read its own folder but only write to `storage` (shared between Releases).
- **Logs:** the `.env` has `LOG_CHANNEL=daily` and `LOG_LEVEL=warning`, so Laravel writes warnings and errors to one file per day in `storage/logs`, and PHP writes its own errors to `php-fpm.log` there. The Site's Logs page shows them all, with what the queue worker and the scheduler printed. Keep `LOG_CHANNEL=daily`: what a request writes to `stderr` is lost.
- **Database:** Postgres 16 on the same server, one database and role per Site. Use Laravel's `pgsql` connection as it comes, and the `DB_` settings from the `.env`.
- **Queue** (turned on from the Site's Queue page): jobs wait in the Site's database, and the server checks every 5 seconds and starts `queue:work` when one is due. It stops after 5 minutes without a job. Only one queue is worked: `default`, or the one `DB_QUEUE` names. A job may take 60 seconds, so split longer work up. A job that fails for good goes to the `failed_jobs` table; `queue:retry all` runs from the Commands page. A Deployment restarts the worker after its current job, so a job queued by the old code must still run on the new one.
- **Scheduler** (turned on from the Site's Scheduler page): the server runs `php artisan schedule:run` at the start of every minute, with at most 256 MB of memory. Schedule tasks in `routes/console.php`; their times are in the app's timezone, UTC unless `config/app.php` says otherwise. While a run is still going the next minute is skipped, so keep tasks short and queue slow work with `Schedule::job(...)`. `runInBackground()` and tasks more often than every minute aren't supported. A task's own output is thrown away unless it is kept, such as with `->appendOutputTo(storage_path('logs/archive.log'))`, which then shows on the Logs page.

## The Site's `.env`

The Console writes the `.env` once, when the Site is created, and it lives only on the server (`shared/.env`, linked into every Release). A Rust Site's:

```
APP_NAME=<site name>
APP_ENV=production
APP_DEBUG=false
APP_KEY=base64:<generated>
APP_URL=https://<main Domain>
SERVER_HOST=127.0.0.1
SERVER_PORT=<the Site's port>
LOG_CHANNEL=stderr
LOG_LEVEL=info
DB_CONNECTION=postgres
DATABASE_URL=postgres://<site>@%2Fvar%2Frun%2Fpostgresql/<site>
SESSION_DRIVER=database
CACHE_STORE=database
QUEUE_CONNECTION=database
MAIL_MAILER=log
```

A PHP Site's:

```
APP_NAME=<site name>
APP_ENV=production
APP_KEY=base64:<generated>
APP_DEBUG=false
APP_URL=https://<main Domain>
LOG_CHANNEL=daily
LOG_LEVEL=warning
DB_CONNECTION=pgsql
DB_HOST=/var/run/postgresql
DB_PORT=5432
DB_DATABASE=<site>
DB_USERNAME=<site>
DB_PASSWORD=
CACHE_STORE=database
SESSION_DRIVER=database
QUEUE_CONNECTION=database
FILESYSTEM_DISK=local
MAIL_MAILER=log
```

The database is reached over the Unix socket with no password, so keep using these settings as they are.

**Changing it later.** Carl edits the `.env` on the Site's **Environment** page in the Console, which asks for his password again first. When he saves:

- The Console refuses a file the Site couldn't read, and refuses to save over a change made on the server since he opened the page.
- Changing `APP_KEY`, `DATABASE_URL`, `SERVER_HOST`, `SERVER_PORT` or one of the `DB_` connection settings needs a second confirmation (**Save anyway**), because the Site breaks or signs everyone out without the values the Console set.
- The file it replaces is kept (the last 10), and the page can put an earlier one back.
- A running Site is restarted at once so it reads the new values (a PHP Site's cached config is made again, and its PHP reloaded), and the Console waits for `/up` to answer. The queue worker is restarted too if it is running. No Deployment is needed. A Site that isn't running yet reads the new `.env` when its first Deployment starts it.

Setting up Storage, Email or the CDN, and making another Domain the main one, change the `.env` the same way and restart the Site the same way.

**In the repo:** keep extra variables to a minimum and give each one a working default, so the Site starts without it. List every variable the app needs in the repo's README, with what it is for and an example value (never a real secret), so Carl knows what to add on the Environment page.

## Domains, redirects and `APP_URL`

- **The main Domain** is the one given when the Site is created. `APP_URL` is `https://<main Domain>`.
- **More Domains:** on the Site's **Domains** page, **Add Domain** either serves the Site too or redirects to the main Domain. A redirect is permanent and keeps the path. A Site has at most 10 Domains, and a Domain belongs to one Site only.
- **DNS:** when a Domain's zone is in Route 53 in the Console's AWS account, the Console adds its A record pointing at the Shared Server. Anywhere else, point the Domain at the Shared Server by hand. Caddy gets each Domain's HTTPS certificate once its DNS points at the server. The Site's page shows how far each new Domain has come (DNS, certificate, answering), updates by itself, and says when a person has to do something.
- **Make main:** the Domains page can make another of the Site's Domains the main one, once that Domain already answers over HTTPS. The old main Domain keeps serving the Site until it is removed, and redirect Domains then go to the new main Domain. `APP_URL` moves to the new Domain if it still named the old one; an `APP_URL` someone changed by hand is left alone. The setup log counts any other `.env` lines that still name the old Domain but doesn't change them. If Email is set up, its default From address stays on the old domain until Email is set up again on its page.
- **Remove** stops an extra Domain answering for the Site. The main Domain can't be removed.

What a PHP Site sees behind Caddy: the visitor's own address, the Domain they asked for and HTTPS, so it needs no trusted proxies. Caddy compresses responses and adds no headers of its own, so set any security headers in the app.

What a Rust Site sees behind Caddy:

- Caddy ends HTTPS and sends each request to `127.0.0.1:<SERVER_PORT>`. The `Host` header is the Domain the visitor asked for. Caddy sets `X-Forwarded-For`, `X-Forwarded-Proto` and `X-Forwarded-Host` itself, ignoring any the visitor sent. Requests to a redirect Domain never reach the app.
- **Trust Caddy as a proxy.** In `src/app.rs`, add `middleware.trust_proxies(["127.0.0.1", "::1"]);` inside `.with_middleware(...)`, as the Console does. Without it, `request.ip()` is always `127.0.0.1`, rate limits by IP count every visitor as one, and the URLs the app builds start with `http://`.
- **Trusted hosts.** With `APP_ENV=production`, Laravel Rust answers only the host in `APP_URL` and its subdomains, and answers `400 Bad Request` to any other host. If the Site serves a Domain outside that (another brand's domain, or `example.com` when `APP_URL` is `https://www.example.com`), list every served host with `middleware.trust_hosts([...])` in `src/app.rs`, including `APP_URL`'s own host, because the list replaces the default.
- Caddy compresses responses and adds `Strict-Transport-Security`, `X-Content-Type-Options: nosniff` and `Referrer-Policy: strict-origin-when-cross-origin` to every response.

## Live updates (the Realtime Service)

For anything a browser or phone app should see the moment it changes (a new message, an order's status), use Laravel broadcasting with **Reverb**. Don't poll, and don't add Pusher or Ably. Carl turns it on with **Turn on Realtime** on the Site's **Realtime** page in the Console, which shows the app key, the host clients connect to and the open connections.

- The Shared Server runs one Reverb for every Site, so never run `reverb:start` there. A Rust Site doesn't need `laravel-rust`'s `reverb` feature except to run Reverb locally. A PHP Site adds broadcasting with `php artisan install:broadcasting --reverb`.
- Turning it on writes `BROADCAST_CONNECTION=reverb` and `REVERB_APP_ID`, `REVERB_APP_KEY`, `REVERB_APP_SECRET`, `REVERB_HOST` (the main Domain), `REVERB_PORT=443` and `REVERB_SCHEME=https` into the server's `.env`. Keep the secret out of the repo and the client.
- **Builds are made in GitHub Actions, without the `.env`, so `VITE_REVERB_*` are empty there.** Put the key and host from the Realtime page in the client's code (neither is secret), or pass them to the page from the server.
- Rust: `#[event(broadcast(private = "orders.{order_id}"))]`. Broadcasts go through the Queue, so it must be on; add `immediately` for anything that can't wait a few seconds. PHP: `ShouldBroadcastNow` goes out at once, `ShouldBroadcast` through the Queue.
- Authorize private and presence channels in `src/routes/channels.rs` (Rust) or `routes/channels.php` (PHP).

```js
new Echo({
    broadcaster: 'reverb',
    key: '<app key from the Realtime page>',
    wsHost: '<the main Domain>',
    wsPort: 443,
    wssPort: 443,
    forceTLS: true,
    enabledTransports: ['ws', 'wss'],
    namespace: false, // Rust Sites only
});
```

Clients are disconnected for a moment now and then, such as when a Site is created on the server. `pusher-js` reconnects by itself, but events sent meanwhile are missed, so fetch the current state again after a reconnect. All Sites share 900 connections, split evenly between those with Realtime on. A message can be at most 10 KB.

## Files (the Storage Service)

Files written to `storage/` stay on the Shared Server's disk: they survive Deployments, but nothing backs them up. Anything that matters, such as user uploads, goes in the Site's own S3 bucket. Carl sets that up with **Set up storage** on the Site's **Storage** page in the Console.

What the Console sets up:

- A private bucket in us-east-1 named `cwh3cloud-<site name, with - for _>-<AWS account ID>`. Public access is blocked, so nothing in it can be made public.
- A CORS rule that lets web pages on the Site's served Domains (HTTPS only) send `GET`, `HEAD`, `PUT` and `POST` to the bucket and read the `ETag` header. It follows the Site's Domains when they change. Phone apps don't need CORS.
- A rule that clears out uploads that were started but never finished, after a day.
- The Site's own AWS key, which can list the bucket and read, write and delete its files, and nothing else.
- These lines in the Site's `.env`, after which the Site is restarted (no Deployment needed):

```
FILESYSTEM_DISK=s3
AWS_BUCKET=cwh3cloud-<site>-<account ID>
AWS_ACCESS_KEY_ID=<the Site's own key>
AWS_SECRET_ACCESS_KEY=<the Site's own key>
AWS_DEFAULT_REGION=us-east-1
AWS_USE_PATH_STYLE_ENDPOINT=false
```

A Site has one AWS key for Storage and Email together. Every run of the Storage or Email setup (**Run again**, or **Try again** after a failure) makes a new key and deletes the old one at once, so never copy the key anywhere else. Don't set `AWS_ENDPOINT` on the server, nor `AWS_URL` by hand: the CDN setup writes `AWS_URL`. A Site named `backups` can't have Storage, because that name would give it the database backups' bucket.

What the app needs:

- **Rust:** the `s3` feature of `laravel-rust` (`laravel-rust = { version = "=0.x.y", features = ["database-postgres", "s3"] }`). It reads the variables above.
- **PHP:** `composer require league/flysystem-aws-s3-v3 "^3.0" --with-all-dependencies`, and Laravel's default `s3` disk in `config/filesystems.php` with `'retain_visibility' => false` added to it. Without that, `Storage::copy()` and `Storage::move()` ask for the file's ACL, which the Site's key may not read. `'throw' => true` makes a failed write an error rather than `false`.
- Use the top-level functions in `laravel::storage` (`storage::put`, `storage::get`, `storage::temporary_url`, …), or PHP's `Storage::` ones (`Storage::put`, `Storage::temporaryUrl`, …), without naming a disk. They use `FILESYSTEM_DISK`, so the same code uses the local disk in development and the bucket on the server.

The rest of this section names Laravel Rust's functions. PHP's are the same in camel case: `Storage::temporaryUrl($path, now()->plus(minutes: 30))`, `Storage::temporaryUploadUrl(...)` (which gives `url` and `headers`; send a `PUT`), `Storage::exists`, `Storage::size`, `Storage::url` and, in tests, `Storage::fake()`. In PHP, never ask for a public file (`storePublicly()`, `'visibility' => 'public'`): S3 refuses it.

Every file is private:

- Show a file with `storage::temporary_url(&path, 30.minutes())`, and keep the path, not the link, in the database. Make a fresh link each time a page or API response needs one. Without the CDN, `storage::url` gives a plain S3 link that only answers "Access Denied".
- Keep each user's files apart in the app, because S3 only knows the Site. Store every file under a path the app chooses, such as `users/{id}/...`, never one the browser or phone app sends. Record the owner in the database and check it with a policy before making any temporary link, for reading or uploading. A link works for anyone who has it until it expires, so keep expiry times short.

Send big files (video, for example) straight from the browser or phone app to S3, not through the Site, which has 192 MB of memory:

1. The app checks the user may upload, picks the path, and returns `storage::temporary_upload_url(&path, 15.minutes())`. It holds the `url`, the `method` (always `PUT`) and the `headers` the client must send unchanged.
2. The browser or phone app sends the file to that URL with those headers.
3. The app is told the upload finished, checks `storage::exists(&path)` (and `storage::size(&path)` against any limit), then records it in the database.

S3 charges by what is stored and downloaded, with no monthly fee. Tell Carl roughly how much the app will store, because video adds up quickly. Don't do heavy processing such as video transcoding on the Shared Server; ask Carl first if the app needs it.

**Locally and in tests:** keep `FILESYSTEM_DISK=local` (the default) and leave the `AWS_` variables out. The local disk makes temporary links and temporary upload links too, so the same code works and nothing touches the real bucket. Never use the Site's bucket or key from a laptop. In tests, call `storage::fake("local")` (or the disk the code uses) and check files with its `assert_exists`.

## Public files on a CDN (the CDN Service)

For files anyone may load quickly (images, downloads), Carl sets up the CDN on the Site's **CDN** page once Storage is set up. It serves the bucket's `public/` folder from Amazon CloudFront on a domain of the Site's own, `cdn.<main Domain without www.>` unless Carl picks another. The bucket stays private: only that CloudFront distribution may read it, and only `public/`.

- The setup gets a free HTTPS certificate for the CDN domain and points the domain at CloudFront. In Route 53 the Console adds both records; for a domain elsewhere it shows the records to add by hand, and pressing **Try again** carries on once they are in.
- It writes `AWS_URL=https://<cdn domain>` into the Site's `.env` and restarts the Site.
- Save public files under `public/` with the normal writes, and link to them with `storage::url("public/...")`, which then gives `https://<cdn domain>/public/...`. Temporary links still go to S3.
- Everything outside `public/` stays private, so never put a user's private files there.
- CloudFront keeps each file for a day unless its `Cache-Control` says otherwise. Give a changed file a new name (such as a hash in the name) rather than replacing it. If files must be replaced under the same name, Carl can press **Clear CDN cache** on the CDN page; the app itself can't clear it.
- Responses carry `Access-Control-Allow-Origin: *`, so pages on any website may load the files. Only `GET` and `HEAD` work through the CDN; uploads still use temporary upload links.
- CloudFront charges by use, with no monthly fee. Tell Carl roughly how much the app will serve.
- Locally, leave `AWS_URL` unset. Laravel Rust's default local disk has no public links, so `storage::url` returns an error there; use temporary links in development, or a disk marked `.public()` (see `filesystem.md` in the `laravel-rust` docs).

## Email (the Email Service)

Email is only written to the log (`MAIL_MAILER=log`) until Carl presses **Set up email** on the Site's **Email** page. That adds each of the Site's sending domains to Amazon SES with DKIM, adds the DKIM records in Route 53 (or shows them to add by hand for a domain elsewhere), lets the Site's AWS key send from those domains only, and writes:

```
MAIL_MAILER=ses
MAIL_FROM_ADDRESS=noreply@<the main Domain's sending domain>
MAIL_FROM_DOMAINS=<every sending domain, comma-separated, the main one first>
AWS_ACCESS_KEY_ID=<the Site's own key>
AWS_SECRET_ACCESS_KEY=<the Site's own key>
AWS_DEFAULT_REGION=us-east-1
```

then restarts the Site. A Domain's sending domain is the Route 53 zone it is in, or otherwise the Domain without `www.` or `api.`. So `api.example.com` and `www.example.com` both send from `example.com`, and a Site serving two brands gets both brands' domains. When a Domain is added later, Carl presses **Run again** on the Email page to add its sending domain.

What the app needs:

- **Rust:** the `ses` feature of `laravel-rust`. It reads `AWS_DEFAULT_REGION`, `AWS_ACCESS_KEY_ID` and `AWS_SECRET_ACCESS_KEY`.
- **PHP:** `composer require aws/aws-sdk-php`, and Laravel's default `ses` entry in `config/services.php`, which reads the same variables.
- Send from an address at one of the `MAIL_FROM_DOMAINS`; SES refuses any other. `MAIL_FROM_ADDRESS` is the default sender. To send from another of the Site's domains, set `.from(...)` on the `Message`, and read the allowed domains from `MAIL_FROM_DOMAINS` (Laravel doesn't read that variable itself) to check the address first. In PHP, read it inside a config file, such as `'from_domains' => explode(',', (string) env('MAIL_FROM_DOMAINS', ''))` in `config/mail.php`.
- While the AWS account is in the SES sandbox, email only reaches addresses verified in SES. The Email page says when that applies.

**Locally and in tests:** keep `MAIL_MAILER=log` so email is written to the log instead of sent, and use `mail::fake()` in tests.

## Running a command (the Commands page)

The Site's **Commands** page runs one of the Site's console commands on the server, so nobody has to log in for jobs like creating the first user. **Show the available commands** lists what the Site's `list` prints, including the app's own `#[command]` commands. For a PHP Site it lists `php artisan list`, the app's own commands first.

- It runs `./app <command> <arguments>`, or `php artisan --no-interaction <command> <arguments>`, in the live Release, as the Site's own Linux user, with the same `.env`. The line is split into arguments the way a shell would, with quotes, but no shell runs it.
- Any command the Site has can run, except `serve`. The line has to start with a command's name, such as `migrate:status` or `users:create`.
- The command gets no input, so it can't ask questions: give it everything as arguments or options. Laravel Rust then runs in non-interactive mode, where every prompt needs a `.default(..)` or the command fails. In PHP, a question takes its default.
- It is stopped after 10 minutes, and a PHP Site's when it uses more than 512 MB of memory. The page keeps the last 64 KB of each command's output and shows the last 20 commands.
- The Site needs a live Deployment first.

## Database backups and restores

- **What is backed up:** only the Site's Postgres database. Every night at about 03:00 UTC the server takes a dump of every Site's database (and the Console's).
- **Where it is kept:** bootstrap sets up a backups bucket in S3. Each dump is copied there and removed from the server. The bucket deletes each backup after 30 days, and the server's backup key can add and read backups but never delete or replace one. Until that bucket is set up, or when a copy fails, the newest 7 dumps of each database stay on the server.
- **Not backed up:** files under `storage/`, logs and anything else on the server's disk. Keep anything that matters in the database or in the Site's S3 bucket (the Storage Service).
- **Restoring:** Carl does it from the Site's **Backups** page in the Console, which also has **Back up now**. A restore first backs up the database as it is (a backup ending in `-before-restore`), so restoring that one undoes it. It loads the chosen backup into a second database while the Site keeps using the first, then swaps them and closes the Site's open connections, so the Site never sees half of each. Rows and tables made since that backup are gone. It won't run while the Site is deploying.
- A restore changes only the database, not the live Release, and a Revert changes only the Release, not the database. Write migrations the previous Release can live with.

## Creating and deploying

1. Push the repo with the workflow and wait for the first Build to appear under the repo's releases.
2. In the Console, create the Site with the repo and its main Domain. Point the Domain's DNS at the Shared Server.
3. Install the Console's GitHub App on the repo, then press Deploy, or turn on auto-deploy so each push to the Site's branch deploys once its Build is published.

## Reading the Site's state (the CWH3 Cloud MCP server)

The Console has a read-only MCP server at `/mcp` on the Console's own address (the Site's Agent access page shows the exact address). With an **Agent Token** for the Site, you can ask it about the Site you are working on, instead of asking the Console's owner to look things up:

- `get-site`: whether it is a Rust or a PHP Site, its Domains, repo and branch, its live Release and commit, whether auto-deploy is on, whether it answers `/up` on the server, how far each Domain has come (`stage`, `tone` and `detail` say whether it is on its way, needs a person or has an error), which Services (Queue, Scheduler, Realtime, Storage, CDN, Email) are set up with their bucket and sending domains, and when the scheduler last ran and its exit code.
- `list-deployments` and `get-deployment`: recent Deployments and Reverts, and the full output of one, such as why it failed.
- `read-logs`: the newest entries the Site's web process, queue worker and scheduler wrote, filtered by level or text. For a PHP Site it reads the log file written to last, or the `file` you name; `journal` is what PHP-FPM, the worker and the scheduler printed.
- `get-requests`: what the web server answered over the last hour or day, per Domain: 2xx to 5xx counts, the failing paths and the slowest paths. It catches broken app calls that never reach the Site's own log.
- `list-failed-jobs`: the newest failed queue jobs, with each job's name and the start of its error.
- `get-migrations`: which migrations have run on the live database, and which are pending.
- `list-env-names`: the names of the settings in the Site's `.env` (never the values), to check one a feature needs is set.
- `get-database-schema`: the tables in the Site's database with their columns and foreign keys (never rows).
- `list-backups`: the Site's database Backups (one a night), newest first, with each one's time, size and whether it is in S3 or still on the server. Only the Console's owner can take or restore one.
- `get-server-status`: the Site's queue (on or off, how it is doing in words, the worker's state, which is `inactive` while there are no jobs, jobs waiting and failed), and whether the Shared Server is healthy: its services, memory, disk and load.

It can't change anything, and it only ever answers about the one Site its token belongs to. To connect:

1. **Add `.mcp.json`** to the repo root and commit it. It holds no secret: the token comes from an environment variable named after the Site, `CWH3_CLOUD_<SITE NAME IN CAPITALS>_TOKEN` (for the Site `demo`, `CWH3_CLOUD_DEMO_TOKEN`). Use the Console's address in `url`:

   ```json
   {
       "mcpServers": {
           "cwh3-cloud": {
               "type": "http",
               "url": "https://console.example.com/mcp",
               "headers": {
                   "Authorization": "Bearer ${CWH3_CLOUD_DEMO_TOKEN}"
               }
           }
       }
   }
   ```

2. **The Console's owner makes the token** on the Site's Agent access page in the Console, under New token. The page shows the token once, with the exact `.mcp.json` and the command for their computer. Never ask for the token in the chat, and never commit it.
3. **They give it to Claude Code**: on their computer, the Agent access page's one-line command adds it to `~/.bashrc`, and Claude Code started from a new terminal picks it up. For Claude Code on the web, they add the same variable in the cloud environment's settings, and new sessions pick it up.
4. `/mcp` in Claude Code shows `cwh3-cloud` as connected once it works. A 401 means the variable isn't set in the shell Claude Code started from, or the token was revoked.

Without a token, carry on without the server and ask the Console's owner for what you need.

## When a Deployment fails

Open the Deployment's output on the Site's page, then check in this order:

1. **No Build found:** the workflow didn't run or failed. Check the repo's Actions tab and that the release has `site-build.tar.gz`.
2. **Build refused:** remove the `.env`, key file or symlink it names.
3. **Migration failed:** run the migration locally against Postgres 16 and fix it. Nothing was switched.
4. **`/up` never answered, or answered with a server error:** read the Site's Logs page. Usual causes are a missing `.env` value, going over the memory limit or, on a Rust Site, binding to something other than `SERVER_PORT`.
5. **A PHP Site's settings refused:** the output names the `.env` line to fix on the Environment page.
6. **A Rust Site works locally, not on the server:** the server is Ubuntu 24.04 and the workflow builds on the same release, so look for files the app expects outside `public/`, `resources/views/` and `storage`.

A Revert switches back to an earlier Release from the Site's page. It doesn't undo migrations.
