# shellcheck shell=bash disable=SC2034
# Shared helpers for the Site scripts in server/bin. Sourced, never run.
# These scripts run as root through sudo (docs/adr/0006), so everything a
# caller passes in is checked here before it is used.

SITES_CONF_DIR=/etc/cwh3/sites
CADDY_SITES_DIR=/etc/caddy/sites
SITE_PORT_MIN=8101
SITE_PORT_MAX=8999
RELEASES_KEPT=5

# The Console is a Site too, but bootstrap.sh installs it, so it has its own
# user, service and port. Keep these in step with bootstrap.sh.
CONSOLE_USER=console
CONSOLE_HOME=/home/console
CONSOLE_PORT=8001
CONSOLE_UNITS=(cwh3-console.service cwh3-console-worker.service)

# die MESSAGE [EXIT_CODE]
die() {
	echo "$1" >&2
	exit "${2:-1}"
}

require_root() {
	[[ $EUID -eq 0 ]] || die "Run this as root."
}

# A Site name becomes a Linux user, a Postgres role and database, and part of a
# systemd unit name, so it stays short and plain.
check_site_name() {
	[[ "$1" =~ ^[a-z][a-z0-9_]{1,30}$ ]] ||
		die "A Site name is 2-31 characters: lowercase letters, digits and _, starting with a letter." 65
	case "$1" in
	root | postgres | caddy | www-data | ubuntu | admin | console | cwh3 | nobody)
		die "'$1' is reserved." 65
		;;
	esac
}

check_domain() {
	[[ "$1" =~ ^([a-z0-9]([a-z0-9-]*[a-z0-9])?\.)+[a-z]{2,}$ ]] || die "Not a valid domain: $1" 65
}

# Loads /etc/cwh3/sites/NAME.conf, which only cwh3-site-create writes, so a
# Site the scripts didn't create can't be deployed or reverted.
load_site() {
	local conf="$SITES_CONF_DIR/$1.conf"
	[[ -f "$conf" ]] || die "There is no Site called '$1'." 65
	SITE_NAME="$1"
	SITE_HOME="/home/$1"
	SITE_PORT=$(sed -n 's/^SITE_PORT=\([0-9]*\)$/\1/p' "$conf")
	SITE_DOMAIN=$(sed -n 's/^SITE_DOMAIN=\(.*\)$/\1/p' "$conf")
	SITE_UNIT="cwh3-site-$1.service"
	[[ -n "$SITE_PORT" && -n "$SITE_DOMAIN" ]] || die "$conf is incomplete." 1
}

# Waits up to 30 seconds for the Site to answer /up on its port.
wait_until_up() {
	local port="$1"
	for _ in $(seq 1 30); do
		if curl -fs -o /dev/null --max-time 2 "http://127.0.0.1:$port/up" 2>/dev/null; then
			return 0
		fi
		sleep 1
	done
	return 1
}

# Points `current` at a Release in one rename, so there is never a moment with
# no `current`.
switch_current() {
	local home="$1" release="$2" owner="$3"
	ln -sfn "releases/$release" "$home/current.new"
	chown -h "$owner:$owner" "$home/current.new"
	mv -T "$home/current.new" "$home/current"
}

current_release() {
	local target
	target=$(readlink "$1/current" 2>/dev/null) || return 0
	basename "$target"
}

# A Console Release is named after its Build: build-<12 hex>, or local-<timestamp> for one
# bootstrap.sh installed from a file.
check_console_release() {
	[[ "$1" =~ ^(build-[0-9a-f]{12}|local-[0-9]{14})$ ]] || die "Not a Console Release: $1" 65
}

# Restarts the Console a few seconds from now, outside the Console's own services, so the job
# that asked for it can record the result first. If the new Release doesn't answer /up, the
# restart switches back to PREVIOUS.
schedule_console_restart() {
	local previous="$1"
	systemd-run --quiet --collect --unit "cwh3-console-restart-$(date +%s)" --on-active=5 \
		/opt/cwh3/bin/cwh3-console-restart "$previous"
}

# Prints the name of the Caddy file (a Site's name, or "console") whose site
# addresses include DOMAIN, served or redirected. Returns 1 when none does.
domain_owner() {
	local domain="$1" file
	for file in "$CADDY_SITES_DIR"/*.caddy; do
		[[ -e "$file" ]] || continue
		if grep -E '^[^[:space:]#].*\{[[:space:]]*$' "$file" | sed 's/{[[:space:]]*$//' |
			tr ',' '\n' | tr -d ' \t' | grep -qxF "$domain"; then
			basename "$file" .caddy
			return 0
		fi
	done
	return 1
}

# write_site_caddy NAME PORT SERVED REDIRECTED
# Writes the Site's Caddy file: SERVED (space-separated, the main Domain
# first) proxy to the Site, and REDIRECTED (maybe empty) redirect to the main
# Domain, keeping the path. Caddy shows a short note until the Site runs.
write_site_caddy() {
	local name="$1" port="$2" served="$3" redirected="$4" main
	main="${served%% *}"
	install -d -m 755 "$CADDY_SITES_DIR"
	{
		cat <<CADDY
${served// /, } {
	encode zstd gzip
	reverse_proxy 127.0.0.1:$port
	handle_errors 502 503 {
		respond "$name isn't running. Deploy it from the Console." 503
	}
	header {
		Strict-Transport-Security "max-age=31536000"
		X-Content-Type-Options nosniff
		Referrer-Policy strict-origin-when-cross-origin
	}
}
CADDY
		if [[ -n "$redirected" ]]; then
			cat <<CADDY

${redirected// /, } {
	redir https://$main{uri} permanent
}
CADDY
		fi
	} >"$CADDY_SITES_DIR/$name.caddy.new"
	mv "$CADDY_SITES_DIR/$name.caddy.new" "$CADDY_SITES_DIR/$name.caddy"
}
