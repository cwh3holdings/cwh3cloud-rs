# Sites can be Laravel Rust or Laravel PHP apps

Supersedes [ADR-0008](0008-sites-are-laravel-rust-only.md). Running two separate clouds, one for Laravel Rust apps and one for Laravel PHP apps, means two Consoles and two sets of server scripts to keep in step. So one Console, written in Laravel Rust, hosts both kinds of Site on the same Shared Server. It is being built in steps; [docs/infrastructure.md](../infrastructure.md) says which parts exist.

ADR-0008 turned PHP down because PHP-FPM, Composer and Node.js would crowd a 1 GB server. Measured on 2026-12-21 (a fresh Laravel 13 app and a real Livewire app, PHP 8.3 and 8.5, with Postgres 16), only the build part holds up:

- A quiet PHP Site costs about 30 MB: its own PHP-FPM master and its compiled code in OPcache. Its PHP processes stop 10 seconds after the last request.
- A busy PHP Site adds about 65 MB while busy: about 13 MB for five requests at once, about 16 MB for their Postgres connections (Laravel PHP opens one per request) and about 35 MB for its queue worker.
- `composer install` for the Livewire app peaked at about 890 MB and `npm ci` at about 610 MB, more than the server had free.

With about 500 MB free beside three Rust Sites, that leaves room for about six quiet PHP Sites when no more than two are busy at once.

## How PHP Sites run

- **Built in GitHub Actions**, like Rust Sites ([ADR-0007](0007-sites-are-built-in-github-actions.md)): the Build holds the app with its `vendor/` folder and built frontend assets. The server runs PHP but has no Composer or Node.js for building, and never builds anything.
- **One PHP-FPM service per Site**, run as the Site's own user with a 192 MB memory limit like a Rust Site's service, and starting PHP processes only when requests arrive. One shared PHP-FPM for every Site would save about 8 MB per Site, but systemd can't cap one pool inside it, so one heavy app could push the whole server into swap.
- **PHP 8.5**, the one version every PHP Site shares.
- **Queues**: a Laravel queue worker loads one app's code, `.env` and database, so it can only run that app's jobs. Every Site keeps its own worker. One small watcher for all Sites starts a Site's worker when a job is due, and the worker stops itself when idle, so a quiet Site's queue uses no memory.

## Consequences

- Each Site has a kind, Rust or PHP, read from its repo when it is created. Deployments, Reverts, Commands, the queue and the scheduler each run the right program for that kind (the Site's binary, or `php artisan`).
- Caddy reaches a PHP Site through its PHP-FPM socket instead of a local port. The Site still has a local port, where Caddy answers for it, so health checks work the same for both kinds.
- Bootstrap installs PHP 8.5 and its extensions, about 100 MB of disk, even before any PHP Site exists.
- A PHP Site's Deployment can't run `composer install` on the server, so a Site repo needs the PHP workflow from this repo's Site template.
