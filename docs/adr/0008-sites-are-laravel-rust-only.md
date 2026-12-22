# Sites are Laravel Rust apps only

Superseded by [ADR-0009](0009-sites-can-be-laravel-rust-or-php.md), which lets PHP Sites run beside Rust Sites.

This cloud hosts Laravel Rust apps and nothing else, not Laravel PHP apps. Supporting both would put PHP-FPM, Composer and Node.js on a 1 GB server and double the deploy paths to test. Laravel PHP apps are better served by hosting built for them.

## Consequences

- The server scripts assume a Site is a single binary with `public/`, `resources/views/` and `storage/` beside it, as Laravel Rust's deployment guide describes.
- Laravel Rust is in beta (0.x). Sites and the Console pin an exact framework version and upgrade it on purpose, one PR at a time.
