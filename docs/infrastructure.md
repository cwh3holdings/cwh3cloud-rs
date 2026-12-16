# Infrastructure design

The target design, settled on 2026-12-11. Terms are defined in [GLOSSARY.md](../GLOSSARY.md); the lock-in decisions have ADRs in [docs/adr](adr/). Nothing here is built yet: each section says so when it is.

## Hosting
- One **Shared Server**: Lightsail $7/mo plan (1 GB RAM, 40 GB SSD), Ubuntu 24.04 LTS, upgradable later. ([ADR-0001](adr/0001-all-sites-share-one-lightsail-server.md))
- Caddy routes every Domain by hostname with automatic HTTPS, and proxies to each Site on its own local port (from 8101). Laravel Rust only listens on TCP. No load balancers.
- A Site's Domains get their certificates on demand: Caddy asks for one at the first HTTPS visit, and only after asking the Console (`GET /api/caddy/ask?domain=`, on `127.0.0.1:8001` only, set in the Caddyfile's `on_demand_tls` block). The Console says yes only for a Site's Domain whose every A and AAAA address is this server's, so a Site whose DNS isn't set yet, or points somewhere else, waits for it instead of failing Let's Encrypt's checks against another server. The Caddy page shows such a Domain as Waiting for DNS. A Domain behind a proxy such as Cloudflare's doesn't resolve to this server, so it waits too. The Console's own domain still gets its certificate when Caddy starts.
- Each Site: its own Linux user, its own systemd service running its binary, and its own `.env`. ([ADR-0008](adr/0008-sites-are-laravel-rust-only.md))
- Postgres 16 on the Shared Server, one database and role per Site, nightly `pg_dump` to S3. ([ADR-0002](adr/0002-postgres-on-the-shared-server.md))
- Cache and sessions use Laravel's database driver. No Redis.
- DNS on Route 53.
- No server snapshots: the server is rebuilt from scripts and restored from S3. ([ADR-0005](adr/0005-shared-server-is-rebuilt-not-backed-up.md))
- No Rust toolchain or Node.js on the server. ([ADR-0007](adr/0007-sites-are-built-in-github-actions.md))

## AWS access
- Each Site has its own IAM user, scoped to its own Services and capped by a permissions boundary, with its key only in that Site's `.env`. ([ADR-0003](adr/0003-one-iam-user-per-site.md))
- The Console has its own IAM user (bootstrap prints the CloudShell commands to create it, with the policy in `server/iam/console-route53.json`, and asks for its key) whose policies only let it create what Sites need (Route 53 A records, Site IAM users under the boundary, Site buckets, SES identities, CloudFront distributions). Its key goes in the Console's own `.env` as `AWS_ACCESS_KEY_ID` and `AWS_SECRET_ACCESS_KEY`; without it the Console skips AWS.
- Route 53 (built): when a Site is created or a Domain is added or removed, the Site's setup job runs again. For each Domain it finds the public hosted zone with the longest name that holds the Domain and adds an A record (TTL 300) pointing at the Shared Server (`SHARED_SERVER_IP`, or whatever the Console's own domain resolves to). It then asks Route 53 every 5 seconds, for up to 2 minutes, whether all of Route 53's DNS servers have the record (INSYNC) before Caddy is given the Domain, because a certificate request made before the record has spread fails. A Domain that already has an A, AAAA or CNAME record pointing somewhere else fails the setup. With no matching zone, or if Route 53 refuses, the Domain is still added and the Console says to add the record by hand; its certificate waits until the record points here. It never changes or deletes a record and never creates a hosted zone. Its policy needs only `route53:ListHostedZones`, `route53:ListResourceRecordSets`, `route53:ChangeResourceRecordSets` limited to `CREATE` of `A` records, and `route53:GetChange` on `arn:aws:route53:::change/*`.

## Console
- A Laravel Rust app in this repo, with an Inertia + React frontend (Laravel Rust's default; Livewire has no Rust version).
- Single-user login with two-factor sign-in (TOTP and recovery codes), on its own Domain. Pages that show secrets ask for the password again.
- Runs unprivileged and gets root only through whitelisted scripts in `server/bin` via `sudo`. ([ADR-0006](adr/0006-console-gets-root-through-whitelisted-scripts.md))
- A one-time `bootstrap` script, run by hand, sets up a fresh server and installs the Console as the first Site. It is also how the server gets rebuilt.

## A Site on disk

```
/home/<site>/              owner <site>, group caddy, mode 750
├── current -> releases/…  the live Release
├── releases/<id>/         one unpacked Build: the binary, public/, resources/views/
├── shared/
│   ├── .env               mode 600, written once by the Console, edited only through it
│   └── storage/           linked into each Release, kept across Deployments
/etc/cwh3/sites/<site>.conf  the Site's port and main Domain
/etc/caddy/sites/<site>.caddy
```

The Site's service `cwh3-site-<site>` runs `current/app` as the Site's user on `127.0.0.1:<port>`, with `APP_BASE_PATH` set to `current`, a 192 MB memory limit, and `Restart=on-failure`. It can read its home but only write to `shared/storage`.

Built so far (server side only): `cwh3-site-create`, `cwh3-site-deploy`, `cwh3-site-revert`, `cwh3-site-command` (a console command, run as the Site's user), `cwh3-site-database` (a Site's database size, tables and backups), `cwh3-site-domains` (a Site's extra Domains, served or redirected), `cwh3-site-env` (a Site's .env, or the Console's own, with its last 10 versions), `cwh3-site-logs` (the newest entries a Site wrote to the journal), `cwh3-site-queue` (a Site's queue worker) and `cwh3-site-schedule` (a Site's every-minute scheduler) `cwh3-site-storage` (writes a Site's bucket and key into its .env and restarts it) and `cwh3-site-email` (writes a Site's SES settings and key into its .env and restarts it) in `server/bin`, installed by bootstrap into `/opt/cwh3/bin`. The Console calls them through `sudo` and runs its jobs in the `cwh3-console-worker` service. The Console is listed as a Site named `console` too: `cwh3-console-deploy` and `cwh3-console-revert` switch its Release, and `cwh3-console-restart` restarts it a few seconds later and switches back if it doesn't answer `/up`. Its own .env is edited the same way, after the Console checks that it could start with the new one (APP_KEY, APP_URL, its port, and connecting to its database); `cwh3-console-env-restart` then restarts it a few seconds later and puts the replaced .env back if it doesn't answer `/up`.

## Creating a Site
Always created: Linux user, folders, systemd service, Postgres database and role, `.env` (with a fresh `APP_KEY` and `DATABASE_URL`), scoped IAM user, Domain (Route 53 record and Caddy entry). Domains can be added or removed later. Each one either serves the Site or redirects to its main Domain with a 308.

## Deploying
- A Site's repo has the GitHub Actions workflow from this repo's Site template. On each push to the branches it lists (`main` unless you add more) it compiles the binary, builds the frontend, runs `cargo audit`, and attaches the Build to a GitHub release whose notes name the branch. The Console deploys a Site only from Builds of the Site's own branch, by auto-deploy or the Deploy button. ([ADR-0007](adr/0007-sites-are-built-in-github-actions.md))
- The Console reads repos and downloads Builds through a GitHub App of your own, whose client ID, private key path and webhook secret go in the Console's `.env` (the Console's GitHub App page, `/server/github`, has GitHub create the App from a manifest and saves all three). Press Deploy to deploy the newest Build of the Site's branch. With auto-deploy on, the App's webhook (`/github/webhook`, checked by its signature) tells the Console about each push to the Site's branch, and the Deployment for that commit starts once GitHub Actions publishes its Build. It fails if no Build appears within 30 minutes.
- The Console's own repo is public, so the Console reads its own Builds through the App only where the App is installed on that repo, and otherwise with no sign-in. When someone opens the Dashboard, it asks GitHub for the newest Console Build on the Console's branch, at most once every 15 minutes (GitHub allows 60 unsigned requests an hour per server), and offers **Update now** when that Build isn't the live one. Nothing asks GitHub on a timer.
- A Deployment checks the Build (no `.env` or keys inside it, `APP_DEBUG` off), unpacks it into a new Release, runs `<binary> migrate --force` as the Site's user, switches `current`, restarts the Site's service and waits for `/up`. A failed step leaves the live Release running.
- The last 5 Releases are kept. A Revert switches `current` back and restarts the service. Migrations are not undone.

## Services (optional, each written into the Site's `.env`)
- **Queue**: database driver, so jobs are backed up with the database. A small root service starts the Site's worker (`queue:work --stop-when-empty`) only when a job is due, so idle Sites use no worker memory.
- **Scheduler**: a timer runs `<binary> schedule:run` once a minute in a oneshot unit as the Site's user. Runs never overlap.
- **Storage** (built): a private S3 bucket per Site, `cwh3cloud-<site name, _ as ->-<AWS account ID>`. Browsers and apps upload and download directly with temporary URLs, so big files never pass through the server. Setting it up from the Site's Storage page runs a job with a log: it creates the Site's IAM user (`cwh3-site-<name>` under `/cwh3-sites/`, capped by the `cwh3-site-boundary` policy, `server/iam/site-boundary.json`) and the bucket, tags both `cwh3-console=<Console domain>`, blocks public access, clears unfinished uploads after a day, allows uploads from the Site's own Domains (kept in step when Domains change), gives the user a policy for that bucket only and a fresh key, and writes the key into the Site's `.env` (the replaced `.env` is kept in its history). A user or bucket of that name without this Console's tag is left untouched and setup stops, so a Site never takes over another Console's or an old Site's user or files. The name `backups` is refused. Needs the Console's policy `server/iam/console-storage.json`.
- **CDN** (built): CloudFront in front of the bucket's `public/` folder on a domain of the Site's own (suggested: `cdn.` and the Site's main domain), chosen the first time it is set up and refused if it is a Site's Domain, the Console's or another Site's CDN. Setting it up from the Site's CDN page runs a job with a log: it gets a free, non-exportable ACM certificate checked by DNS (adding the check record in Route 53, or stopping with the record to add elsewhere and carrying on when run again), makes the Site's Origin Access Control and a distribution for the domain, labelled with a `cwh3-console` tag holding the Console's domain (reusing one this account already has for it only when it carries this Console's tag, and stopping before anything else changes if any other distribution serves it), replaces the bucket's policy so only that distribution may read `public/*`, adds alias A and AAAA records in Route 53 (stopping if the name already has another record), and sets `AWS_URL=https://<domain>` in the Site's `.env`. The page shows whether CloudFront has finished sending the settings out and can clear its cache. Needs the Console's policy `server/iam/console-cdn.json` and Storage set up first.
- **Email** (built): Amazon SES from the Site's own domains. Each Domain sends as its Route 53 hosted zone (outside Route 53, the Domain without `www.` or `api.`), so `www.example.com` and `api.example.com` both send as `example.com`. Setting it up from the Site's Email page runs a job with a log: it checks the Site's IAM user is this Console's (as Storage does) before changing anything, adds each sending domain to SES with Easy DKIM, adds its three DKIM CNAME records in Route 53 (stopping if a name already has another record), lets the user send from those domains only, gives it a fresh key, and writes `MAIL_MAILER=ses`, `MAIL_FROM_ADDRESS=noreply@<first domain>`, `MAIL_FROM_DOMAINS` and the key into the Site's `.env`. The page shows each domain's DKIM status and whether the AWS account is still in SES's sandbox. Storage and Email share the user's one key, so running either again replaces it for both. Needs the Console's policy `server/iam/console-email.json`.

## Operations
- Each Site's pages in the Console: Domains, Deployments, Services, Environment (`.env` editor with the last 10 versions kept), Commands, Logs (the app's log and Caddy's access log), Database (tables and columns, never data), and Agent access.
- The dashboard shows each Site's health (`/up`, live Deployment) and the Shared Server's (Postgres, Caddy, memory, disk, CPU history, last backup).
- Coding agents read a Site's state from the Console's MCP server at `/mcp` with an Agent Token. The tools only read, and never return `.env` values or database contents.
- `/skills` is public, so it needs no sign-in. It lists the Claude skills in `templates/skills` (built into the binary) and serves each `SKILL.md` and an install script, so a Claude session in a Site's repo can install them from a URL.
- Monitoring: an external uptime check on each Site's `/up`, and a Lightsail alarm on CPU burst credits.
- No staging environments. If a Site needs one, it's another Site.
- Backups: every night at 03:00 UTC `cwh3-backup-databases` dumps each Site's database and the Console's to `/var/backups/cwh3/databases`, keeping the newest 7 of each. They stay on the Shared Server, so they don't protect against losing the server; copying them off it is not built yet. To restore one by hand: `sudo -u postgres pg_restore --clean --if-exists -d <site> <dump>`.
- CPU history: every minute `cwh3-cpu-sample` adds how busy the CPUs were to `/var/lib/cwh3/cpu-history`, which keeps 7 days for the Console's CPU page.
- Updates: the Console's Updates page lists the Ubuntu updates waiting and whether the server's setup matches the bootstrap.sh in the live Console Build (bootstrap.sh records a hash of itself in `/var/lib/cwh3/server-setup`). Its Update server button runs `cwh3-server-update`, which runs `cwh3-update --build <live Build> --no-reboot` in the background as the `cwh3-server-update` unit and records how it went in `/var/lib/cwh3/server-update/`. It never reboots; the page says when a reboot is needed.

## Deferred
- Passkeys for the Console login.
- Deleting a Site (final database dump to S3, then removing everything it created).
- How a Site is Split Off.
