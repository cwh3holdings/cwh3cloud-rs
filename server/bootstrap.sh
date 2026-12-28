#!/usr/bin/env bash
# Turns a fresh Ubuntu 24.04 server (Lightsail's image) into the Shared Server and installs the
# Console on it. Safe to run again: every step checks whether it is already done, and a second
# run installs the newest Console Build, which is also how the Console is updated for now.
#
# Usage, as root:
#   ./bootstrap.sh       asks for the domain, name and email, and for your Console login at the end
#   ./bootstrap.sh --console-domain console.example.com --email you@example.com
#   ./bootstrap.sh ... --console-name main-cloud   what a new Console is called in AWS
#   ./bootstrap.sh ... --build build-0123456789ab      install a specific Console Build
#   ./bootstrap.sh ... --build-file ./console-build.tar.gz   install a Build from disk
#   ./bootstrap.sh ... --no-reboot     don't reboot when a security update needs it
#   ./bootstrap.sh ... --no-package-upgrades   only install missing packages; leave pending
#                                      Ubuntu updates to the Console's Install updates
set -euo pipefail
trap 'echo >&2; echo "==> bootstrap.sh stopped with an error on line $LINENO. Nothing after that step ran." >&2' ERR

REPO=cwh3holdings/cwh3cloud-rs
SWAP_SIZE=2G
CONSOLE_USER=console
CONSOLE_HOME=/home/$CONSOLE_USER
CONSOLE_PORT=8001
RELEASES_KEPT=5
# The PHP version every PHP Site runs (docs/adr/0009); keep it in step with lib/cwh3-site.sh.
PHP_VERSION=8.5
# The lowest PHP patch a server may run. 8.5.14 (2026-12-17) fixes 15 security holes, 5 of them
# critical (https://www.php.net/ChangeLog-8.php). Raise it whenever PHP ships a security release.
PHP_MIN_PATCH=8.5.14

CONSOLE_DOMAIN=""
CONSOLE_NAME=""
ACME_EMAIL=""
BUILD_TAG=""
BUILD_FILE=""
REBOOT=1
UPGRADE_PACKAGES=1

usage() {
	echo "Usage: $0 --console-domain DOMAIN --email EMAIL [--console-name NAME] [--build TAG | --build-file PATH] [--no-reboot] [--no-package-upgrades]" >&2
	exit 64
}

while [[ $# -gt 0 ]]; do
	case "$1" in
	--console-domain) CONSOLE_DOMAIN="${2:-}"; shift 2 ;;
	--console-name) CONSOLE_NAME="${2:-}"; shift 2 ;;
	--email) ACME_EMAIL="${2:-}"; shift 2 ;;
	--build) BUILD_TAG="${2:-}"; shift 2 ;;
	--build-file) BUILD_FILE="${2:-}"; shift 2 ;;
	--no-reboot) REBOOT=0; shift ;;
	--no-package-upgrades) UPGRADE_PACKAGES=0; shift ;;
	-h | --help) usage ;;
	*) echo "Unknown argument: $1" >&2; usage ;;
	esac
done
# Answers from the first run are kept here, so updates never ask again.
CONSOLE_CONF=/etc/cwh3/console.conf
if [[ -r "$CONSOLE_CONF" ]]; then
	saved_domain=$(sed -n 's/^CONSOLE_DOMAIN=//p' "$CONSOLE_CONF")
	saved_email=$(sed -n 's/^ACME_EMAIL=//p' "$CONSOLE_CONF")
	CONSOLE_DOMAIN="${CONSOLE_DOMAIN:-$saved_domain}"
	ACME_EMAIL="${ACME_EMAIL:-$saved_email}"
	CONSOLE_NAME="${CONSOLE_NAME:-$(sed -n 's/^CONSOLE_NAME=//p' "$CONSOLE_CONF")}"
fi
# What marks the Console's things in AWS as its own. Once the Console has its .env, only its
# Console name page changes this, because it moves the labels in AWS too. A Console from before it
# could have a name goes by its domain until it gets one there.
CONSOLE_ENV="$CONSOLE_HOME/shared/.env"
NEW_CONSOLE=1
if [[ $EUID -eq 0 && -f "$CONSOLE_ENV" ]]; then
	NEW_CONSOLE=0
	CONSOLE_NAME=$(sed -n 's/^CONSOLE_NAME=//p' "$CONSOLE_ENV" | tail -n 1)
	if [[ -n "${saved_domain:-}" && "${CONSOLE_DOMAIN,,}" != "$saved_domain" ]]; then
		echo "This Console is at $saved_domain. Change its main Domain on its Domains page, which also moves everything that depends on it." >&2
		exit 64
	fi
fi
# Run from a terminal, the script asks for anything it wasn't given.
if [[ -t 0 ]]; then
	[[ -n "$CONSOLE_DOMAIN" ]] || read -rp "Console domain (such as console.example.com): " CONSOLE_DOMAIN
	[[ -n "$ACME_EMAIL" ]] || read -rp "Email for Let's Encrypt certificate notices: " ACME_EMAIL
	CONSOLE_DOMAIN="${CONSOLE_DOMAIN,,}"
fi
if ((NEW_CONSOLE)) && [[ -z "$CONSOLE_NAME" && -n "$CONSOLE_DOMAIN" ]]; then
	CONSOLE_NAME=$(printf '%s' "$CONSOLE_DOMAIN" | tr 'A-Z.' 'a-z-' | tr -cd 'a-z0-9-' | tr -s '-' | cut -c 1-32 | sed 's/-*$//')
	if [[ -t 0 && $EUID -eq 0 ]]; then
		echo "Name this Console. The name marks what it makes in AWS, and stays the same if its domain changes."
		read -rp "Console name [$CONSOLE_NAME]: " chosen_name
		CONSOLE_NAME="${chosen_name:-$CONSOLE_NAME}"
	fi
fi
[[ -n "$CONSOLE_DOMAIN" && -n "$ACME_EMAIL" ]] || usage
[[ "$CONSOLE_DOMAIN" =~ ^[a-z0-9]([a-z0-9.-]*[a-z0-9])?$ ]] || { echo "Not a domain: $CONSOLE_DOMAIN" >&2; exit 64; }
if [[ -n "$CONSOLE_NAME" ]] && ! [[ ${#CONSOLE_NAME} -le 32 && "$CONSOLE_NAME" =~ ^[a-z0-9]+(-[a-z0-9]+)*$ ]]; then
	echo "Not a Console name: $CONSOLE_NAME (up to 32 lowercase letters, digits and single dashes)" >&2
	exit 64
fi
CONSOLE_LABEL="${CONSOLE_NAME:-$CONSOLE_DOMAIN}"
[[ -z "$BUILD_TAG" || "$BUILD_TAG" =~ ^build-[0-9a-f]{12}$ ]] || { echo "Not a Build tag: $BUILD_TAG" >&2; exit 64; }

log() { printf '\n==> %s\n' "$*"; }

if [[ $EUID -ne 0 ]]; then
	echo "Run this as root (sudo $0 ...)." >&2
	exit 1
fi

# shellcheck disable=SC1091
. /etc/os-release
if [[ "${VERSION_ID:-}" != "24.04" ]]; then
	echo "This script needs Ubuntu 24.04 LTS; this server runs ${PRETTY_NAME:-an unknown OS}." >&2
	exit 1
fi

install -d -m 755 /etc/cwh3
printf 'CONSOLE_DOMAIN=%s\nACME_EMAIL=%s\nCONSOLE_NAME=%s\n' "$CONSOLE_DOMAIN" "$ACME_EMAIL" "$CONSOLE_NAME" >"$CONSOLE_CONF"
chmod 600 "$CONSOLE_CONF"

export DEBIAN_FRONTEND=noninteractive
# CWH3_CONTAINER_TEST=1 is only for trying this script in a container, which can't add swap or
# run a firewall. Never set it on a server.
CONTAINER_TEST="${CWH3_CONTAINER_TEST:-0}"

log "Setting the timezone to UTC"
timedatectl set-timezone UTC

log "Adding $SWAP_SIZE of swap"
# Nothing compiles here (docs/adr/0007); swap is only a safety margin for the 1 GB plan.
if [[ "$CONTAINER_TEST" == "1" ]]; then
	echo "Skipped in a container."
elif ! grep -q '^/swapfile ' /etc/fstab; then
	if [[ ! -f /swapfile ]]; then
		fallocate -l "$SWAP_SIZE" /swapfile
		chmod 600 /swapfile
		mkswap /swapfile >/dev/null
	fi
	echo '/swapfile none swap sw 0 0' >>/etc/fstab
fi
if [[ "$CONTAINER_TEST" != "1" ]]; then
	swapon --show=NAME --noheadings | grep -qx /swapfile || swapon /swapfile
	echo 'vm.swappiness=10' >/etc/sysctl.d/90-cwh3-swap.conf
	sysctl -q -p /etc/sysctl.d/90-cwh3-swap.conf
fi

log "Installing packages"
caddy_keyring=/usr/share/keyrings/caddy-stable-archive-keyring.gpg
# A run that failed while adding Caddy's repo would otherwise break every apt-get update...
if [[ -f /etc/apt/sources.list.d/caddy-stable.list ]] && ! gpg --show-keys "$caddy_keyring" >/dev/null 2>&1; then
	rm -f /etc/apt/sources.list.d/caddy-stable.list "$caddy_keyring"
fi
apt-get update -q
apt-get install -y -q ca-certificates curl file gnupg iproute2 jq sudo openssl ufw unattended-upgrades unzip postgresql

if ((UPGRADE_PACKAGES)); then
	log "Installing all pending updates"
	# Lightsail's image can be weeks behind. This brings in every published fix, including the kernel
	# fix for CVE-2026-98432 (linux 6.8.0-149, linux-aws 6.8.0-1069, linux-aws-7.0 7.0.0-1017, per
	# https://ubuntu.com/security/CVE-2026-98432, checked 2026-12-11). A new kernel needs a reboot,
	# which happens at the end of this script.
	apt-get -y -q -o Dpkg::Options::=--force-confdef -o Dpkg::Options::=--force-confold full-upgrade
else
	log "Leaving pending Ubuntu updates to the Console's Install updates"
fi

log "Installing PHP $PHP_VERSION"
# PHP Sites run on it (docs/adr/0009). Their Builds come with their Composer packages and assets,
# so there is no Composer here. It comes from Ondřej Surý's packages.sury.org repo, which ships
# every PHP patch release; Ubuntu 24.04's own PHP is 8.3. The ondrej/php PPA is frozen, but its
# debsuryorg-repository-php package sets that repo up with its signing key, so the trust comes
# from the PPA's key. Then the PPA is removed.
if ! grep -rqs packages.sury.org/php /etc/apt/sources.list.d/; then
	apt-get install -y -q software-properties-common
	grep -rqs ondrej/php /etc/apt/sources.list.d/ || add-apt-repository -y --no-update ppa:ondrej/php
	apt-get update -q --allow-releaseinfo-change-label
	apt-get install -y -q debsuryorg-repository-php
	# Unattended upgrades remove packages nothing needs, and the repo's key would look like one.
	apt-mark manual 'debsuryorg-*' >/dev/null
fi
if grep -rqs ondrej/php /etc/apt/sources.list.d/; then
	add-apt-repository -y --no-update --remove ppa:ondrej/php
fi
# Each PHP Site has its own PHP-FPM service, so the package's shared one would only use memory.
# Masked before PHP is installed, so it never starts, and no upgrade starts it either.
systemctl disable --now "php$PHP_VERSION-fpm.service" >/dev/null 2>&1 || true
systemctl mask "php$PHP_VERSION-fpm.service" >/dev/null 2>&1
apt-get update -q
apt-get install -y -q \
	"php$PHP_VERSION-fpm" "php$PHP_VERSION-cli" "php$PHP_VERSION-pgsql" \
	"php$PHP_VERSION-mbstring" "php$PHP_VERSION-xml" "php$PHP_VERSION-curl" \
	"php$PHP_VERSION-zip" "php$PHP_VERSION-intl" "php$PHP_VERSION-bcmath" "php$PHP_VERSION-gd"
# Any other PHP an image or an earlier setup left here is brought up to date too, since an old
# PHP is a security hole.
mapfile -t php_packages < <(dpkg-query -W -f='${db:Status-Abbrev} ${Package}\n' 'php*' 2>/dev/null | awk '$1 == "ii" { print $2 }')
apt-get install -y -q --only-upgrade "${php_packages[@]}"
installed_php=$("php$PHP_VERSION" -r 'echo PHP_VERSION;')
if dpkg --compare-versions "$installed_php" lt "$PHP_MIN_PATCH"; then
	echo "PHP $installed_php is installed, but at least $PHP_MIN_PATCH is needed for its security fixes." >&2
	echo "packages.sury.org may not have published it yet. Try again later." >&2
	exit 1
fi
echo "PHP $installed_php (at least $PHP_MIN_PATCH)"
# The same settings the PHP Console gives its Sites, but for memory: a Site's whole PHP-FPM has
# 192 MB (write_php_site_service in lib/cwh3-site.sh), so one request may use 128 MB, and each
# Site's own store of compiled code 64 MB.
cat >"/etc/php/$PHP_VERSION/fpm/conf.d/90-cwh3.ini" <<'INI'
memory_limit = 128M
upload_max_filesize = 64M
post_max_size = 64M
max_execution_time = 60
expose_php = Off
; Hardening from PHP's October 2026 advisory (CVE-2026-109619). Laravel keeps
; sessions itself, so PHP's own session upload progress is never needed.
session.upload_progress.enabled = 0
fatal_error_backtraces = 0
opcache.enable = 1
opcache.memory_consumption = 64
opcache.max_accelerated_files = 20000
opcache.validate_timestamps = 0
INI

log "Installing Caddy"
if ! gpg --show-keys "$caddy_keyring" >/dev/null 2>&1; then
	# Written to a temporary file first, so a failed download can't leave an empty keyring behind...
	curl -fsSL https://dl.cloudsmith.io/public/caddy/stable/gpg.key | gpg --dearmor >"$caddy_keyring.tmp"
	install -m 0644 "$caddy_keyring.tmp" "$caddy_keyring"
	rm -f "$caddy_keyring.tmp"
fi
curl -fsSL https://dl.cloudsmith.io/public/caddy/stable/debian.deb.txt >/etc/apt/sources.list.d/caddy-stable.list
apt-get update -q
apt-get install -y -q caddy

log "Configuring the firewall"
if [[ "$CONTAINER_TEST" == "1" ]]; then
	echo "Skipped in a container."
else
	ufw allow OpenSSH >/dev/null
	ufw allow 80/tcp >/dev/null
	ufw allow 443/tcp >/dev/null
	ufw allow 443/udp >/dev/null
	ufw --force enable >/dev/null
fi

log "Hardening SSH"
# Key-only logins, no root. Lightsail logs in as "ubuntu" with a key, so this changes nothing for
# that login. It is skipped if the user running this script has no SSH key, so nobody is locked out.
admin_user="${SUDO_USER:-root}"
admin_keys="$(getent passwd "$admin_user" | cut -d: -f6)/.ssh/authorized_keys"
if ! command -v sshd >/dev/null; then
	echo "No SSH server installed; skipped."
elif [[ ! -s "$admin_keys" ]]; then
	echo "WARNING: $admin_user has no SSH key in $admin_keys, so password logins stay on."
else
	# Named 50- so it wins over the image's 60-cloudimg-settings.conf (sshd keeps the first value).
	cat >/etc/ssh/sshd_config.d/50-cwh3.conf <<'SSH'
PermitRootLogin no
PasswordAuthentication no
KbdInteractiveAuthentication no
PermitEmptyPasswords no
X11Forwarding no
AllowAgentForwarding no
MaxAuthTries 3
LoginGraceTime 30
SSH
	install -d -m 755 -o root -g root /run/sshd
	if ! sshd -t; then
		rm -f /etc/ssh/sshd_config.d/50-cwh3.conf
		echo "The SSH settings failed sshd's check, so they were removed." >&2
		exit 1
	fi
	# Lightsail's browser SSH signs in with a certificate trusted through this CA key. The settings
	# above leave certificate logins on; this makes sure of it before sshd picks them up.
	lightsail_ca=/etc/ssh/lightsail_instance_ca.pub
	if [[ -f "$lightsail_ca" ]] && ! sshd -T 2>/dev/null | grep -qi "^trustedusercakeys $lightsail_ca"; then
		rm -f /etc/ssh/sshd_config.d/50-cwh3.conf
		echo "The SSH settings would have turned off Lightsail's browser SSH, so they were removed." >&2
		exit 1
	fi
	systemctl reload ssh 2>/dev/null || systemctl reload sshd 2>/dev/null || true
fi

log "Hardening the network stack"
cat >/etc/sysctl.d/90-cwh3-hardening.conf <<'SYSCTL'
net.ipv4.tcp_syncookies = 1
net.ipv4.conf.all.rp_filter = 1
net.ipv4.conf.default.rp_filter = 1
net.ipv4.conf.all.accept_redirects = 0
net.ipv4.conf.default.accept_redirects = 0
net.ipv6.conf.all.accept_redirects = 0
net.ipv6.conf.default.accept_redirects = 0
net.ipv4.conf.all.send_redirects = 0
net.ipv4.conf.all.accept_source_route = 0
net.ipv6.conf.all.accept_source_route = 0
net.ipv4.conf.all.log_martians = 1
kernel.kptr_restrict = 2
kernel.dmesg_restrict = 1
fs.protected_symlinks = 1
fs.protected_hardlinks = 1
SYSCTL
if [[ "$CONTAINER_TEST" == "1" ]]; then
	echo "Written, not applied in a container."
else
	sysctl -q -p /etc/sysctl.d/90-cwh3-hardening.conf
fi

log "Enabling automatic security updates"
# Ubuntu's security updates (and Caddy's and PHP's) install daily. A kernel update needs a reboot to take
# effect, so the server reboots itself at 10:00 UTC (2 or 3 AM Pacific) when one is waiting.
cat >/etc/apt/apt.conf.d/52cwh3-unattended-upgrades <<'UU'
Unattended-Upgrade::Origins-Pattern {
	"site=dl.cloudsmith.io,label=caddy-stable";
	"origin=deb.sury.org";
};
Unattended-Upgrade::Remove-Unused-Kernel-Packages "true";
Unattended-Upgrade::Remove-Unused-Dependencies "true";
Unattended-Upgrade::Automatic-Reboot "true";
Unattended-Upgrade::Automatic-Reboot-Time "10:00";
UU
cat >/etc/apt/apt.conf.d/20auto-upgrades <<'UU'
APT::Periodic::Update-Package-Lists "1";
APT::Periodic::Unattended-Upgrade "1";
UU
systemctl enable --now unattended-upgrades >/dev/null
# After any package changes, PHP Sites still running an old PHP or library are restarted on the
# new one. The PHP package only restarts its own service, which no Site uses. It never fails apt.
cat >/etc/apt/apt.conf.d/53cwh3-php-sites <<'APT'
DPkg::Post-Invoke { "[ ! -x /opt/cwh3/bin/cwh3-php-restart ] || /opt/cwh3/bin/cwh3-php-restart || true"; };
APT

log "Starting Postgres"
systemctl enable --now postgresql >/dev/null
for _ in $(seq 1 30); do
	pg_isready -q && break
	sleep 1
done
pg_isready -q || { echo "Postgres didn't start. See: journalctl -u postgresql" >&2; exit 1; }

log "Creating the Console's user and database"
if ! id "$CONSOLE_USER" >/dev/null 2>&1; then
	useradd --create-home --home-dir "$CONSOLE_HOME" --shell /usr/sbin/nologin "$CONSOLE_USER"
fi
chmod 750 "$CONSOLE_HOME"
install -d -o "$CONSOLE_USER" -g "$CONSOLE_USER" -m 750 \
	"$CONSOLE_HOME/releases" "$CONSOLE_HOME/shared" \
	"$CONSOLE_HOME/shared/storage" "$CONSOLE_HOME/shared/storage/app" "$CONSOLE_HOME/shared/storage/logs"
# The Console connects over Postgres' Unix socket with peer authentication: no password exists.
if ! sudo -u postgres psql -tAc "SELECT 1 FROM pg_roles WHERE rolname = '$CONSOLE_USER'" | grep -q 1; then
	sudo -u postgres createuser "$CONSOLE_USER"
fi
if ! sudo -u postgres psql -tAc "SELECT 1 FROM pg_database WHERE datname = '$CONSOLE_USER'" | grep -q 1; then
	sudo -u postgres createdb --owner "$CONSOLE_USER" "$CONSOLE_USER"
fi
# Lets the Console's Postgres page read every database's size and connections,
# without reading what is in them.
sudo -u postgres psql -q -v ON_ERROR_STOP=1 -c "GRANT pg_read_all_stats TO \"$CONSOLE_USER\""

log "Downloading the Console Build"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
if [[ -n "$BUILD_FILE" ]]; then
	cp "$BUILD_FILE" "$work/console-build.tar.gz"
	BUILD_TAG="local-$(date -u +%Y%m%d%H%M%S)"
else
	if [[ -z "$BUILD_TAG" ]]; then
		# GitHub doesn't list releases by date, so pick the most recently published Build from main.
		# A release's notes name each branch it was built from; older ones name none and are from main.
		BUILD_TAG=$(curl -fsSL "https://api.github.com/repos/$REPO/releases?per_page=100" |
			jq -r '[.[] | select(.tag_name | test("^build-[0-9a-f]{12}$")) | select(.published_at != null)
				| select((.body // "") | (test("(^|\n)branch=") | not) or test("(^|\n)branch=main\r?(\n|$)"))]
				| sort_by(.published_at) | last | .tag_name // empty')
		[[ -n "$BUILD_TAG" ]] || { echo "No Console Build found on GitHub yet." >&2; exit 1; }
	fi
	base="https://github.com/$REPO/releases/download/$BUILD_TAG"
	curl -fsSL -o "$work/console-build.tar.gz" "$base/console-build.tar.gz"
	curl -fsSL -o "$work/console-build.tar.gz.sha256" "$base/console-build.tar.gz.sha256"
	(cd "$work" && sha256sum --check --quiet console-build.tar.gz.sha256)
fi
echo "Build: $BUILD_TAG"

release="$CONSOLE_HOME/releases/$BUILD_TAG"
if [[ ! -x "$release/app" ]]; then
	rm -rf "$release" "$release.tmp"
	mkdir -p "$release.tmp"
	tar -xzf "$work/console-build.tar.gz" -C "$release.tmp" --no-same-owner
	[[ -x "$release.tmp/app" ]] || { echo "The Build has no app binary." >&2; exit 1; }
	chown -R "$CONSOLE_USER:$CONSOLE_USER" "$release.tmp"
	chmod 750 "$release.tmp"
	mv "$release.tmp" "$release"
fi
ln -sfn "$CONSOLE_HOME/shared/storage" "$release/storage"
ln -sfn "$CONSOLE_HOME/shared/.env" "$release/.env"

log "Writing the Console's .env"
env_file="$CONSOLE_HOME/shared/.env"
if [[ ! -f "$env_file" ]]; then
	app_key=$(cd "$release" && sudo -u "$CONSOLE_USER" ./app key:generate --show | tail -n 1)
	[[ "$app_key" == base64:* ]] || { echo "Couldn't generate APP_KEY." >&2; exit 1; }
	install -o "$CONSOLE_USER" -g "$CONSOLE_USER" -m 600 /dev/null "$env_file"
	cat >"$env_file" <<EOF
APP_NAME="CWH3 Cloud"
APP_ENV=production
APP_DEBUG=false
APP_KEY=$app_key
APP_URL=https://$CONSOLE_DOMAIN
CONSOLE_NAME=$CONSOLE_NAME

SERVER_HOST=127.0.0.1
SERVER_PORT=$CONSOLE_PORT

LOG_CHANNEL=stderr
LOG_LEVEL=info

DB_CONNECTION=postgres
DATABASE_URL=postgres://$CONSOLE_USER@%2Fvar%2Frun%2Fpostgresql/$CONSOLE_USER

SESSION_DRIVER=database
SESSION_ENCRYPT=true
CACHE_STORE=database
QUEUE_CONNECTION=database
MAIL_MAILER=log
EOF
fi

# The Console reads Site repos and hears about each push through a GitHub App of your own, which
# its GitHub App page creates in one step and saves here. The key goes beside this one.
github_key="$CONSOLE_HOME/shared/github-app.pem"
if ! grep -q '^GITHUB_' "$env_file"; then
	cat >>"$env_file" <<EOF

GITHUB_APP_CLIENT_ID=
GITHUB_APP_PRIVATE_KEY_PATH=$github_key
GITHUB_WEBHOOK_SECRET=$(openssl rand -hex 32)
EOF
fi

log "Running migrations"
(cd "$release" && sudo -u "$CONSOLE_USER" ./app migrate --force)

log "Installing the server scripts"
# The Console gets root only through these scripts (docs/adr/0006). They are
# copied out of the Build so they're owned by root, not by the Console's user.
install -d -m 755 /opt/cwh3 /opt/cwh3/bin /opt/cwh3/lib
install -m 755 "$release"/server/bin/cwh3-* /opt/cwh3/bin/
install -m 644 "$release"/server/lib/*.sh /opt/cwh3/lib/
install -m 440 "$release/server/sudoers/cwh3-console" /etc/sudoers.d/cwh3-console.new
visudo -cqf /etc/sudoers.d/cwh3-console.new || { echo "The sudoers rules in the Build are invalid." >&2; exit 1; }
mv /etc/sudoers.d/cwh3-console.new /etc/sudoers.d/cwh3-console

log "Installing the Realtime server"
# One Laravel Reverb for every Site's Realtime Service. It starts when the first Site turns
# Realtime on. Builds from before it existed don't have it.
if [[ -f "$release/server/reverb.tar.gz" ]]; then
	/opt/cwh3/bin/cwh3-realtime-install "$release/server/reverb.tar.gz"
else
	echo "This Build has no Realtime server; skipped."
fi

log "Installing the optional packages added from the Packages page"
# None is installed until it is added there; this keeps each added one installed.
/opt/cwh3/bin/cwh3-server-packages reinstall

log "Installing the AWS CLI"
# The nightly backups go to S3 with it. Its download is checked against the AWS CLI Team's key
# (server/awscli-team.asc, from keyserver.ubuntu.com, which expires 2027-07-01 and is then
# replaced by AWS), as AWS's install guide says: https://docs.aws.amazon.com/cli/latest/userguide/
AWS_CLI_SIGNER_FINGERPRINT=FB5DB77FD5C118B80511ADA8A6310ACC4672475C
if [[ -x /usr/local/bin/aws ]]; then
	/usr/local/bin/aws --version
else
	case "$(uname -m)" in
	x86_64 | aarch64) aws_zip="awscli-exe-linux-$(uname -m).zip" ;;
	*) echo "No AWS CLI for $(uname -m)." >&2; exit 1 ;;
	esac
	aws_work=$(mktemp -d)
	key="$release/server/awscli-team.asc"
	# cwh3-update runs the newest copy of this script, so a Build published before the key was
	# added (or the newest Build when a newer one failed to publish) doesn't have it.
	[[ -f "$key" ]] ||
		{ echo "Build $BUILD_TAG is older than this setup script and has no AWS CLI key. Run sudo cwh3-update again once a newer Build is published on GitHub." >&2; exit 1; }
	[[ "$(gpg --show-keys --with-colons "$key" | awk -F: '$1 == "fpr" { print $10; exit }')" == "$AWS_CLI_SIGNER_FINGERPRINT" ]] ||
		{ echo "The AWS CLI key in this Build isn't the AWS CLI Team's." >&2; exit 1; }
	gpg --dearmor <"$key" >"$aws_work/awscli.gpg"
	curl -fsSL -o "$aws_work/awscliv2.zip" "https://awscli.amazonaws.com/$aws_zip"
	curl -fsSL -o "$aws_work/awscliv2.sig" "https://awscli.amazonaws.com/$aws_zip.sig"
	gpgv --keyring "$aws_work/awscli.gpg" "$aws_work/awscliv2.sig" "$aws_work/awscliv2.zip" ||
		{ echo "The AWS CLI download failed its signature check, so it wasn't installed." >&2; exit 1; }
	unzip -q "$aws_work/awscliv2.zip" -d "$aws_work"
	"$aws_work/aws/install" --bin-dir /usr/local/bin --install-dir /usr/local/aws-cli
	rm -rf "$aws_work"
	/usr/local/bin/aws --version
fi
# cwh3-tool-updates checks new AWS CLI releases against this key when the Console's Install updates
# installs them.
if [[ -f "$release/server/awscli-team.asc" ]]; then
	install -m 644 "$release/server/awscli-team.asc" /opt/cwh3/awscli-team.asc
fi

log "Installing cwh3-update"
# Updating the server is one command: it runs the newest copy of this script with the saved answers.
cat >/usr/local/sbin/cwh3-update <<EOF
#!/usr/bin/env bash
# Updates the Shared Server and the Console to the newest Build. Run: sudo cwh3-update
set -euo pipefail
[[ \$EUID -eq 0 ]] || { echo "Run: sudo cwh3-update" >&2; exit 1; }
script=\$(mktemp)
trap 'rm -f "\$script"' EXIT
curl -fsSL -o "\$script" https://raw.githubusercontent.com/$REPO/main/server/bootstrap.sh
bash "\$script" "\$@"
EOF
chmod 755 /usr/local/sbin/cwh3-update

log "Installing the Console service"
cat >/etc/systemd/system/cwh3-console.service <<EOF
[Unit]
Description=CWH3 Cloud Console
After=network.target postgresql.service
Requires=postgresql.service

[Service]
User=$CONSOLE_USER
Group=$CONSOLE_USER
WorkingDirectory=$CONSOLE_HOME/current
ExecStart=$CONSOLE_HOME/current/app
Restart=on-failure
RestartSec=2
KillSignal=SIGTERM
TimeoutStopSec=25
MemoryMax=256M
PrivateTmp=true

[Install]
WantedBy=multi-user.target
EOF
# The worker runs the Console's queued jobs, such as creating and deploying Sites.
cat >/etc/systemd/system/cwh3-console-worker.service <<EOF
[Unit]
Description=CWH3 Cloud Console queue worker
After=network.target postgresql.service
Requires=postgresql.service

[Service]
User=$CONSOLE_USER
Group=$CONSOLE_USER
WorkingDirectory=$CONSOLE_HOME/current
ExecStart=$CONSOLE_HOME/current/app queue:work
Restart=always
RestartSec=2
KillSignal=SIGTERM
TimeoutStopSec=60
MemoryMax=256M
PrivateTmp=true

[Install]
WantedBy=multi-user.target
EOF
# The scheduler runs the Console's every-minute tasks: the checks behind its alerts. It only wants
# Postgres, not requires it, so that it can still say that Postgres is down.
cat >/etc/systemd/system/cwh3-console-schedule.service <<EOF
[Unit]
Description=CWH3 Cloud Console scheduled tasks
After=network.target postgresql.service
Wants=postgresql.service

[Service]
Type=oneshot
User=$CONSOLE_USER
Group=$CONSOLE_USER
WorkingDirectory=$CONSOLE_HOME/current
ExecStart=$CONSOLE_HOME/current/app schedule:run
TimeoutStartSec=5min
MemoryMax=256M
PrivateTmp=true
EOF
cat >/etc/systemd/system/cwh3-console-schedule.timer <<EOF
[Unit]
Description=Run the CWH3 Cloud Console's scheduled tasks every minute

[Timer]
OnCalendar=*-*-* *:*:00
AccuracySec=1s

[Install]
WantedBy=timers.target
EOF
# A Site's queue worker runs only while there are jobs: this checks every Site's queue every few
# seconds and starts the worker when a job is due.
cat >/etc/systemd/system/cwh3-queue-watcher.service <<EOF
[Unit]
Description=Start Sites' queue workers when jobs are due
After=postgresql.service
Wants=postgresql.service

[Service]
ExecStart=/opt/cwh3/bin/cwh3-queue-watcher
Restart=always
RestartSec=10

[Install]
WantedBy=multi-user.target
EOF
# Every night, each database is dumped to /var/backups/cwh3 on this server, then copied to S3 and
# removed here once the backups bucket is set up (guide_backups, below).
cat >/etc/systemd/system/cwh3-backup-databases.service <<EOF
[Unit]
Description=Back up the CWH3 Cloud databases
After=postgresql.service
Requires=postgresql.service

[Service]
Type=oneshot
ExecStart=/opt/cwh3/bin/cwh3-backup-databases
EOF
cat >/etc/systemd/system/cwh3-backup-databases.timer <<EOF
[Unit]
Description=Back up the CWH3 Cloud databases every night

[Timer]
OnCalendar=*-*-* 03:00:00 UTC
RandomizedDelaySec=15m
Persistent=true

[Install]
WantedBy=timers.target
EOF
# Every minute, how busy the CPUs are is added to /var/lib/cwh3/cpu-history for the Console's CPU page.
cat >/etc/systemd/system/cwh3-cpu-history.service <<EOF
[Unit]
Description=Record CWH3 Cloud CPU use

[Service]
Type=oneshot
ExecStart=/opt/cwh3/bin/cwh3-cpu-sample
EOF
cat >/etc/systemd/system/cwh3-cpu-history.timer <<EOF
[Unit]
Description=Record CWH3 Cloud CPU use every minute

[Timer]
OnCalendar=*-*-* *:*:00
AccuracySec=1s

[Install]
WantedBy=timers.target
EOF
# Every minute, how much memory is in use is added to /var/lib/cwh3/memory-history for the Console's Memory page.
cat >/etc/systemd/system/cwh3-memory-history.service <<EOF
[Unit]
Description=Record CWH3 Cloud memory use

[Service]
Type=oneshot
ExecStart=/opt/cwh3/bin/cwh3-memory-sample
EOF
cat >/etc/systemd/system/cwh3-memory-history.timer <<EOF
[Unit]
Description=Record CWH3 Cloud memory use every minute

[Timer]
OnCalendar=*-*-* *:*:00
AccuracySec=1s

[Install]
WantedBy=timers.target
EOF
# Every day, the AWS CLI (which comes from outside apt) is checked for a new release, for the
# Console's Dashboard and Updates page.
cat >/etc/systemd/system/cwh3-tool-updates.service <<EOF
[Unit]
Description=Check for a new AWS CLI release
After=network-online.target
Wants=network-online.target

[Service]
Type=oneshot
ExecStart=/opt/cwh3/bin/cwh3-tool-updates check
EOF
cat >/etc/systemd/system/cwh3-tool-updates.timer <<EOF
[Unit]
Description=Check for a new AWS CLI release every day

[Timer]
OnCalendar=*-*-* 05:00:00 UTC
RandomizedDelaySec=30m
Persistent=true

[Install]
WantedBy=timers.target
EOF
systemctl daemon-reload
ln -sfn "$release" "$CONSOLE_HOME/current"
systemctl enable cwh3-console cwh3-console-worker cwh3-queue-watcher >/dev/null
systemctl enable --now cwh3-console-schedule.timer cwh3-backup-databases.timer cwh3-cpu-history.timer cwh3-memory-history.timer cwh3-tool-updates.timer >/dev/null
systemctl restart cwh3-console cwh3-console-worker

for _ in $(seq 1 30); do
	curl -fs -o /dev/null "http://127.0.0.1:$CONSOLE_PORT/up" && break
	sleep 1
done
curl -fs -o /dev/null "http://127.0.0.1:$CONSOLE_PORT/up" ||
	{ echo "The Console didn't answer on /up. See: journalctl -u cwh3-console" >&2; exit 1; }

log "Bringing PHP Sites onto this setup"
# PHP reads its settings when it starts. A Site on an old PHP is restarted; the rest only reload,
# which lets running requests finish.
if [[ -x /opt/cwh3/bin/cwh3-php-restart ]]; then
	/opt/cwh3/bin/cwh3-php-restart --reload
fi

log "Starting the queue watcher"
# It also brings Sites' queue workers onto this setup, keeping each on or off as it was.
systemctl restart cwh3-queue-watcher

log "Listing the Console as a Site"
(cd "$release" && sudo -u "$CONSOLE_USER" ./app sites:register-console "$CONSOLE_DOMAIN" "$CONSOLE_PORT" "$REPO")

log "Removing old Console Builds"
# shellcheck disable=SC2012
ls -1t "$CONSOLE_HOME/releases" | tail -n "+$((RELEASES_KEPT + 1))" | while read -r old; do
	[[ "$CONSOLE_HOME/releases/$old" == "$(readlink -f "$CONSOLE_HOME/current")" ]] && continue
	rm -rf "${CONSOLE_HOME:?}/releases/$old"
done

log "Configuring Caddy"
mkdir -p /etc/caddy/sites
# Before Caddy gets a Site's Domain a certificate, it asks the Console, which
# says yes only once the Domain's DNS points here (on_demand_tls_block in
# lib/cwh3-site.sh writes the same block).
cat >/etc/caddy/Caddyfile <<EOF
{
	email $ACME_EMAIL
	on_demand_tls {
		ask http://127.0.0.1:$CONSOLE_PORT/api/caddy/ask
	}
}

import /etc/caddy/sites/*.caddy
EOF
# The Console's own file, keeping the Domains its Domains page added. This script can be newer than
# the Build it installed, whose scripts then can't write it yet.
if grep -q '^refresh_console_caddy()' /opt/cwh3/lib/cwh3-site.sh; then
	bash -euo pipefail -c '. /opt/cwh3/lib/cwh3-site.sh; refresh_console_caddy "$1"' _ "$CONSOLE_DOMAIN"
elif [[ ! -f /etc/caddy/sites/console.caddy ]]; then
	echo "Build $BUILD_TAG is older than this setup script. Run sudo cwh3-update again once a newer Build is published on GitHub." >&2
	exit 1
fi
# Checked as the caddy user, so the Sites' access logs in /var/log/caddy that
# checking opens stay writable by Caddy.
install -d -o caddy -g caddy -m 755 /var/log/caddy
runuser -u caddy -- caddy validate --config /etc/caddy/Caddyfile --adapter caddyfile >/dev/null
systemctl enable caddy >/dev/null
systemctl reload-or-restart caddy

log "Bringing every Site's Caddy file up to date"
# Sites created before a change to their Caddy file (lib/cwh3-site.sh) get it here, keeping
# their Domains. A file Caddy rejects is put back, and the rest of the setup goes on.
/opt/cwh3/bin/cwh3-site-caddy-refresh ||
	echo "The Sites keep their old Caddy files. Run sudo /opt/cwh3/bin/cwh3-site-caddy-refresh to see why." >&2

user_count() { sudo -u "$CONSOLE_USER" psql -tAc "SELECT count(*) FROM users" "$CONSOLE_USER"; }

# The `cd` runs as $CONSOLE_USER because $CONSOLE_HOME is private to that user.
create_login() {
	sudo -u "$CONSOLE_USER" sh -c 'cd "$1" && shift && exec ./app users:create "$@"' _ "$CONSOLE_HOME/current" "$@"
}

if [[ "$(user_count)" == "0" && -t 0 ]]; then
	log "Creating your Console login"
	for _ in 1 2 3; do
		read -rp "Your name: " login_name
		read -rp "Your email [$ACME_EMAIL]: " login_email
		login_email="${login_email:-$ACME_EMAIL}"
		if [[ -n "$login_name" ]] && create_login "$login_name" "$login_email"; then
			break
		fi
		echo "That didn't work; try again."
	done
fi

# Reads and changes one value in the Console's .env, keeping its owner and permissions.
env_value() { sed -n "s/^$1=//p" "$env_file" | tail -n 1; }
set_env() {
	local tmp
	tmp=$(mktemp "$env_file.XXXXXX")
	awk -v key="$1" -v value="$2" '
		BEGIN { done = 0 }
		index($0, key "=") == 1 { if (!done) { print key "=" value; done = 1 } next }
		{ print }
		END { if (!done) print key "=" value }
	' "$env_file" >"$tmp"
	chown --reference="$env_file" "$tmp"
	chmod 600 "$tmp"
	mv "$tmp" "$env_file"
}

# The Console's GitHub App is set up once its client ID and the key file it names are in place.
github_app_ready() {
	local key
	key="$(env_value GITHUB_APP_PRIVATE_KEY_PATH)"
	[[ -n "$(env_value GITHUB_APP_CLIENT_ID)" && -n "$key" && -s "$key" ]]
}

github_app_steps() {
	cat <<STEPS
  1. Sign in to the Console and open https://$CONSOLE_DOMAIN/server/github
  2. Press Create GitHub App. GitHub opens with the App filled in; press its Create button.
     A private App can only be installed where it's created, so if your repos belong to an
     organization, enter that organization first. The page checks the name with GitHub.
  3. GitHub sends you back, the Console saves the App and restarts, and GitHub asks where to
     install it: choose each Site's repo. The Console doesn't need the App to update itself:
     its Dashboard offers Update now when a newer Build is out. If your account owns $REPO,
     add it too, and the Console updates itself right after each push.
STEPS
}

console_changed=0

# Where the nightly database backups go once they're set up (see copy_backup_offsite in
# lib/cwh3-site.sh): the bucket's name, readable by the Console, and the backup key, root's only.
BACKUPS_CONF=/etc/cwh3/backups.conf
BACKUP_AWS_DIR=/etc/cwh3/backup-aws
backups_ready() {
	[[ -s "$BACKUP_AWS_DIR/credentials" ]] && grep -q '^BACKUP_BUCKET=.' "$BACKUPS_CONF" 2>/dev/null
}
# The backups bucket's name in AWS account $1. server/iam/backups-setup.sh names it the same way.
backups_bucket_name() {
	local slug
	slug=$(printf '%s' "$CONSOLE_LABEL" | tr 'A-Z.' 'a-z-' | tr -cd 'a-z0-9-' | cut -c 1-32 | sed 's/-*$//')
	echo "cwh3cloud-backups-$1-$slug"
}
# The CloudShell lines that make the backups bucket and the backup key (server/iam/backups-setup.sh).
backup_cloudshell_lines() {
	cat <<STEPS
cat > backups-setup.sh <<'SCRIPT'
$(cat "$release/server/iam/backups-setup.sh" 2>/dev/null || echo "echo 'backups-setup.sh is missing from this Build'; exit 1")
SCRIPT
cat > backup-user.json <<'JSON'
$(cat "$release/server/iam/backup-user.json" 2>/dev/null || echo "(policy file missing from this Build)")
JSON
cat > backups-bucket.json <<'JSON'
$(cat "$release/server/iam/backups-bucket.json" 2>/dev/null || echo "(policy file missing from this Build)")
JSON
bash backups-setup.sh $CONSOLE_LABEL
STEPS
}
backup_steps_shown=0

CLOUDSHELL_URL="https://console.aws.amazon.com/cloudshell/home?region=us-east-1"
PASTE_START="----------------- start of the CloudShell paste -----------------"
PASTE_END="------------------ end of the CloudShell paste ------------------"

# Reads an AccessKeyId into the variable named $1, asking with $2. A key step prints a long block
# to paste into CloudShell, and an Enter pressed after reading it must not skip the step, so an
# empty answer only says again what to do; typing skip (or no terminal) skips.
read_key_id() {
	local -n key_out=$1
	local value
	while :; do
		read -rp "$2 (or type skip): " value || return 1
		value="${value//[[:space:]]/}"
		case "${value,,}" in
		'') echo "Paste the AccessKeyId that CloudShell printed at the end, or type skip to do this later." ;;
		skip) return 1 ;;
		*)
			if [[ "$value" =~ ^AKIA[A-Z0-9]{16}$ ]]; then
				# shellcheck disable=SC2034 # key_out is a nameref to the caller's variable
				key_out=$value
				return 0
			fi
			echo "An AccessKeyId is AKIA followed by 16 capital letters and digits. Try again."
			;;
		esac
	done
}

# Asks for the Console's own AWS access key, used to add Route 53 records for Sites' Domains.
# Optional: without it the Console skips AWS and asks you to add DNS records yourself.
guide_aws_key() {
	[[ -n "$(env_value AWS_ACCESS_KEY_ID)" ]] && return 0
	log "Giving the Console an AWS key (optional)"
	# Named after the Console, so two Consoles in one AWS account never share a user or change each
	# other's policies. IAM user names stop at 64 characters.
	local aws_user="cwh3-console-$CONSOLE_LABEL"
	aws_user="${aws_user:0:64}"
	# The user that holds the name, and later sends the Console's alerts (console_user_name in
	# src/support/site_aws.rs). AWS makes it only once, which is how a name that is taken shows.
	local name_user="cwh3-site-console-$CONSOLE_LABEL"
	name_user="${name_user:0:64}"
	cat <<STEPS
With an AWS key the Console adds each Domain's A record in Route 53 for you, and sets up a
Site's Storage (its own S3 bucket), Email (Amazon SES from its own domains) and CDN (CloudFront
in front of its bucket) when you ask on the Site's pages. Its own Email sends you alerts
about the server. It can only add and delete A, AAAA and CNAME records and change A ones
(when a Site moves here), never MX, TXT or NS ones, and only makes buckets, IAM users and CloudFront distributions for Sites,
which it labels as its own and refuses to touch if another Console made them. It removes them
when you remove a Site and choose to.$(backups_ready || printf '%s' "

The same paste also sets up the nightly database backups in S3: a private bucket of their own
that deletes each backup after 30 days, and a second key, for this server only, that can add
and read backups but never delete or replace one.")

To make the key, open AWS CloudShell at $CLOUDSHELL_URL
then copy everything between the two dashed lines below, paste it there and press Enter.

$PASTE_START
(
USER=$aws_user
ACCOUNT=\$(aws sts get-caller-identity --query Account --output text)
cat > route53.json <<'JSON'
$(cat "$release/server/iam/console-route53.json" 2>/dev/null || echo "(policy file missing from this Build)")
JSON
cat > storage.json <<'JSON'
$(cat "$release/server/iam/console-storage.json" 2>/dev/null || echo "(policy file missing from this Build)")
JSON
cat > email.json <<'JSON'
$(cat "$release/server/iam/console-email.json" 2>/dev/null || echo "(policy file missing from this Build)")
JSON
cat > cdn.json <<'JSON'
$(cat "$release/server/iam/console-cdn.json" 2>/dev/null || echo "(policy file missing from this Build)")
JSON
cat > remove.json <<'JSON'
$(cat "$release/server/iam/console-remove.json" 2>/dev/null || echo "(policy file missing from this Build)")
JSON
cat > site-boundary.json <<'JSON'
$(cat "$release/server/iam/site-boundary.json" 2>/dev/null || echo "(policy file missing from this Build)")
JSON
sed -i "s/ACCOUNT_ID/\$ACCOUNT/g; s/CONSOLE_NAME/$CONSOLE_LABEL/g; s/CONSOLE_USER/\$USER/g" \\
  route53.json storage.json email.json cdn.json remove.json site-boundary.json
aws iam get-policy --policy-arn "arn:aws:iam::\$ACCOUNT:policy/cwh3-site-boundary" >/dev/null 2>&1 \\
  || aws iam create-policy --policy-name cwh3-site-boundary --policy-document file://site-boundary.json
if ! aws iam create-user --user-name "$name_user" --path /cwh3-sites/ \\
  --permissions-boundary "arn:aws:iam::\$ACCOUNT:policy/cwh3-site-boundary" \\
  --tags "Key=cwh3-console,Value=$CONSOLE_LABEL" >/dev/null 2>console-name.txt; then
  if ! grep -q EntityAlreadyExists console-name.txt; then
    cat console-name.txt
    exit 1
  fi
  if [ "\$REUSE" != yes ]; then
    echo "Stopped: a Console called $CONSOLE_LABEL already exists in this AWS account."
    echo "If this server is that Console, or replaces it, type REUSE=yes, press Enter and paste again."
    echo "If not, give this Console another name on its Console name page, then run sudo cwh3-update."
    exit 1
  fi
fi
aws iam create-user --user-name "\$USER"
for name in route53 storage email cdn remove; do
  ARN="arn:aws:iam::\$ACCOUNT:policy/\$USER-\$name"
  if aws iam get-policy --policy-arn "\$ARN" >/dev/null 2>&1; then
    for old in \$(aws iam list-policy-versions --policy-arn "\$ARN" --query 'Versions[?!IsDefaultVersion].VersionId' --output text); do
      aws iam delete-policy-version --policy-arn "\$ARN" --version-id "\$old"
    done
    aws iam create-policy-version --policy-arn "\$ARN" --policy-document "file://\$name.json" --set-as-default >/dev/null
  else
    aws iam create-policy --policy-name "\$USER-\$name" --policy-document "file://\$name.json" >/dev/null
  fi
  aws iam attach-user-policy --user-name "\$USER" --policy-arn "\$ARN"
  aws iam delete-user-policy --user-name "\$USER" --policy-name "cwh3-console-\$name" 2>/dev/null
done
aws iam create-access-key --user-name "\$USER"
$(backups_ready || backup_cloudshell_lines)
)
$PASTE_END

CloudShell prints the Console's AccessKeyId and SecretAccessKey. Paste them below. You can also
add them later on the Console's own Environment page.$(backups_ready || printf '%s' "
At the very end it prints the Backup AccessKeyId and SecretAccessKey, which this script asks
for after the Console's.")
STEPS
	backups_ready || backup_steps_shown=1
	local key_id="" secret=""
	read_key_id key_id "AccessKeyId" || {
		echo "Skipped: the Console has no AWS key."
		return 0
	}
	while :; do
		read -rsp "SecretAccessKey (not shown as you paste): " secret || secret=""
		echo
		secret="${secret//[[:space:]]/}"
		[[ "$secret" =~ ^[A-Za-z0-9/+]{40}$ ]] && break
		echo "A SecretAccessKey is 40 characters. Try again."
	done
	set_env AWS_ACCESS_KEY_ID "$key_id"
	set_env AWS_SECRET_ACCESS_KEY "$secret"
	[[ -n "$(env_value AWS_DEFAULT_REGION)" ]] || set_env AWS_DEFAULT_REGION us-east-1
	console_changed=1
	echo "Saved."
}

# Runs the AWS CLI with the backup key being checked, never with root's own AWS settings.
backup_key_aws() {
	env -u AWS_ACCESS_KEY_ID -u AWS_SECRET_ACCESS_KEY -u AWS_SESSION_TOKEN \
		AWS_SHARED_CREDENTIALS_FILE="$1/credentials" AWS_CONFIG_FILE="$1/config" AWS_PROFILE=default \
		AWS_PAGER="" aws "${@:2}"
}

# Checks the backup key can add a backup to this Console's backups bucket, and that the bucket
# refuses to let it replace one, then saves the key for root and the bucket's name. $1 and $2 are
# the key, already checked to look like one.
save_backup_key() {
	local dir account="" bucket check out
	dir=$(mktemp -d)
	printf '[default]\naws_access_key_id = %s\naws_secret_access_key = %s\n' "$1" "$2" >"$dir/credentials"
	printf '[default]\nregion = us-east-1\n' >"$dir/config"
	chmod 600 "$dir/credentials" "$dir/config"
	# A new key can take a few seconds to work.
	for _ in $(seq 1 12); do
		account=$(backup_key_aws "$dir" sts get-caller-identity --query Account --output text 2>/dev/null) && break
		sleep 5
	done
	if [[ -z "$account" ]]; then
		echo "AWS didn't accept that key. Check you copied the Backup key, not the Console's."
		rm -rf "$dir"
		return 1
	fi
	bucket=$(backups_bucket_name "$account")
	check="databases/_setup-check/$(date -u +%Y%m%dT%H%M%SZ).txt"
	echo "CWH3 Cloud checked this server's backup key with this file. S3 deletes it after 30 days." >"$dir/check.txt"
	if ! out=$(backup_key_aws "$dir" s3api put-object --if-none-match '*' --bucket "$bucket" --key "$check" --body "$dir/check.txt" 2>&1); then
		echo "That key couldn't add a file to $bucket, so it wasn't saved: $out"
		rm -rf "$dir"
		return 1
	fi
	if out=$(backup_key_aws "$dir" s3api put-object --bucket "$bucket" --key "$check" --body "$dir/check.txt" 2>&1); then
		echo "WARNING: $bucket let this key replace a file, which its policy (server/iam/backups-bucket.json)"
		echo "should refuse. The key is saved and backups go to S3, but check the bucket's policy in AWS."
	elif [[ "$out" == *AccessDenied* ]]; then
		echo "Checked: this key can add backups to $bucket and can't replace them."
	else
		echo "WARNING: couldn't check that $bucket refuses to replace a backup: $out"
	fi
	install -d -m 700 -o root -g root "$BACKUP_AWS_DIR"
	install -m 600 -o root -g root "$dir/credentials" "$dir/config" "$BACKUP_AWS_DIR/"
	printf 'BACKUP_BUCKET=%s\n' "$bucket" >"$BACKUPS_CONF.tmp"
	chmod 644 "$BACKUPS_CONF.tmp"
	mv "$BACKUPS_CONF.tmp" "$BACKUPS_CONF"
	rm -rf "$dir"
	echo "Saved. Tonight's backups go to S3."
}

# Asks for the backup key, after showing how to make it if the Console's AWS step didn't.
# Optional: without it the nightly backups stay on this server, newest 7 of each database.
guide_backups() {
	backups_ready && return 0
	log "Sending the nightly database backups to S3 (optional)"
	if ((backup_steps_shown)); then
		echo "Now the Backup key from the end of that CloudShell paste."
	else
		cat <<STEPS
Every night each database is backed up on this server, and only the newest 7 of each are kept
here, so they're lost with the server. To keep them in S3 instead, this sets up a private bucket
of their own, which deletes each backup after 30 days, and a key, for this server only, that can
add and read backups but never delete or replace one. S3 charges a little each month for what
is stored.

Open AWS CloudShell at $CLOUDSHELL_URL
then copy everything between the two dashed lines below, paste it there and press Enter.

$PASTE_START
$(backup_cloudshell_lines)
$PASTE_END

At the end CloudShell prints the Backup AccessKeyId and SecretAccessKey. Paste them below.
STEPS
	fi
	local key_id secret
	for _ in 1 2 3; do
		read_key_id key_id "Backup AccessKeyId" || {
			echo "Skipped: backups stay on this server. Run sudo cwh3-update to set them up later."
			return 0
		}
		while :; do
			read -rsp "Backup SecretAccessKey (not shown as you paste): " secret || secret=""
			echo
			secret="${secret//[[:space:]]/}"
			[[ "$secret" =~ ^[A-Za-z0-9/+]{40}$ ]] && break
			echo "A SecretAccessKey is 40 characters. Try again."
		done
		save_backup_key "$key_id" "$secret" && return 0
	done
	echo "Skipped: backups stay on this server. Run sudo cwh3-update to try again."
}

if [[ -t 0 ]]; then
	guide_aws_key
	guide_backups
	if [[ "$console_changed" == "1" ]]; then
		log "Restarting the Console with its new settings"
		systemctl restart cwh3-console cwh3-console-worker
	fi
fi

log "Checking for a new AWS CLI release"
/opt/cwh3/bin/cwh3-tool-updates check || echo "Warning: couldn't check for a new AWS CLI release." >&2

log "Recording this setup for the Console's Updates page"
# The Console compares this with the bootstrap.sh in its own Build to tell when the server's
# setup differs from the Console's.
install -d -m 755 /var/lib/cwh3
printf 'bootstrap_sha256=%s\napplied=%s\nbuild=%s\n' \
	"$(sha256sum "${BASH_SOURCE[0]}" | cut -d ' ' -f 1)" "$(date +%s)" "$BUILD_TAG" >/var/lib/cwh3/server-setup.tmp
chmod 644 /var/lib/cwh3/server-setup.tmp
mv /var/lib/cwh3/server-setup.tmp /var/lib/cwh3/server-setup

log "Done. The Console ($BUILD_TAG) is at https://$CONSOLE_DOMAIN"
if [[ "$(user_count)" == "0" ]]; then
	echo "Create your login with:"
	echo "  sudo -u $CONSOLE_USER sh -c 'cd $CONSOLE_HOME/current && exec ./app users:create \"Your Name\" you@example.com'"
fi

if ! backups_ready; then
	echo
	echo "The nightly database backups stay on this server until they're set up to go to S3."
	echo "Run sudo cwh3-update and follow its backup step to do that."
fi

if ! github_app_ready; then
	echo
	echo "Last step: connect the Console to GitHub, so it can deploy Sites and hear about each push."
	github_app_steps
fi

if [[ -f /var/run/reboot-required ]]; then
	echo
	echo "Security updates need a reboot ($(uname -r) is running)."
	if [[ "$CONTAINER_TEST" == "1" ]]; then
		echo "Skipped in a container."
	elif [[ "$REBOOT" == "1" ]]; then
		echo "Rebooting in 1 minute; your SSH session will close. Everything starts again on its own."
		shutdown -r +1 "CWH3 bootstrap: rebooting to finish security updates" >/dev/null 2>&1
	else
		echo "Reboot soon with: sudo reboot"
	fi
fi
