# CWH3 Cloud (Rust)

A small, cheap cloud that hosts many low-traffic Laravel apps, [Laravel Rust](https://laravel.com/rust) or Laravel PHP, on one server, and the Console that manages them.

## Language

**Site**:
One Laravel app, either a Rust Site (Laravel Rust) or a PHP Site (Laravel PHP), together with its own database, its own environment and one or more Domains. The unit everything else is created, isolated and billed around.
_Avoid_: App, project, tenant, instance

**Domain**:
A hostname that points at exactly one Site. It either serves the Site or redirects to the Site's main Domain (its first), such as example.com redirecting to www.example.com.
_Avoid_: URL, host, vhost

**Shared Server**:
The single machine that hosts every Site that hasn't been Split Off.
_Avoid_: Box, instance, host

**Server Update**:
Bringing the Shared Server's own setup (the server scripts, the Console's sudo rules and the services) up to date with the latest release of this repo, by re-running bootstrap from it. Doesn't touch any Site's code.
_Avoid_: Upgrade, provisioning, re-bootstrap

**Ubuntu Update**:
Installing the Ubuntu package updates waiting on the Shared Server, from the Install updates button. It also updates the AWS CLI, which comes from outside Ubuntu, when the server's daily check finds a new release. Ubuntu installs its security updates by itself once a day; its other updates, and the AWS CLI, wait for an Ubuntu Update. Separate from a Server Update.
_Avoid_: OS upgrade, apt upgrade, patching

**Security Update**:
A newer version of a package a Site uses, which closes a known security hole. The Console watches for them and warns; GitHub prepares them on a branch, and the owner merges it. Separate from an Ubuntu Update, which is about the server.
_Avoid_: patch, dependency bump

**Split Off**:
To move a Site that has outgrown the Shared Server onto its own dedicated infrastructure.
_Avoid_: Migrate, promote, graduate

**Console**:
The Site that manages the cloud itself: creating Sites, Domains and their resources. It runs on the Shared Server like any other Site.
_Avoid_: Admin, dashboard, control panel, infra site

**Service**:
An optional capability attached to a Site: Queue, Scheduler, Realtime, Storage, CDN or Email. Storage, CDN and Email use AWS; Queue, Scheduler and Realtime run on the Shared Server.
_Avoid_: Add-on, resource, integration

**Server Package**:
Optional software, such as Node.js or FFmpeg, installed once on the Shared Server from the Console's Packages page so that every Site can run it. None is installed until it is added. Unlike a Service, it belongs to the server, not to one Site.
_Avoid_: Add-on, extension, dependency

### Shipping code

**Build**:
What a Site's GitHub Actions workflow makes from one commit and attaches to a GitHub release: the compiled binary for a Rust Site, or the app with its installed dependencies for a PHP Site, plus frontend assets. The Shared Server never builds anything.
_Avoid_: Artifact, package, image

**Deployment**:
One press of Deploy that puts a specific commit's Build live on a Site. Exactly one Deployment per Site is live at a time. In the Console, deploying and releasing are the same thing: the Console only ever talks about Deployments.
_Avoid_: Push, release, ship

**Release**:
Internal name, used only in the server scripts and code, for the unpacked Build that a successful Deployment leaves on the Shared Server. The last 5 are kept so a Revert can switch back to one. Never shown in the Console; say Deployment there.
_Avoid_: Version, tag (and in the Console, Release itself)

**Revert**:
Making an earlier Deployment live again by switching back to the Release it left on the server and restarting the Site, without downloading or rebuilding anything.
_Avoid_: Rollback, undo

### Moving a Site

**Move Code**:
A code, made on a Site's page in the Console it is on now and shown there once, that lets another server's Console ask for that Site. It works once and for one hour, only from the same AWS account, and that other server still has to be approved before it can read anything.
_Avoid_: Transfer key, migration token

**Trial Copy**:
A copy of a Site on the server it is moving to, made to see that it works there. The Site itself keeps running where it is, and visitors never reach the copy.
_Avoid_: staging, clone

**Switch over**:
To make a Site's copy on the new server the real one: the Site is paused, copied one last time, and its Domains are pointed at the new server.
_Avoid_: cut over, migrate

### Running things on a Site

**Command**:
One of the Site binary's own commands (such as `users:create`) run from the Console, as the Site's own Linux user. It can't ask questions, so it takes its input as arguments and options.
_Avoid_: Job, task, script

### Agents

**Agent Token**:
A token, created on a Site's Agent access page and shown once, that lets a coding agent working on that Site's repo read the Site's state from the Console's MCP server (`/mcp`). It belongs to one Site and only reads.
_Avoid_: API key, MCP key, access token
