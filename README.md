# cwh3cloud-rs

An open source cloud for running [Laravel](https://laravel.com) apps, written in [Laravel Rust](https://laravel.com/rust) or in PHP, on one small AWS Lightsail server: many quiet apps, one $7/month box, with Postgres, HTTPS, queues, scheduled tasks, S3 storage, a CDN and email for each app.

It is early. The design is in [docs/infrastructure.md](docs/infrastructure.md), the decisions behind it in [docs/adr](docs/adr), and the terms in [GLOSSARY.md](GLOSSARY.md).

## Only host apps you trust

This is for running your own apps, or apps from people you trust. It isn't a platform for hosting other people's apps, and it isn't hardened against abuse.

- **Sites share one server.** Each has its own Linux user, database and memory limit, which keeps honest apps out of each other's way. That isn't a security boundary against someone who deploys hostile code.
- **It all runs in your AWS account.** Whatever a Site does, such as sending spam, serving illegal content or using a lot of bandwidth, lands on your bill and your account's standing with AWS.

Don't offer it as public hosting or let strangers deploy to it.

## Set up a server

Follow [server/README.md](server/README.md): create a Lightsail instance, point a domain at it and run `server/bootstrap.sh`.

## Put an app on it

Your server comes with a skill that teaches Claude how to get a Laravel Rust or Laravel PHP app ready, including adding the GitHub Actions workflow that builds it.

1. In the app's repo, ask Claude: "Install the skill from `https://<your Console's domain>/skills` and set this app up as a Site." Merge what it changes, so GitHub Actions makes the first Build.
2. Create the Site in the Console, which finds out from the repo which kind of app it is, and deploy it.

Not using Claude? Follow [the skill](templates/skills/cwh3-cloud-rust-site-setup/SKILL.md) yourself. It's plain Markdown, and says which workflow to copy and what else the repo needs.

## Contributing

Outside contributions aren't accepted yet; you're welcome to fork it under the MIT
license. Collaborators: read [CONTRIBUTING.md](CONTRIBUTING.md) and install the
secret-scanning hooks before your first commit.
