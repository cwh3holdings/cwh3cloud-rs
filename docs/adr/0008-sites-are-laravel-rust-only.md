# Sites are Laravel Rust apps only

This cloud hosts Laravel Rust apps and nothing else. Laravel PHP apps stay on CWH3 Cloud, the PHP version of this project. Supporting both would put PHP-FPM, Composer and Node.js back on a 1 GB server and double the deploy paths to test, for no gain: each new project picks one cloud or the other.

## Consequences

- The server scripts assume a Site is a single binary with `public/`, `resources/views/` and `storage/` beside it, as Laravel Rust's deployment guide describes.
- Laravel Rust is in beta (0.x). Sites and the Console pin an exact framework version and upgrade it on purpose, one PR at a time.
