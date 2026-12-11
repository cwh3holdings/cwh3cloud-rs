# The Console gets root only through whitelisted scripts

The Console has to create Linux users, systemd units and Caddy entries, which needs root, and it runs on the same Shared Server it manages. It runs as its own unprivileged user and may only call a fixed set of our provisioning scripts through `sudo`. Every script checks its own arguments. A bug or compromise in the Console can then do only what those scripts allow, not run arbitrary commands as root.
