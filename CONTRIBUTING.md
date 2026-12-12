# Contributing

CWH3 Cloud is open source so you can read it, download it and run it yourself, but
it is early and **not accepting outside contributions yet**. Pull requests are limited
to collaborators. You are welcome to fork it under the [MIT license](LICENSE).

To report a security problem, see [SECURITY.md](SECURITY.md).

The rest of this file is for collaborators.

## Never commit secrets

This repository is **public**. Never commit secrets: API keys, tokens, passwords,
`.env` files, private keys, server hostnames or IP addresses, or personal email
addresses. Put documented defaults in `.env.example` with placeholder values.

## Secret scanning

Every commit and push is checked with [gitleaks](https://github.com/gitleaks/gitleaks)
using the rules in `.gitleaks.toml`.

- **Locally**: install the git hooks once per clone.

  ```sh
  pip install pre-commit
  pre-commit install
  ```

  This scans staged changes before each commit and the full history before each
  push. The first run downloads Go and builds gitleaks, so it takes a minute.

- **In CI**: the `Secret scan` workflow runs on every push and pull request and
  fails if anything is found.

To scan by hand: `pre-commit run --all-files` or `gitleaks git --redact --verbose`.

If a finding is a false positive, add a narrow allowlist entry to `.gitleaks.toml`
(or a `gitleaks:allow` comment on the line) and explain why in the PR. If a real
secret was committed, rotate it first. Removing it from history is not enough once
it has been pushed.
