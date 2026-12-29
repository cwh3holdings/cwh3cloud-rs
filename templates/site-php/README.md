# PHP Site template

Copy these files into a Laravel (PHP) app so CWH3 Cloud can build it. For a Laravel Rust app, use [templates/site](../site). How the Shared Server runs PHP Sites is in [ADR-0009](../../docs/adr/0009-sites-can-be-laravel-rust-or-php.md).

- `.github/workflows/build.yml` builds the app on every push to `main` and attaches `site-build.tar.gz` to a GitHub release named `build-<commit>`, whose notes name the branch. The Console deploys a Site only from Builds of the Site's own branch, so if a Site deploys from another branch, such as `staging`, add it to the workflow's `branches` list. The steps themselves are in [build-php-site.yml](../../.github/workflows/build-php-site.yml) in this repo, which the file calls, so fixes reach every Site. Copy that file's steps instead if you'd rather keep your own.
- `.github/workflows/cwh3-security-updates.yml` has GitHub look every day for packages with known security holes and prepare the update on a branch, `cwh3-security-updates/<branch>`. The Site's Security updates page in the Console says when there is one to merge. Its steps are in [update-packages.yml](../../.github/workflows/update-packages.yml).

The app needs:

- `public/`, `artisan` and `composer.json` at the top of the repo, and `composer.lock` committed. If `package.json` has a `build` script, commit `package-lock.json` too. An API with no frontend needs no `package.json`.
- PHP 8.5 and only the extensions in that file's `extensions` list, which are the ones the Shared Server will have. The Build fails if a package needs another.
- To start without a `.env` or a database, because Composer runs `php artisan package:discover` while building. Don't query the database in a service provider.
- The health page at `/up`, which new Laravel apps have (`health: '/up'` in `bootstrap/app.php`). A Release whose `/up` fails with a server error doesn't go live. Without the page the app still deploys, but the Console shows it as not answering.
- Every `env()` call inside `config/`, because the server caches the config.
- No `.env`, private keys or live credentials in the repo, and no hidden files, database dumps, backups, logs or `phpinfo()` in `public/`. The workflow lists any it finds and publishes nothing.
- No PHP package with a known high or critical security hole. To accept one that has no fix yet, list its ID under `config.audit.ignore` in `composer.json`.

Vite writes the settings whose names start with `VITE_` into the frontend while it builds, and the Site's `.env` is only on the server. Add the ones the app needs in the repo on GitHub, under Settings > Secrets and variables > Actions > Variables. Anyone who visits the Site can read them, so never put a secret there. After changing one, push a new commit: a commit that already has a Build keeps it.

A Claude session in the app's repo can learn the rest, such as how the queue, the scheduler, Storage and Email work, from the `cwh3-cloud-rust-site-setup` skill, which covers both kinds of Site: ask it to install the skills from the Console's `/skills` page.

## What a Build holds

`site-build.tar.gz` and its `site-build.tar.gz.sha256`. Inside, at the top level:

- The committed files, as `git archive` gives them, so anything marked `export-ignore` in `.gitattributes` is left out.
- `vendor/`, without the dev packages, and `public/build/`.
- `build.json`: `{"commit": "<full commit>", "built_at": "<UTC time>", "kind": "php"}`.

It never holds `storage/`, `node_modules/`, `.env`, a cached config, or links (the workflow puts a copy of what a link points to in its place). `vendor/` may hold `.env.example` and certificate files that belong to packages.

So a Deployment links the Site's `storage/` and `.env` into the unpacked Release, then runs `php artisan migrate --force`, `php artisan optimize` and, when `public/storage` is missing, `php artisan storage:link`.
