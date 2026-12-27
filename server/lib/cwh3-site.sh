# shellcheck shell=bash disable=SC2034
# Shared helpers for the Site scripts in server/bin. Sourced, never run.
# These scripts run as root through sudo (docs/adr/0006), so everything a
# caller passes in is checked here before it is used.

SITES_CONF_DIR=/etc/cwh3/sites
CADDYFILE=/etc/caddy/Caddyfile
CADDY_SITES_DIR=/etc/caddy/sites
SITE_PORT_MIN=8101
SITE_PORT_MAX=8999
RELEASES_KEPT=5

# The one PHP version every PHP Site runs (docs/adr/0009). bootstrap.sh installs
# it; keep this in step with PHP_VERSION there.
PHP_VERSION=8.5
PHP_FPM_CONF_DIR=/etc/cwh3/php-fpm
# What a PHP Site serves until its first Deployment. It sorts before every real
# Release, so it is the first one cleaned up.
PLACEHOLDER_RELEASE=000000-placeholder

# The Console is a Site too, but bootstrap.sh installs it, so it has its own
# user, service and port. Keep these in step with bootstrap.sh.
CONSOLE_USER=console
CONSOLE_HOME=/home/console
CONSOLE_PORT=8001
CONSOLE_UNITS=(cwh3-console.service cwh3-console-worker.service)
# What bootstrap.sh was told: the Console's main Domain and more, one KEY=value a line.
CONSOLE_CONF=/etc/cwh3/console.conf

# The Realtime server: one Laravel Reverb for every Site's Realtime Service
# (cwh3-realtime-install puts it here, cwh3-site-realtime switches Sites on it).
# REALTIME_APPS holds each Site's app ID, key and secret, readable by root and
# Reverb only. REALTIME_MAX_CONNECTIONS is total_connections in
# server/reverb/config/reverb.php.
REALTIME_USER=cwh3-reverb
REALTIME_UNIT=cwh3-reverb.service
REALTIME_HOME=/opt/cwh3/reverb
REALTIME_DIR=/var/lib/cwh3/reverb
REALTIME_APPS="$REALTIME_DIR/apps.json"
REALTIME_PORT=8002
REALTIME_MAX_CONNECTIONS=900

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
	# rust or php. Sites made before PHP Sites existed have no SITE_KIND.
	SITE_KIND=$(sed -n 's/^SITE_KIND=\(rust\|php\)$/\1/p' "$conf")
	SITE_KIND="${SITE_KIND:-rust}"
	SITE_UNIT="cwh3-site-$1.service"
	SITE_WORKER_UNIT="cwh3-site-$1-worker.service"
	SITE_SCHEDULE_UNIT="cwh3-site-$1-schedule.service"
	SITE_SCHEDULE_TIMER="cwh3-site-$1-schedule.timer"
	[[ -n "$SITE_PORT" && -n "$SITE_DOMAIN" ]] || die "$conf is incomplete." 1
}

# write_site_conf NAME PORT DOMAIN KIND
# Writes /etc/cwh3/sites/NAME.conf, which load_site reads, in one rename.
write_site_conf() {
	local conf="$SITES_CONF_DIR/$1.conf"
	install -d -m 755 "$SITES_CONF_DIR"
	printf 'SITE_PORT=%s\nSITE_DOMAIN=%s\nSITE_KIND=%s\n' "$2" "$3" "$4" >"$conf.new"
	mv "$conf.new" "$conf"
}

# While a Site is offline (cwh3-site-remove NAME offline), this file says what
# was on before, and how far removing it has come.
site_offline_file() {
	echo "$SITES_CONF_DIR/$1.offline"
}

# Stops a script that would start an offline Site or change its data.
refuse_offline() {
	[[ ! -f "$(site_offline_file "$1")" ]] || die "'$1' is offline. Put it back online first." 65
}

# While this file exists the Site is in maintenance mode (cwh3-site-maintenance):
# its app runs, but visitors get a maintenance page.
site_maintenance_file() {
	echo "$SITES_CONF_DIR/$1.maintenance"
}

in_maintenance() {
	[[ -f "$(site_maintenance_file "$1")" ]]
}

# Notes whether `artisan down` or `up` left the PHP Site in maintenance mode.
# Laravel makes this file in both ways it can store that (file or cache).
note_artisan_maintenance() {
	if [[ -f "$SITE_HOME/shared/storage/framework/maintenance.php" ]]; then
		touch "$(site_maintenance_file "$SITE_NAME")"
	else
		rm -f "$(site_maintenance_file "$SITE_NAME")"
	fi
}

# What Caddy answers for an offline Site.
OFFLINE_NOTE="This site is offline."

# Where cwh3-site-remove keeps the files of a removed Site, and for how long.
REMOVED_DIR=/var/lib/cwh3/removed
REMOVED_KEPT_DAYS=30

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

# site_php UNIT DIR ARGUMENT...
# Runs PHP in the Release in DIR as the Site's user, for at most
# $SITE_PHP_TIME_LIMIT (2 minutes if unset), in the systemd scope UNIT. It gets a
# memory limit of its own, because a Deployment runs inside the Console's queue
# worker, whose limit it could otherwise use up and take the Console's jobs down.
# The scope has a description of its own because systemd logs it, and would
# otherwise log the whole command, with any password among its arguments.
site_php() {
	local unit="$1" dir="$2"
	shift 2
	(cd "$dir" && systemd-run --scope --quiet --collect --unit "$unit" \
		--description "PHP command of CWH3 Site $SITE_NAME" -p MemoryMax=512M -- \
		runuser -u "$SITE_NAME" -- env -i \
		HOME="$SITE_HOME" PATH=/usr/local/bin:/usr/bin:/bin LANG=C.UTF-8 NO_COLOR=1 \
		timeout --kill-after=10s "${SITE_PHP_TIME_LIMIT:-2m}" \
		"/usr/bin/php$PHP_VERSION" "$@" </dev/null)
}

# site_artisan DIR COMMAND [ARGUMENT...]
site_artisan() {
	local dir="$1"
	shift
	site_php "cwh3-site-$SITE_NAME-artisan-$$-$RANDOM" "$dir" artisan --no-interaction "$@"
}

# php_release_works DIR
# Asks the PHP Release in DIR for /up before it goes live, on PHP's built-in web
# server, so visitors never see a Release that only answers with errors. Returns 1
# on a server error, after printing the error the app logged. Anything else lets
# it go on: wait_for_site checks it again once it is live.
php_release_works() {
	local dir="$1" port=$((SITE_PORT + 10000)) unit="cwh3-site-$SITE_NAME-check" status=000 started
	local router=vendor/laravel/framework/src/Illuminate/Foundation/resources/server.php
	[[ -f "$dir/$router" && -z "$(ss -Hltn "sport = :$port")" ]] || return 0
	started=$(mktemp)
	# In public/, as Laravel's own `artisan serve` starts it.
	SITE_PHP_TIME_LIMIT=45s site_php "$unit" "$dir/public" -S "127.0.0.1:$port" "../$router" >/dev/null 2>&1 9>&- &
	for _ in $(seq 1 20); do
		status=$(curl -s -o /dev/null -w '%{http_code}' --max-time 20 "http://127.0.0.1:$port/up" 2>/dev/null || true)
		[[ "$status" == 000 ]] || break
		sleep 0.5
	done
	systemctl stop "$unit.scope" 2>/dev/null || true
	wait
	# In maintenance mode Laravel says 503 on every page the app doesn't exempt.
	if [[ "$status" == 5?? ]] && ! { [[ "$status" == 503 ]] && in_maintenance "$SITE_NAME"; }; then
		echo "It answers /up with a server error ($status)." >&2
		find "$SITE_HOME/shared/storage/logs" -maxdepth 1 -name 'laravel*.log' -newer "$started" \
			-exec runuser -u "$SITE_NAME" -- grep -hE '^\[[^]]+\] [a-z]+\.(ERROR|CRITICAL|ALERT|EMERGENCY)' {} + |
			tail -n 1 | cut -c1-500 >&2
		rm -f "$started"
		return 1
	fi
	rm -f "$started"
}

# A deployed PHP Site runs on the copy of its settings that `artisan optimize`
# cached, not on its .env, so a changed .env needs that copy made again. If that
# fails, artisan has already removed the old copy, and the Site reads the .env.
cache_php_config() {
	local current="$SITE_HOME/current" output
	[[ "$SITE_KIND" == php && -f "$current/artisan" ]] || return 0
	if output=$(site_artisan "$current/" config:cache 2>&1); then
		echo "Cached the Site's settings again."
	else
		echo "Caching the Site's settings failed, so it reads the .env directly until its next Deployment:" >&2
		tail -n 5 <<<"$output" >&2
	fi
}

# Makes the Site run the live Release with its current settings. A Rust Site
# restarts. A PHP Site reloads, which lets requests that are running finish; new
# ones wait for the new PHP-FPM.
reload_site() {
	if [[ "$SITE_KIND" == php ]]; then
		systemctl reload-or-restart "$SITE_UNIT" || return 1
		# The signal is only sent by now, so the old PHP-FPM could still answer.
		sleep 1
	else
		systemctl restart "$SITE_UNIT"
	fi
}

# Waits up to 30 seconds for the Site to answer, and returns 1 when it doesn't.
# A Rust Site has to answer /up with a success. The PHP Console never asked for
# /up, so a PHP app without that page still counts as up when Laravel answers.
# Three server errors in a row settle it sooner: unlike a Rust app, PHP has no
# start to wait for, and visitors would see the same errors meanwhile.
wait_for_site() {
	local status errors=0
	if [[ "$SITE_KIND" != php ]]; then
		wait_until_up "$SITE_PORT"
		return
	fi
	for _ in $(seq 1 30); do
		status=$(curl -s -o /dev/null -w '%{http_code}' --max-time 10 "http://127.0.0.1:$SITE_PORT/up" 2>/dev/null || true)
		# Laravel itself, saying that the Site is in maintenance mode.
		if [[ "$status" == 503 ]] && in_maintenance "$SITE_NAME"; then
			return 0
		fi
		case "$status" in
		2??) return 0 ;;
		3?? | 4??)
			echo "/up answers $status instead of 200, so the Console will show this Site as not answering. Laravel's health page is at /up when bootstrap/app.php has health: '/up'."
			return 0
			;;
		# Caddy's own answers while PHP-FPM is starting.
		000 | 502 | 503 | 504) errors=0 ;;
		5??)
			errors=$((errors + 1))
			((errors < 3)) || return 1
			;;
		esac
		sleep 1
	done
	return 1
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
		--timer-property=AccuracySec=1s \
		/opt/cwh3/bin/cwh3-console-restart "$previous"
}

# Where the Environment page keeps the .env versions a save replaced. Root-only,
# outside the owner's home, so a Site can't change its own history.
ENV_HISTORY_DIR=/var/lib/cwh3/env-history
ENV_HISTORY_KEEP=10
ENV_VERSION_PATTERN='^[0-9]{8}T[0-9]{6}Z(-[0-9]+)?$'
# Written when the Console's own .env was put back because the Console didn't
# start with a new one. Holds the name of the version that failed.
CONSOLE_ENV_REVERTED=/var/lib/cwh3/console-env-reverted

# Copies FILE into HISTORY as a new version, named after now (UTC), keeps the
# newest ENV_HISTORY_KEEP and prints the new version's name.
keep_env_version() {
	local file="$1" history="$2" version n=1 old
	version=$(date -u +%Y%m%dT%H%M%SZ)
	while [[ -e "$history/$version.env" ]]; do
		n=$((n + 1))
		version="$(date -u +%Y%m%dT%H%M%SZ)-$n"
	done
	install -m 0600 -o root -g root "$file" "$history/$version.env"
	find "$history" -maxdepth 1 -type f -name '*.env' -printf '%f\n' | sed 's/\.env$//' | sort -r |
		tail -n +$((ENV_HISTORY_KEEP + 1)) | while read -r old; do rm -f "$history/$old.env"; done
	echo "$version"
}

# Restarts the Console a few seconds from now, after the request that saved
# its .env has answered. If it doesn't come back, VERSION goes back.
schedule_console_env_restart() {
	local version="$1"
	systemd-run --quiet --collect --unit "cwh3-console-env-restart-$(date +%s)" --on-active=3 \
		/opt/cwh3/bin/cwh3-console-env-restart "$version"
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

# The Caddyfile's global on_demand_tls block. Before Caddy gets a Site's Domain
# a certificate, it asks the Console, which says yes only once the Domain's DNS
# points at this server. Keep in step with bootstrap.sh.
on_demand_tls_block() {
	printf '\ton_demand_tls {\n\t\task http://127.0.0.1:%s/api/caddy/ask\n\t}\n' "$CONSOLE_PORT"
}

# Adds the on_demand_tls block to a Caddyfile written before Sites waited for
# their DNS, keeping the old file if Caddy rejects the new one.
ensure_on_demand_ask() {
	grep -q '^[[:space:]]*on_demand_tls' "$CADDYFILE" && return 0
	[[ "$(head -n 1 "$CADDYFILE")" == "{" ]] ||
		die "$CADDYFILE doesn't start with Caddy's global options, so the certificate check can't be added. Run bootstrap.sh again."
	cp -p "$CADDYFILE" "$CADDYFILE.before-on-demand"
	{
		echo "{"
		on_demand_tls_block
		tail -n +2 "$CADDYFILE"
	} >"$CADDYFILE.new"
	chmod --reference="$CADDYFILE" "$CADDYFILE.new"
	mv "$CADDYFILE.new" "$CADDYFILE"
	if ! validate_caddy; then
		mv "$CADDYFILE.before-on-demand" "$CADDYFILE"
		die "Caddy rejected the certificate check in $CADDYFILE, so it's unchanged."
	fi
	rm -f "$CADDYFILE.before-on-demand"
}

# php_site_caddy_body NAME
# How Caddy serves a PHP Site: files in public/ itself, everything else through
# the Site's own PHP-FPM socket. Bots probe for /.env, /.git/config and the
# like, so hidden files are never served; /.well-known/ stays reachable (app
# links use it).
php_site_caddy_body() {
	cat <<CADDY
	root * /home/$1/current/public
	@hidden {
		path */.*
		not path /.well-known/*
	}
	respond @hidden 404
	encode zstd gzip
	php_fastcgi unix/$(php_site_socket "$1")
	file_server
CADDY
}

# realtime_caddy_route NAME
# While the Site's Realtime Service is on: sends its own Reverb paths, and no
# other Site's, to the Realtime server. They stay out of the request log, since
# a connection open for hours would look like the slowest page and the Site's
# own calls carry a signature.
realtime_caddy_route() {
	local app
	[[ -f "$REALTIME_APPS" ]] || return 0
	app=$(jq -r --arg site "$1" '.[] | select(.site == $site) | "\(.key) \(.id)"' "$REALTIME_APPS")
	[[ "$app" =~ ^([a-z0-9]+)\ ([0-9]+)$ ]] || return 0
	cat <<CADDY
	@realtime path /app/${BASH_REMATCH[1]} /apps/${BASH_REMATCH[2]}/*
	log_skip @realtime
	reverse_proxy @realtime 127.0.0.1:$REALTIME_PORT
CADDY
}

# maintenance_caddy_route NAME KIND REALTIME
# While a Rust Site is in maintenance mode: answers its visitors with a 503, as
# Laravel PHP does for its own (JSON for apps that ask for it). /up still reaches
# the app, and so do the Site's own Reverb paths, taken from REALTIME (what
# realtime_caddy_route printed), which stay connected for PHP Sites too.
maintenance_caddy_route() {
	local open
	[[ "$2" != php ]] && in_maintenance "$1" || return 0
	open=$(sed -n 's/^\t@realtime path //p' <<<"$3")
	cat <<CADDY
	@maintenance not path /up${open:+ $open}
	handle @maintenance {
		@json header Accept *application/json*
		@page not header Accept *application/json*
		header Cache-Control no-store
		header Retry-After 60
		header @json Content-Type application/json
		respond @json \`{"message":"Service Unavailable"}\` 503
		header @page Content-Type "text/html; charset=utf-8"
		respond @page \`$MAINTENANCE_PAGE\` 503
	}
CADDY
}

# Without { }, which Caddy could take for its own placeholders.
MAINTENANCE_PAGE='<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><meta name="color-scheme" content="light dark"><title>Down for maintenance</title></head><body style="margin:0;min-height:100vh;display:flex;align-items:center;justify-content:center;text-align:center;font-family:system-ui,sans-serif"><main style="padding:1.5rem"><h1 style="margin:0 0 .5rem;font-size:1.5rem">Down for maintenance</h1><p style="margin:0;opacity:.7">We will be back soon.</p></main></body></html>'

# write_site_caddy NAME PORT SERVED REDIRECTED KIND
# Writes the Site's Caddy file: SERVED (space-separated, the main Domain
# first) go to the Site, and REDIRECTED (maybe empty) redirect to the main
# Domain, keeping the path. Caddy shows a short note while the Site isn't
# running, and logs each request to /var/log/caddy/NAME.log (JSON, one per
# line), which cwh3-site-inspect reads for the Console's MCP server. Each
# Domain gets its certificate on demand, at the first HTTPS visit the Console
# allows (see on_demand_tls_block), rather than when Caddy reloads. For a Site
# that is offline, Caddy only says so, and for a Rust Site in maintenance mode it
# answers with a maintenance page.
#
# A Rust Site answers HTTP on its port itself. PHP-FPM doesn't speak HTTP, so
# for a PHP Site Caddy also answers on 127.0.0.1:PORT, which the Console and
# wait_until_up ask for /up like any other Site's.
write_site_caddy() {
	local name="$1" port="$2" served="$3" redirected="$4" kind="$5" main realtime maintenance redirect_status=permanent offline=0
	[[ ! -f "$(site_offline_file "$name")" ]] || offline=1
	main="${served%% *}"
	realtime=$(realtime_caddy_route "$name")
	realtime="${realtime:+$realtime$'\n'}"
	maintenance=$(maintenance_caddy_route "$name" "$kind" "$realtime")
	maintenance="${maintenance:+$maintenance$'\n'}"
	ensure_on_demand_ask
	install -d -m 755 "$CADDY_SITES_DIR"
	{
		if ((offline)); then
			cat <<CADDY
${served// /, } {
	tls {
		on_demand
	}
	header Cache-Control no-store
	respond "$OFFLINE_NOTE" 503
	log {
		output file /var/log/caddy/$name.log
	}
}
CADDY
		elif [[ "$kind" == php ]]; then
			# As the PHP Console does: a redirected POST stays a POST, and the
			# app's own headers are left alone.
			redirect_status=308
			cat <<CADDY
${served// /, } {
	tls {
		on_demand
	}
$realtime$(php_site_caddy_body "$name")
	log {
		output file /var/log/caddy/$name.log
	}
	handle_errors 502 503 {
		respond "$name isn't running. Check it in the Console." 503
	}
}
CADDY
		else
			cat <<CADDY
${served// /, } {
	tls {
		on_demand
	}
$realtime$maintenance	encode zstd gzip
	reverse_proxy 127.0.0.1:$port
	log {
		output file /var/log/caddy/$name.log
	}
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
		fi
		if [[ -n "$redirected" ]]; then
			cat <<CADDY

${redirected// /, } {
	tls {
		on_demand
	}
	redir https://$main{uri} $redirect_status
}
CADDY
		fi
		if [[ "$kind" == php ]] && ! ((offline)); then
			cat <<CADDY

http://127.0.0.1:$port {
	bind 127.0.0.1
$(php_site_caddy_body "$name")
}
CADDY
		fi
	} >"$CADDY_SITES_DIR/$name.caddy.new"
	mv "$CADDY_SITES_DIR/$name.caddy.new" "$CADDY_SITES_DIR/$name.caddy"
}

# site_caddy_blocks FILE
# Prints the site addresses of each top-level block in FILE, one block per
# line, separated by single spaces. Leaves out a PHP Site's local block
# (http://127.0.0.1:PORT), which has no Domain.
site_caddy_blocks() {
	grep -E '^[^[:space:]#].*\{[[:space:]]*$' "$1" | { grep -v '^http://127\.0\.0\.1:' || true; } | sed 's/{[[:space:]]*$//; s/,/ /g' |
		tr -s ' \t' ' ' | sed 's/^ //; s/ $//'
}

# console_caddy_body
# How Caddy serves the Console.
console_caddy_body() {
	cat <<CADDY
	encode zstd gzip
	header {
		Strict-Transport-Security "max-age=31536000"
		X-Content-Type-Options nosniff
		X-Frame-Options DENY
		Referrer-Policy strict-origin-when-cross-origin
		-Server
	}
	reverse_proxy 127.0.0.1:$CONSOLE_PORT
CADDY
}

# write_console_caddy SERVED REDIRECTED
# Writes the Console's own Caddy file, with the lists write_site_caddy takes.
# Caddy gets the main Domain's certificate by itself, without asking the
# Console, so the Console can always be reached there. The other Domains get
# theirs on demand, like a Site's.
write_console_caddy() {
	local served="$1" redirected="$2" main others file="$CADDY_SITES_DIR/console.caddy"
	main="${served%% *}"
	others="${served#"$main"}"
	others="${others# }"
	[[ -z "$others$redirected" ]] || ensure_on_demand_ask
	install -d -m 755 "$CADDY_SITES_DIR"
	{
		printf '%s {\n%s\n}\n' "$main" "$(console_caddy_body)"
		if [[ -n "$others" ]]; then
			printf '\n%s {\n\ttls {\n\t\ton_demand\n\t}\n%s\n}\n' "${others// /, }" "$(console_caddy_body)"
		fi
		if [[ -n "$redirected" ]]; then
			printf '\n%s {\n\ttls {\n\t\ton_demand\n\t}\n\tredir https://%s{uri} permanent\n}\n' "${redirected// /, }" "$main"
		fi
	} >"$file.new"
	mv "$file.new" "$file"
}

# refresh_console_caddy MAIN
# Writes the Console's Caddy file for its main Domain, for bootstrap.sh, keeping
# the other Domains the Console's Domains page gave it.
refresh_console_caddy() {
	local main="$1" file="$CADDY_SITES_DIR/console.caddy" served="$1" redirected="" block domain
	local -a blocks=()
	if [[ -f "$file" ]]; then
		mapfile -t blocks < <(site_caddy_blocks "$file")
		# The redirects are the last block, and only they have a redir line.
		if grep -qE '^[[:space:]]+redir ' "$file"; then
			redirected="${blocks[-1]}"
			unset 'blocks[-1]'
		fi
		for block in "${blocks[@]}"; do
			for domain in $block; do
				[[ "$domain" == "$main" ]] || served+=" $domain"
			done
		done
	fi
	write_console_caddy "$served" "$redirected"
}

# set_console_domain DOMAIN
# Remembers the Console's main Domain for the next run of bootstrap.sh.
set_console_domain() {
	sed "s/^CONSOLE_DOMAIN=.*/CONSOLE_DOMAIN=$1/" "$CONSOLE_CONF" >"$CONSOLE_CONF.new"
	chmod 600 "$CONSOLE_CONF.new"
	mv "$CONSOLE_CONF.new" "$CONSOLE_CONF"
}

# Checks Caddy's whole config before a reload, so one bad Site can't take the
# others down. It runs as the caddy user: checking opens each Site's log file,
# and doing that as root would leave files the running Caddy can't write to.
validate_caddy() {
	install -d -o caddy -g caddy -m 755 /var/log/caddy
	find /var/log/caddy -maxdepth 1 -name '*.log' ! -user caddy -exec chown caddy:caddy {} +
	runuser -u caddy -- caddy validate --config "$CADDYFILE" --adapter caddyfile >/dev/null 2>&1
}

# The hardening every unit that runs a Site's code gets, as in its main service.
site_unit_sandbox() {
	local name="$1" home="/home/$1"
	cat <<UNIT
User=$name
Group=$name
WorkingDirectory=$home/current
Environment=APP_BASE_PATH=$home/current
NoNewPrivileges=true
PrivateTmp=true
ProtectSystem=strict
ReadWritePaths=$home/shared/storage
ProtectHome=tmpfs
BindReadOnlyPaths=$home
BindPaths=$home/shared/storage
UNIT
}

# The PHP-FPM socket Caddy sends a PHP Site's requests to.
php_site_socket() {
	echo "/run/cwh3-site-$1/php.sock"
}

# write_php_site_service NAME
# Writes a PHP Site's own PHP-FPM service, cwh3-site-NAME.service, and its
# PHP-FPM config. It has a service to itself, rather than a pool in one shared
# PHP-FPM, so systemd can cap its memory like a Rust Site's (docs/adr/0009).
# PHP processes start when requests arrive and stop 10 seconds after the last.
#
# PHP-FPM runs as the Site's user from the start, so it can't give its socket to
# Caddy. The socket's folder lets in only the Site and Caddy instead. It isn't a
# RuntimeDirectory, because systemd gives those back to the Site's own group.
#
# PHP never re-checks its cached code (opcache.validate_timestamps=0, set by
# bootstrap.sh), so a new Release needs `systemctl reload` of this service,
# which lets requests that are running finish.
write_php_site_service() {
	local name="$1" home="/home/$1" socket
	socket=$(php_site_socket "$name")
	install -d -m 755 "$PHP_FPM_CONF_DIR"
	cat >"$PHP_FPM_CONF_DIR/$name.conf" <<CONF
; Written by cwh3-site-create.
[global]
error_log = syslog
syslog.ident = cwh3-site-$name
daemonize = no
process_control_timeout = 10s

[$name]
listen = $socket
listen.mode = 0666
pm = ondemand
pm.max_children = 5
pm.process_idle_timeout = 10s
pm.max_requests = 500
php_admin_value[error_log] = $home/shared/storage/logs/php-fpm.log
CONF
	cat >"/etc/systemd/system/cwh3-site-$name.service" <<UNIT
[Unit]
Description=CWH3 Site $name (PHP $PHP_VERSION)
After=network.target postgresql.service
ConditionPathExists=$home/current/public/index.php

[Service]
Type=notify
$(site_unit_sandbox "$name")
ExecStartPre=+/usr/bin/install -d -o $name -g caddy -m 0750 ${socket%/*}
ReadWritePaths=-${socket%/*}
ExecStart=/usr/sbin/php-fpm$PHP_VERSION --nodaemonize --fpm-config $PHP_FPM_CONF_DIR/$name.conf
ExecReload=/bin/kill -USR2 \$MAINPID
Restart=on-failure
RestartSec=2
MemoryMax=192M
# A request that runs into the limit loses its own PHP process, not the whole Site.
OOMPolicy=continue

[Install]
WantedBy=multi-user.target
UNIT
	systemctl daemon-reload
}

# A Site's queue is on while its worker unit is enabled, which links it here.
# Nothing ever starts this target, so a worker doesn't start when the server
# does: cwh3-queue-watcher starts it when a job is due.
SITE_QUEUES_TARGET=cwh3-site-queues.target
SITE_QUEUES_ON_DIR="/etc/systemd/system/$SITE_QUEUES_TARGET.wants"
# Starts Sites' queue workers. Its name can't be a Site's service
# (cwh3-site-NAME.service), whatever a Site is called.
QUEUE_WATCHER_UNIT=cwh3-queue-watcher.service

# write_site_worker_unit NAME KIND
# Writes the Site's queue worker service, which runs only while there are jobs.
# Writing it turns nothing on.
#
# A Rust worker stops as soon as no job is due. A PHP one waits 5 minutes for
# another job first, as in the PHP Console. Laravel before 13.10 can't do that
# (checked in its WorkCommand), so there it stops at once too.
write_site_worker_unit() {
	local name="$1" kind="$2" home="/home/$1" unit="cwh3-site-$1-worker.service" program run limits
	if [[ "$kind" == php ]]; then
		program="$home/current/artisan"
		run="/bin/sh -c 'idle=--stop-when-empty; grep -qs stop-when-empty-for vendor/laravel/framework/src/Illuminate/Queue/Console/WorkCommand.php && idle=--stop-when-empty-for=300; exec /usr/bin/php$PHP_VERSION artisan queue:work \$\$idle --max-time=3600 --memory=128'"
		# A worker that keeps crashing is given up on; the watcher tries it
		# again 5 minutes later.
		limits=$'StartLimitIntervalSec=300\nStartLimitBurst=5'
	else
		program="$home/current/app"
		run="$home/current/app queue:work --stop-when-empty"
		limits=""
	fi
	cat >"/etc/systemd/system/$unit" <<UNIT
[Unit]
Description=CWH3 Site $name queue worker
After=network.target postgresql.service
ConditionPathExists=$program
# Only while the queue is on, so the watcher can't start it just as it is turned off.
ConditionPathExists=$SITE_QUEUES_ON_DIR/$unit
${limits:+$limits
}
[Service]
$(site_unit_sandbox "$name")
ExecStart=$run
# It exits with 0 when it stops because there are no jobs.
Restart=on-failure
RestartSec=$([[ "$kind" == php ]] && echo 10 || echo 5)
KillSignal=SIGTERM
# Stopping lets the job it is running finish (a job may take 60 seconds unless it says otherwise).
TimeoutStopSec=90
MemoryMax=$([[ "$kind" == php ]] && echo 256M || echo 128M)

[Install]
WantedBy=$SITE_QUEUES_TARGET
UNIT
	systemctl daemon-reload
}

# write_site_schedule_units NAME KIND
# Writes the Site's every-minute scheduler (a oneshot service and its timer).
# Writing them turns nothing on. A PHP Site's tasks may use 256 MB, as in the
# PHP Console.
write_site_schedule_units() {
	local name="$1" kind="$2" home="/home/$1" program run memory maintenance=""
	if [[ "$kind" == php ]]; then
		program="$home/current/artisan"
		run="/usr/bin/php$PHP_VERSION $program schedule:run --no-ansi --no-interaction"
		memory=256M
	else
		program="$home/current/app"
		run="$program schedule:run"
		memory=128M
		# artisan checks this itself; Laravel Rust doesn't know maintenance mode.
		maintenance="ConditionPathExists=!$(site_maintenance_file "$name")"
	fi
	cat >"/etc/systemd/system/cwh3-site-$name-schedule.service" <<UNIT
[Unit]
Description=CWH3 Site $name scheduled tasks
After=network.target postgresql.service
ConditionPathExists=$program
${maintenance:+$maintenance
}
[Service]
Type=oneshot
$(site_unit_sandbox "$name")
ExecStart=$run
TimeoutStartSec=1h
MemoryMax=$memory
UNIT
	cat >"/etc/systemd/system/cwh3-site-$name-schedule.timer" <<UNIT
[Unit]
Description=Run CWH3 Site $name's scheduled tasks every minute

[Timer]
OnCalendar=*-*-* *:*:00
AccuracySec=1s

[Install]
WantedBy=timers.target
UNIT
	systemctl daemon-reload
}

# Restarts the Site's queue worker, if it is running, so it runs the live
# Release with the current .env. The job it is running finishes first, without
# this waiting for it. One systemd gave up on may work now, so it gets another try.
restart_site_worker() {
	systemctl reset-failed "$SITE_WORKER_UNIT" 2>/dev/null || true
	systemctl try-restart --no-block "$SITE_WORKER_UNIT" 2>/dev/null || true
}

# site_queue_sql NAME SQL
# Prints what SQL returns from the Site's database, read as the Site's own role
# (peer login over the local socket). setpriv, unlike runuser, logs nothing.
# It gives up after a few seconds, so a locked table can't hold the caller up.
site_queue_sql() {
	timeout 10 setpriv --reuid="$1" --regid="$1" --init-groups -- \
		env -i PATH=/usr/bin:/bin HOME="/home/$1" PGCONNECT_TIMEOUT=5 \
		PGOPTIONS='-c statement_timeout=5s -c lock_timeout=2s' \
		psql -X -q -t -A -v ON_ERROR_STOP=1 -d "$1" -c "$2" </dev/null 2>/dev/null
}

# site_queue_name NAME
# The queue the Site's worker runs: DB_QUEUE in its .env, or Laravel's default.
site_queue_name() {
	local env_file="/home/$1/shared/.env" line queue=default
	if [[ -f "$env_file" && ! -L "$env_file" ]]; then
		while IFS= read -r line || [[ -n "$line" ]]; do
			if [[ "$line" =~ ^DB_QUEUE=[\"\']?([A-Za-z0-9_.:-]+) ]]; then
				queue="${BASH_REMATCH[1]}"
			fi
		done <"$env_file"
	fi
	echo "$queue"
}

# Nightly dumps of every Site's database, and the Console's, are taken on this
# server. Once bootstrap.sh has set up the backups bucket, each is copied to
# S3 and removed here; until then the newest $BACKUPS_KEPT stay on this server.
BACKUPS_DIR=/var/backups/cwh3/databases
BACKUPS_KEPT=7
# Written by bootstrap.sh: BACKUP_BUCKET=<name> in BACKUPS_CONF, readable by the
# Console, and the backup IAM user's key in BACKUP_AWS_DIR, readable by root only.
# That user can add and read backups but never delete or replace one, and the
# bucket deletes each one after 30 days.
BACKUPS_CONF=/etc/cwh3/backups.conf
BACKUP_AWS_DIR=/etc/cwh3/backup-aws

# A backup's name: the UTC time it was taken, with -before-restore on the end
# for the one a restore takes first.
BACKUP_NAME_PATTERN='^[0-9]{8}T[0-9]{6}Z(-before-restore)?$'

# backup_database DATABASE [SUFFIX]
# Dumps DATABASE (pg_dump's custom format) to
# $BACKUPS_DIR/DATABASE/<UTC time><SUFFIX>.dump, readable only by root, and
# removes all but the newest $BACKUPS_KEPT. Prints the dump's path.
backup_database() {
	local db="$1" dir="$BACKUPS_DIR/$1" stamp size free
	stamp=$(date -u +%Y%m%dT%H%M%SZ)${2:-}
	install -d -m 700 -o root -g root "$BACKUPS_DIR" "$dir"
	size=$(runuser -u postgres -- psql -X -tAc "SELECT pg_database_size('$db')" </dev/null)
	free=$(df --output=avail -B1 "$dir" | tail -n 1)
	((free > size * 2)) || die "Not enough free disk to back up $db: it is $size bytes and $free are free."
	if ! runuser -u postgres -- pg_dump --format=custom "$db" </dev/null >"$dir/$stamp.dump.tmp"; then
		rm -f "$dir/$stamp.dump.tmp"
		die "pg_dump couldn't back up $db."
	fi
	chmod 600 "$dir/$stamp.dump.tmp"
	mv "$dir/$stamp.dump.tmp" "$dir/$stamp.dump"
	find "$dir" -maxdepth 1 -name '*.dump' -printf '%f\n' | sort -r | tail -n +$((BACKUPS_KEPT + 1)) |
		while read -r old; do rm -f "$dir/$old"; done
	echo "$dir/$stamp.dump"
}

# The backups bucket's name, or nothing when backups stay on this server.
backup_bucket() {
	[[ -r "$BACKUPS_CONF" && -r "$BACKUP_AWS_DIR/credentials" ]] || return 0
	sed -n 's/^BACKUP_BUCKET=//p' "$BACKUPS_CONF" | tail -n 1
}

# Runs the AWS CLI as the backup IAM user, never with root's own AWS settings.
backup_aws() {
	env -u AWS_ACCESS_KEY_ID -u AWS_SECRET_ACCESS_KEY -u AWS_SESSION_TOKEN \
		AWS_SHARED_CREDENTIALS_FILE="$BACKUP_AWS_DIR/credentials" AWS_CONFIG_FILE="$BACKUP_AWS_DIR/config" \
		AWS_PROFILE=default AWS_PAGER="" aws "$@"
}

# copy_backup_offsite DUMP
# Copies DUMP, a path backup_database printed, to
# s3://<bucket>/databases/<database>/<name>.dump and removes it here. Does
# nothing when there is no backups bucket. If the copy fails, DUMP stays on
# this server, it says why, and returns 1.
copy_backup_offsite() {
	local dump="$1" bucket db name error
	bucket=$(backup_bucket)
	[[ -n "$bucket" ]] || return 0
	db=$(basename "$(dirname "$dump")")
	name=$(basename "$dump")
	# --if-none-match: S3 refuses to replace a backup of the same name, and the
	# bucket refuses any upload from the backup user without it. One upload
	# takes up to 5 GB.
	if ! error=$(backup_aws s3api put-object --if-none-match '*' --bucket "$bucket" \
		--key "databases/$db/$name" --body "$dump" 2>&1 >/dev/null); then
		echo "Couldn't copy $db's backup ${name%.dump} to S3, so it is kept on this server: ${error//$'\n'/ }" >&2
		return 1
	fi
	rm -f "$dump"
}

# list_backups DATABASE
# Prints DATABASE's backups, newest first: <name> <bytes> <s3|server>.
list_backups() {
	local db="$1" bucket in_s3=""
	bucket=$(backup_bucket)
	if [[ -n "$bucket" ]]; then
		in_s3=$(backup_aws s3api list-objects-v2 --bucket "$bucket" --prefix "databases/$db/" \
			--query 'Contents[].[Key,Size]' --output text) || die "Couldn't list $db's backups in S3."
	fi
	{
		printf '%s\n' "$in_s3" | awk -v prefix="databases/$db/" 'index($1, prefix) == 1 && $1 ~ /\.dump$/ {
			name = substr($1, length(prefix) + 1); sub(/\.dump$/, "", name); print name, $2, "s3" }'
		if [[ -d "$BACKUPS_DIR/$db" ]]; then
			find "$BACKUPS_DIR/$db" -maxdepth 1 -name '*.dump' -printf '%f %s server\n' | sed 's/\.dump / /'
		fi
	} | sort -r | awk '!seen[$1]++' | { grep -E "${BACKUP_NAME_PATTERN%\$} [0-9]+ (s3|server)\$" || true; }
}
