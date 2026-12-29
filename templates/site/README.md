# Site template

Copy these files into a Laravel Rust app so CWH3 Cloud can deploy it. For a Laravel PHP app, use [templates/site-php](../site-php).

- `.github/workflows/build.yml` builds the app on every push to `main` and attaches `site-build.tar.gz` to a GitHub release named `build-<commit>`, whose notes name the branch. The Console deploys a Site only from Builds of the Site's own branch, so if a Site deploys from another branch, such as `staging`, add it to the workflow's `branches` list.
- `.github/workflows/cwh3-security-updates.yml` has GitHub look every day for packages with known security holes and prepare the update on a branch, `cwh3-security-updates/<branch>`. The Site's Security updates page in the Console says when there is one to merge. Its steps are in [update-packages.yml](../../.github/workflows/update-packages.yml).

The app needs:

- A `/up` route that returns 200. The Laravel Rust starter has one. A Deployment waits for it before it goes live.
- Migrations that run with `./app migrate --force`.
- No `.env` in the repo. CWH3 Cloud writes the Site's `.env` on the server, with `APP_KEY`, `SERVER_PORT` and `DATABASE_URL`.
- For Storage, the `s3` feature of `laravel-rust` (`cargo add laravel-rust --features s3`). Setting up Storage in the Console writes `FILESYSTEM_DISK=s3`, `AWS_BUCKET` and the Site's own AWS key into its `.env`; use `storage::temporary_url` and `storage::temporary_upload_url` so files go straight between the browser and the bucket.
- For Email, the `ses` feature of `laravel-rust` (`cargo add laravel-rust --features ses`). Setting up Email in the Console writes `MAIL_MAILER=ses`, `MAIL_FROM_ADDRESS`, `MAIL_FROM_DOMAINS` and the Site's own AWS key into its `.env`. The Site may send from any address at the domains in `MAIL_FROM_DOMAINS`. A new AWS account starts in SES's sandbox, where email only reaches addresses verified in SES until AWS moves it out.

A Build is a `.tar.gz` holding `app` (the binary), `public/`, `resources/views/` and `build.json`. The Shared Server refuses a Build with symlinks, `.env` files or keys in it.

A Claude session in the app's repo can learn all this from the `cwh3-cloud-rust-site-setup` skill: ask it to install the skills from the Console's `/skills` page.
