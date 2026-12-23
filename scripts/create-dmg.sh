#!/bin/sh
set -eu
# Usage: sh scripts/create-dmg.sh "/path/Tanda Libre.app" /path/output.dmg
work=$(mktemp -d "${TMPDIR:-/tmp}/tanda-dmg.XXXXXX")
trap 'rm -r "$work"' EXIT
scripts=$(dirname "$0")
swift "$scripts/dmg-background.swift" "$work"
python3 -m venv "$work/env"
"$work/env/bin/pip" install --disable-pip-version-check \
    dmgbuild==1.6.5 ds-store==1.3.1 mac-alias==2.2.2
for attempt in 1 2 3; do
    if "$work/env/bin/dmgbuild" -s "$scripts/dmg-settings.py" \
        -D "app=$1" -D "work=$work" "Tanda Libre" "$work/$attempt.dmg"; then
        hdiutil verify "$work/$attempt.dmg"
        mv "$work/$attempt.dmg" "$2"
        break
    fi
    [ "$attempt" -lt 3 ] || exit 1
    sleep "$((attempt * 5))"
done
