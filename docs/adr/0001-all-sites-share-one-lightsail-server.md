# All Sites share one Lightsail server behind Caddy

Cost is the overriding concern: there will be many Sites with very little traffic. So every Site runs on one Lightsail server, starting on the $7/mo plan (1 GB RAM), rather than EC2 or one server per Site. Caddy on that server routes each Domain to its Site by hostname and handles TLS automatically, instead of one AWS load balancer per Domain. Each Site is its own Linux user running its own binary under systemd, with its own environment; Caddy reaches it over a Unix socket that only Caddy and the Site can open.

## Consequences

- The Shared Server is a single point of failure.
- A Laravel Rust Site stays in memory while it runs (about 16 MB at 50 requests a second in Laravel's own benchmark), unlike PHP-FPM `ondemand`, which drops to zero when idle. 1 GB still fits many quiet Sites, because nothing is compiled on the server (ADR-0007).
- Lightsail can't use IAM instance roles, so AWS access uses stored access keys (ADR-0003).
- A Site that gets real traffic is Split Off to dedicated infrastructure.
