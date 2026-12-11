# The Shared Server is rebuilt, not backed up

We don't take Lightsail snapshots of the Shared Server. Instead, nothing that matters lives only on it: databases are dumped to S3 nightly, uploaded files live in S3, Builds live on GitHub, and the provisioning scripts must be able to rebuild the whole server, every Site included, from scratch. This saves the snapshot cost and keeps the provisioning tooling complete. The same rebuild is how we move to a new OS release.

## Consequences

- Any change made by hand on the server that isn't in the provisioning scripts is lost on the next rebuild.
- Recovery means a rebuild plus restoring the latest nightly dumps, so up to a day of database writes can be lost.
