# Sites are built in GitHub Actions, and the Console deploys the Build

A release build of Laravel Rust alone took 7 min 52 s and about 2.5 GB of memory on a 4-core machine (measured 2026-12-11). The Shared Server has 1 GB and burstable CPU, so it can't compile Sites. Each Site's repo instead has a GitHub Actions workflow that compiles the binary, builds the frontend assets, runs `cargo audit`, and attaches the result to a GitHub release.

Deployments are still started from the Console (a Deploy button, optionally triggered on push). The Console reads repos and downloads Builds through a GitHub App, so there are no per-repo SSH or deploy keys and the server never holds a GitHub token with write access. A Deployment unpacks the Build into a new Release, runs `migrate --force` with the new binary, switches `current` and restarts the Site's service. Reverts switch back to one of the last five Releases on disk.

## Consequences

- No Rust toolchain, Node.js or compiler builds anything on the Shared Server, and it needs swap only as a safety margin. (Node.js can be added later as an optional Server Package for Sites to run, not to build.)
- A Site can't be deployed until its workflow has finished. Private repos use the GitHub account's Actions minutes; public repos build free.
- A Revert doesn't undo database migrations.
- The Console itself ships the same way: this repo's workflow builds it, and bootstrap installs the Build.
