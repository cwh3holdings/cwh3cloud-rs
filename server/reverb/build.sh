#!/usr/bin/env bash
# Packs the Realtime server with its Composer packages into one archive for the Console Build. The
# same code always gives the same archive, so cwh3-realtime-install can tell when nothing changed
# and leave open connections alone. For that it is built outside the git checkout, whose commit
# Composer would otherwise write into vendor/.
#
# Usage: server/reverb/build.sh OUTPUT.tar.gz
set -euo pipefail
output=$(realpath "${1:?Usage: $0 OUTPUT.tar.gz}")
source_dir=$(dirname "$(readlink -f "$0")")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

mkdir "$work/reverb"
cp -R "$source_dir"/{app,artisan,bootstrap,config,composer.json,composer.lock} "$work/reverb/"
cd "$work/reverb"
composer audit --locked --no-interaction
composer install --no-dev --no-interaction --no-progress --no-scripts --no-plugins --classmap-authoritative
tar --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner --mode=u=rwX,go=rX -cf - . | gzip -n9 >"$output"
echo "Built $output ($(du -h "$output" | cut -f1))"
