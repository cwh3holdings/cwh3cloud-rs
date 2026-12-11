# CWH3 Cloud (Rust)

This repo will hold the Console (a Laravel Rust app) and the Shared Server provisioning scripts (`server/`). Read [docs/infrastructure.md](docs/infrastructure.md) and [GLOSSARY.md](GLOSSARY.md) before changing anything, and use the glossary's terms (Site, Domain, Shared Server, Console, Service, Build, Deployment, Release, Revert).

- This repo is **public**. Never commit secrets, real hostnames or IP addresses, AWS account IDs or personal email addresses. Use `example.com` and placeholders. Run the secret scan before every commit and push (see CONTRIBUTING.md).
- Laravel Rust is in beta. Pin an exact `laravel-rust` version and upgrade it in its own PR.
- Nothing is compiled on the Shared Server. Builds happen in GitHub Actions (docs/adr/0007).
- The Console runs as an unprivileged user and gets root only through the whitelisted scripts in `server/bin` (docs/adr/0006).
