# cwh3cloud-rs

An open source cloud for running [Laravel Rust](https://laravel.com/rust) apps on one small AWS Lightsail server: many quiet apps, one $7/month box, with Postgres, HTTPS, queues, scheduled tasks, S3 storage, a CDN and email for each app.

It is early. The design is in [docs/infrastructure.md](docs/infrastructure.md), the decisions behind it in [docs/adr](docs/adr), and the terms in [GLOSSARY.md](GLOSSARY.md).

## Set up a server

Follow [server/README.md](server/README.md): create a Lightsail instance, point a domain at it and run `server/bootstrap.sh`.

## Contributing

Outside contributions aren't accepted yet; you're welcome to fork it under the MIT
license. Collaborators: read [CONTRIBUTING.md](CONTRIBUTING.md) and install the
secret-scanning hooks before your first commit.
