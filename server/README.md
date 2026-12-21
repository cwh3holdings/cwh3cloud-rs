# Shared Server setup

`bootstrap.sh` turns a fresh Ubuntu 24.04 server into the Shared Server and installs the Console. It installs every pending update, then Postgres 16, Caddy (from Caddy's own repo, with automatic HTTPS), 2 GB of swap and the `ufw` firewall. It hardens the server: SSH takes keys only and refuses root, the kernel's network settings are tightened, and security updates install daily, with an automatic reboot at 10:00 UTC (2 or 3 AM Pacific) when a kernel update needs one. If PHP is already installed, it is upgraded, since an old PHP is a security hole; nothing on the server uses it. Then it downloads the newest Console Build from this repo's GitHub releases, checks its SHA-256, and runs it as the `console` user under systemd. Nothing is compiled on the server ([ADR-0007](../docs/adr/0007-sites-are-built-in-github-actions.md)).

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

6. Next it offers to add an AWS access key, optional, so the Console can add each Domain's A record in Route 53 and set up a Site's Storage, Email and CDN for you. It prints a block to paste into AWS CloudShell, which creates an IAM user named after the Console's domain (`cwh3-console-<domain>`, so two Consoles in one AWS account never share one) with four customer managed policies of the same name plus `-route53`, `-storage`, `-email` and `-cdn` (managed rather than inline, because IAM allows a user only 2,048 characters of inline policy in total), and running it again updates them in place: [`iam/console-route53.json`](iam/console-route53.json) (it can only add A records), [`iam/console-storage.json`](iam/console-storage.json) (it can only make Site buckets and Site IAM users, and only under the [`iam/site-boundary.json`](iam/site-boundary.json) boundary, which the block creates if your account doesn't have it yet) and [`iam/console-email.json`](iam/console-email.json) (it can only add a Site's domains to Amazon SES and their DKIM records to Route 53) and [`iam/console-cdn.json`](iam/console-cdn.json) (it can only ask for free certificates, create CloudFront distributions without changing or removing any, let one read a Site bucket's public folder and add the CDN's records to Route 53), then prints its key. The block sits between two dashed lines and the script gives CloudShell's address. Give the script the AccessKeyId and SecretAccessKey (the secret isn't shown as you paste it). Type `skip` to skip (pressing Enter alone only repeats what to do, so a stray Enter never skips the step); you can add the key later on the Console's own Environment page or with `sudo cwh3-update`. Without a key the Console tells you which DNS records to add yourself, and Storage, Email and CDN stay off.
   The same CloudShell block also sets up the nightly database backups in S3, by running [`iam/backups-setup.sh`](iam/backups-setup.sh), so you never make a bucket by hand. It creates a private bucket named `cwh3cloud-backups-<account>-<domain>`, labeled `cwh3-console=<domain>`, that deletes each backup 30 days after it was taken, and an IAM user `cwh3-backup-<domain>` with [`iam/backup-user.json`](iam/backup-user.json), which can add and read backups but not delete them. The bucket's policy, [`iam/backups-bucket.json`](iam/backups-bucket.json), refuses any upload from that user that would replace an existing backup. If the bucket or user already exists and isn't labeled for this Console, the block stops and changes nothing. It prints a second key, the Backup key, which the script asks for after the Console's. The script checks it can add a file to the bucket and can't replace it, then saves it for root only in `/etc/cwh3/backup-aws/` and the bucket's name in `/etc/cwh3/backups.conf`. The Console's own key can't touch the bucket. If the Console already has its key, bootstrap shows only the backup part. Type `skip` to skip; the backups then stay on the server, and `sudo cwh3-update` offers this step again. S3 charges a little each month for what is stored.
7. Open `https://console.example.com`, sign in, and set up two-factor sign-in with an authenticator app. The Console requires it.
8. Connect the Console to GitHub, which it needs to deploy Sites and hear about each push. In the Console, open **Shared Server → GitHub App** (`/server/github`) and press **Create GitHub App**. GitHub opens with the App already filled in (it can only read code, gets push events and isn't public), so press its Create button, changing the name first if GitHub says it's taken. A private App can only be installed on the account or organization that owns it, so if your repos belong to an organization, enter that organization on the Console's page first. The page checks the name with GitHub as you type and won't go on until GitHub confirms it's an organization. GitHub sends you back, the Console saves the App's client ID, private key and webhook secret in its `.env` and restarts, and GitHub asks where to install the App: choose each Site's repo. The Console doesn't need the App to update itself, because this repo is public: when a newer Console Build is out, the Dashboard offers **Update now**. If your account owns this repo, install the App on it too, and the Console updates itself right after each push. Until then, bootstrap ends by printing these steps.

When the updates include a new kernel (a fresh Lightsail image usually needs one, such as the fix for CVE-2026-98432), the script reboots the server one minute after it finishes, which closes your SSH session. Everything starts again on its own. Pass `--no-reboot` to reboot yourself later.

The SSH hardening keeps Lightsail's browser SSH working: it signs in as `ubuntu` with a certificate trusted through `/etc/ssh/lightsail_instance_ca.pub`, which key-only logins allow, and the script checks this before applying the settings. If your SSH user has no key in `~/.ssh/authorized_keys`, the script leaves password logins on and prints a warning.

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
/opt/cwh3/bin/cwh3-site-*         root scripts the Console may run through sudo
/etc/sudoers.d/cwh3-console       allows only those scripts
/etc/caddy/Caddyfile, /etc/caddy/sites/console.caddy   the Caddyfile's on_demand_tls block asks the Console before a Site's Domain gets a certificate
/var/log/caddy/<site>.log         each Site's requests as Caddy logs them, one JSON line each
```

The Console listens on `127.0.0.1:8001` only, and Caddy proxies the Console's domain to it. It connects to its own Postgres database over the Unix socket with peer authentication, so it has no database password. Logs are in the journal: `journalctl -u cwh3-console` and `journalctl -u cwh3-console-worker` for background jobs such as Deployments.

A Site's Domains get their HTTPS certificates on demand, at the first visit, and only once the Console confirms the Domain's DNS points at this server, so a Site can be created before its DNS is set. On a server set up before this, the Caddyfile gets its `on_demand_tls` block at the next Console update. When a Domain gets no certificate, its Certificate page in the Console (the badge next to it on the Domains page) shows why.

Each Site's Caddy file is written from one template (`write_site_caddy` in `lib/cwh3-site.sh`). Whenever the Console deploys a new Build of itself, and on every run of `bootstrap.sh` (so `sudo cwh3-update` and the Updates page too), `cwh3-site-caddy-refresh` rewrites every Site's Caddy file from that template, keeping its Domains, so a Site created before a change to the template (such as logging its requests) gets the change without anyone touching it. Caddy checks the whole config first; if it rejects it, every file is put back and Caddy keeps running as it was. A file the Console didn't write is left alone, and the script names it.

Each Site gets its own port from 8101, its own service `cwh3-site-<name>`, and its own Caddy file. You can run the scripts by hand as root:

```
sudo /opt/cwh3/bin/cwh3-site-create demo demo.example.com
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
sudo /opt/cwh3/bin/cwh3-site-queue demo status
sudo /opt/cwh3/bin/cwh3-site-schedule demo on
sudo /opt/cwh3/bin/cwh3-site-caddy-refresh
```

## Trying the script in a container

`CWH3_CONTAINER_TEST=1` skips swap and the firewall, which a container can't set up. Use it only in a container with systemd running, never on a server.
