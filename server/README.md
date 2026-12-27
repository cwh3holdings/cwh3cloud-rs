# Shared Server setup

Before you start: this is for [apps you trust](../README.md#only-host-apps-you-trust), not for hosting other people's.

`bootstrap.sh` turns a fresh Ubuntu 24.04 server into the Shared Server and installs the Console. It installs every pending update, then Postgres 16, Caddy (from Caddy's own repo, with automatic HTTPS), PHP 8.5 (for PHP Sites, from Ondřej Surý's packages.sury.org repo), 2 GB of swap and the `ufw` firewall. It hardens the server: SSH takes keys only and refuses root, the kernel's network settings are tightened, and security updates install daily, with an automatic reboot at 10:00 UTC (2 or 3 AM Pacific) when a kernel update needs one. It stops if PHP is older than `PHP_MIN_PATCH` in the script (now 8.5.14, which fixes the critical holes of December 2026); raise that number whenever PHP ships a security release. Then it downloads the newest Console Build from this repo's GitHub releases, checks its SHA-256, and runs it as the `console` user under systemd. Nothing is compiled on the server ([ADR-0007](../docs/adr/0007-sites-are-built-in-github-actions.md)).

The script is safe to run again. Each run installs the newest Console Build, runs its migrations and restarts the Console, but you don't need to download it again: bootstrap installs `cwh3-update`, which fetches the newest script and runs it with the domain and email you gave the first time (kept in `/etc/cwh3/console.conf`). To update the server and the Console, run:

```
sudo cwh3-update
```

It takes the same `--no-reboot`, `--build TAG` and `--no-package-upgrades` options. The last 5 Builds are kept in `/home/console/releases`.

Once the Console is running you rarely need this: its Updates page brings the server's setup up to date (and the Console does that by itself after it deploys a Build that changes the setup), and its Install updates button installs the waiting Ubuntu updates and any new AWS CLI release. The server checks for a new AWS CLI release once a day (`cwh3-tool-updates.timer`), since it comes from outside Ubuntu; the Dashboard's Server updates card and the Updates page show it. Pass `--no-package-upgrades` to `cwh3-update` to reapply the setup without installing Ubuntu's updates.

## Setting up a new Shared Server

1. In Lightsail, create an instance: Linux/Unix, **OS only → Ubuntu 24.04 LTS**, the $7 plan (1 GB). Attach a static IP to it.
2. In the instance's **Networking** tab, keep **HTTP (80)** and add **HTTPS (443)**, both open to any address. For SSH (22), **Lightsail browser SSH only** is the safest choice if you connect from the Lightsail console; leave it open to any address, or to your own IP, if you use your own SSH client.
3. In your DNS (Route 53), add an A record for the Console's domain, such as `console.example.com`, pointing at the static IP.
4. Connect with the browser SSH button in Lightsail (or your own SSH client as `ubuntu`) and run:

   ```sh
   curl -fsSL -o bootstrap.sh https://raw.githubusercontent.com/cwh3holdings/cwh3cloud-rs/main/server/bootstrap.sh
   sudo bash bootstrap.sh
   ```

   It asks for the Console's domain and an email address for Let's Encrypt certificate notices. You can pass them instead with `--console-domain console.example.com --email you@example.com`.
5. At the end, it asks for your name and email and the Console asks you to choose a password. That is your Console login. If you skip it, or run the script without a terminal, create the login later with:

   ```sh
   sudo -u console sh -c 'cd /home/console/current && exec ./app users:create "Your Name" you@example.com'
   ```

6. Connect AWS (optional). The script offers to set up two things:

   - **The Console's AWS key**, so the Console can add DNS records in Route 53 and set up Storage, Email and CDN for your Sites.
   - **Nightly database backups in S3**, in a private bucket that keeps each backup for 30 days. S3 charges a little each month for what is stored.

   To set them up:

   1. Open AWS CloudShell at the address the script shows.
   2. Copy everything between the two dashed lines, paste it into CloudShell and press Enter.
   3. CloudShell prints two keys: the Console's key, then the Backup key. Each is an AccessKeyId and a SecretAccessKey.
   4. Paste each one into the script when it asks. The secrets aren't shown as you paste them.

   To skip either one, type `skip` (pressing Enter alone never skips). See [What the AWS step sets up](#what-the-aws-step-sets-up) for what happens if you skip, and for exactly what each key can do.
7. Open `https://console.example.com`, sign in, and set up two-factor sign-in with an authenticator app. The Console requires it.
8. Connect the Console to GitHub, which it needs to deploy Sites and hear about each push. In the Console, open **Shared Server → GitHub App** (`/server/github`) and press **Create GitHub App**. GitHub opens with the App already filled in (it can only read code, gets push events and isn't public), so press its Create button, changing the name first if GitHub says it's taken. A private App can only be installed on the account or organization that owns it, so if your repos belong to an organization, enter that organization on the Console's page first. The page checks the name with GitHub as you type and won't go on until GitHub confirms it's an organization. GitHub sends you back, the Console saves the App's client ID, private key and webhook secret in its `.env` and restarts, and GitHub asks where to install the App: choose each Site's repo. The Console doesn't need the App to update itself, because this repo is public: when a newer Console Build is out, the Dashboard offers **Update now**. If your account owns this repo, install the App on it too, and the Console updates itself right after each push. Until then, bootstrap ends by printing these steps.

When the updates include a new kernel (a fresh Lightsail image usually needs one, such as the fix for CVE-2026-98432), the script reboots the server one minute after it finishes, which closes your SSH session. Everything starts again on its own. Pass `--no-reboot` to reboot yourself later.

The SSH hardening keeps Lightsail's browser SSH working: it signs in as `ubuntu` with a certificate trusted through `/etc/ssh/lightsail_instance_ca.pub`, which key-only logins allow, and the script checks this before applying the settings. If your SSH user has no key in `~/.ssh/authorized_keys`, the script leaves password logins on and prints a warning.

## What the AWS step sets up

This is the detail behind step 6 above. You don't need it to set up a server.

### If you skip it

| Skipped | What happens | How to add it later |
| --- | --- | --- |
| The Console's key | The Console tells you which DNS records to add yourself. Storage, Email, CDN and email alerts stay off. | The Console's own Environment page, or `sudo cwh3-update` |
| The Backup key | Backups stay on the server only. | `sudo cwh3-update` |

If the Console already has its key, the script shows only the backup part.

### The Console's key

The key belongs to an IAM user named `cwh3-console-<name>`, after the Console's name, so two Consoles in one AWS account never share a user. bootstrap asks for the name once, and the Console's Console name page changes it later, whatever happens to the domain. (A Console set up before it could have a name goes by its domain until it gets one there.) The user has five policies, each named after it with the ending shown here:

| Policy | What it lets the Console do |
| --- | --- |
| [`-route53`](iam/console-route53.json) | Add A records only. |
| [`-storage`](iam/console-storage.json) | Make Site buckets and Site IAM users, only within the limits of [`iam/site-boundary.json`](iam/site-boundary.json). |
| [`-email`](iam/console-email.json) | Add the domains that Sites and the Console's alerts send from to Amazon SES, and their DKIM records to Route 53. |
| [`-cdn`](iam/console-cdn.json) | Ask for free certificates, create CloudFront distributions, let one read a Site bucket's public folder, and add the CDN's records to Route 53. |
| [`-remove`](iam/console-remove.json) | Remove what a Site had, when you remove the Site and choose to: IAM users and CloudFront distributions labeled as this Console's, certificates and buckets that nothing uses (a bucket only once it is empty), sending domains, and A, AAAA and CNAME records. |

- The block first takes the name, by creating the IAM user `cwh3-site-console-<name>`, and stops if another Console in the AWS account has it. If it was this Console, or one this server replaces, type `REUSE=yes`, press Enter and paste the block again; that updates the policies in place.
- A server set up before the `-remove` policy existed doesn't have it. The Remove Site page then shows a short block to paste into CloudShell once.
- AWS can't limit deleting DNS records, certificates or sending domains to the ones the Console made, so the Console checks that itself: it deletes a record only when it points at this server or at the Site's CDN. AWS does stop it from deleting MX, TXT and NS records, and the backups.
- The block creates the Site boundary if your account doesn't have it yet.
- The policies are managed rather than inline because IAM allows a user only 2,048 characters of inline policy in total.

### The backups

The block runs [`iam/backups-setup.sh`](iam/backups-setup.sh), which creates:

- **A private bucket** named `cwh3cloud-backups-<account>-<name>`. It deletes each backup after 30 days.
- **An IAM user** named `cwh3-backup-<name>`, which owns the Backup key. It can add and read backups but not delete them ([`iam/backup-user.json`](iam/backup-user.json)), and the bucket refuses any upload from it that would replace one ([`iam/backups-bucket.json`](iam/backups-bucket.json)).

Both are labeled `cwh3-console=<name>`. If either name is already taken by something without that label, the block stops and leaves it alone. Renaming the Console later moves the label; the bucket and user keep the names they were made with.

Before saving the Backup key, the script checks that it can add a file to the bucket and tests that it can't replace one. The key is saved in `/etc/cwh3/backup-aws/`, readable by root only, and the bucket's name in `/etc/cwh3/backups.conf`. The Console's own key can't touch the bucket.

## What's on the server

```
/home/console/
├── current -> releases/<build>   the live Console Build
├── releases/<build>/             app (the binary), public/, resources/views/, server/
└── shared/
    ├── .env                      mode 600, written once by bootstrap, kept across Builds
    ├── github-app-<id>.pem       the GitHub App's private key, mode 600, saved by the Console
    └── storage/                  linked into each Build
/etc/systemd/system/cwh3-console.service, cwh3-console-worker.service
/etc/systemd/system/cwh3-queue-watcher.service   starts Sites' queue workers when jobs are due
/opt/cwh3/bin/cwh3-site-*         root scripts the Console may run through sudo
/etc/sudoers.d/cwh3-console       allows only those scripts
/etc/caddy/Caddyfile, /etc/caddy/sites/console.caddy   the Caddyfile's on_demand_tls block asks the Console before a Site's Domain gets a certificate
/var/log/caddy/<site>.log         each Site's requests as Caddy logs them, one JSON line each
```

The Console listens on `127.0.0.1:8001` only, and Caddy proxies the Console's Domains to it. Its Domains page adds Domains and changes the main one, and `bootstrap.sh` keeps them; on an installed Console it refuses a different `--console-domain`. It connects to its own Postgres database over the Unix socket with peer authentication, so it has no database password. Logs are in the journal: `journalctl -u cwh3-console` and `journalctl -u cwh3-console-worker` for background jobs such as Deployments.

A Site's Domains get their HTTPS certificates on demand, at the first visit, and only once the Console confirms the Domain's DNS points at this server, so a Site can be created before its DNS is set. On a server set up before this, the Caddyfile gets its `on_demand_tls` block at the next Console update. The Site's page shows each step by itself, and when a Domain gets no certificate, its Certificate page in the Console (the badge next to it on the Domains page) shows why.

Each Site's Caddy file is written from one template (`write_site_caddy` in `lib/cwh3-site.sh`). Whenever the Console deploys a new Build of itself, and on every run of `bootstrap.sh` (so `sudo cwh3-update` and the Updates page too), `cwh3-site-caddy-refresh` rewrites every Site's Caddy file from that template, keeping its Domains, so a Site created before a change to the template (such as logging its requests) gets the change without anyone touching it. Caddy checks the whole config first; if it rejects it, every file is put back and Caddy keeps running as it was. A file the Console didn't write is left alone, and the script names it.

Each Site gets its own port from 8101, its own service `cwh3-site-<name>`, and its own Caddy file.

A Site whose queue is on also has a worker, `cwh3-site-<name>-worker`, which runs only while there are jobs. `cwh3-queue-watcher` checks every such Site every 5 seconds and starts its worker when a job is due; the worker stops itself when there are none left (a PHP Site's after 5 minutes without one). So a worker that is `inactive` is normal. `journalctl -u cwh3-queue-watcher` shows each start.

Sites with Realtime on share one Laravel Reverb, `cwh3-reverb`, which is stopped while none has it on. `journalctl -u cwh3-reverb` shows what it printed. Its code is in `server/reverb`, and `server/reverb/build.sh` packs it for the Console Build. After changing its packages with `composer update`, and on Dependabot's pull requests for it, run `server/reverb/clean-lock.sh`: the secret scan refuses the email addresses Composer writes into the lock file.

A Site in maintenance mode has `/etc/cwh3/sites/<name>.maintenance`. `sudo /opt/cwh3/bin/cwh3-site-maintenance <name> off` ends it from the server.

A Site whose scheduler is on has a timer, `cwh3-site-<name>-schedule`, which runs the app's `schedule:run` at the start of every minute.

A PHP Site's service is its own PHP-FPM (`/etc/cwh3/php-fpm/<name>.conf`), run as the Site's user with a 192 MB memory limit. Its PHP processes start when requests arrive and stop 10 seconds after the last one. Caddy serves the files in `current/public` itself and sends everything else to the socket `/run/cwh3-site-<name>/php.sock`, whose folder only the Site and Caddy can enter. PHP doesn't speak HTTP, so on the Site's port it is Caddy that answers, on `127.0.0.1` only. Until its first Deployment, `current` is a placeholder Release that says nothing has been deployed yet. A Deployment runs the app's migrations, caches its settings, routes and views, and asks the new Release for `/up` before it goes live; if any of that fails, the live Release stays up. The settings are cached again whenever the Console changes the Site's .env. Its app logs to files in `/home/<name>/shared/storage/logs`, which the Site's Logs page shows; `journalctl -u cwh3-site-<name>` has only PHP-FPM's own messages. The PHP settings for every PHP Site are in `/etc/php/8.5/fpm/conf.d/90-cwh3.ini`, and the package's own shared `php8.5-fpm` service is masked, since no Site uses it. PHP's updates install with the other automatic ones, and apt then runs `cwh3-php-restart`, which restarts each PHP Site, and its queue worker, that still runs the old PHP.

You can run the scripts by hand as root:

```
sudo /opt/cwh3/bin/cwh3-site-create demo demo.example.com
sudo /opt/cwh3/bin/cwh3-site-create shop shop.example.com php
sudo /opt/cwh3/bin/cwh3-site-deploy demo < build.tar.gz
sudo /opt/cwh3/bin/cwh3-site-revert demo <release>
sudo /opt/cwh3/bin/cwh3-site-command demo migrate:status
sudo /opt/cwh3/bin/cwh3-site-database demo backup
sudo /opt/cwh3/bin/cwh3-site-domains demo redirect www.demo.example.com
sudo /opt/cwh3/bin/cwh3-site-domains demo main www.demo.example.com serve demo.example.com
sudo /opt/cwh3/bin/cwh3-site-env demo show
sudo /opt/cwh3/bin/cwh3-site-inspect demo migrations
sudo /opt/cwh3/bin/cwh3-site-inspect demo site
sudo /opt/cwh3/bin/cwh3-site-logs demo 50
sudo /opt/cwh3/bin/cwh3-site-logs shop files
sudo /opt/cwh3/bin/cwh3-site-logs shop file php-fpm.log 10000
sudo /opt/cwh3/bin/cwh3-site-queue demo status
sudo /opt/cwh3/bin/cwh3-site-realtime demo status
sudo /opt/cwh3/bin/cwh3-site-remove demo status
sudo /opt/cwh3/bin/cwh3-site-remove demo offline
sudo /opt/cwh3/bin/cwh3-site-schedule demo on
sudo /opt/cwh3/bin/cwh3-site-schedule demo output
sudo /opt/cwh3/bin/cwh3-site-caddy-refresh
sudo /opt/cwh3/bin/cwh3-php-restart
```

## Trying the script in a container

`CWH3_CONTAINER_TEST=1` skips swap and the firewall, which a container can't set up. Use it only in a container with systemd running, never on a server.
