# Postgres runs on the Shared Server, not RDS

Each Site gets its own Postgres database and role on the Shared Server, with a nightly `pg_dump` to S3. The cheapest RDS instance would cost about as much again as the server itself, only to manage backups that a timer covers at this scale. Postgres is also Laravel Rust's default database. A Site that is Split Off can move its database to RDS at that point.
