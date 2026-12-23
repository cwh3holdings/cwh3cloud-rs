#!/usr/bin/env bash
# Takes the package authors' email addresses and the packages' own development requirements out of
# composer.lock. Composer doesn't use either to install, and this repo's secret scan refuses email
# addresses. Run it after every `composer update` here, and on Dependabot's pull requests.
#
# Usage: server/reverb/clean-lock.sh
set -euo pipefail
lock=$(dirname "$(readlink -f "$0")")/composer.lock
cleaned=$(jq --indent 4 '(.packages, ."packages-dev") |= map(del(.authors, ."require-dev", .support.email))' "$lock")
printf '%s\n' "$cleaned" >"$lock"
