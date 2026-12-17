#!/bin/sh
set -eu
pid=$1
format=$2
app=$3
package=$4
work=$5
hash=$6
stage=''
case "$work" in */tandas-update-*) ;; *) exit 1 ;; esac
for _ in $(seq 1 120); do
    kill -0 "$pid" 2>/dev/null || break
    sleep 1
done
if kill -0 "$pid" 2>/dev/null; then exit 1; fi

start() {
    if [ "$format" = zip ]; then
        /usr/bin/open "$app"
    else
        "$app" </dev/null >/dev/null 2>&1 &
        child=$!
        sleep 1
        kill -0 "$child" 2>/dev/null || wait "$child"
    fi
}
fallback() {
    if [ -n "${stage:-}" ] && [ ! -e "$stage/previous" ]; then
        rm -rf "$stage"
    fi
    if [ "$format" = zip ]; then
        /usr/bin/open "$work"
    else
        xdg-open "$work" || true
    fi
    start
    exit 1
}
if [ "$format" = zip ]; then
    actual=$(/usr/bin/shasum -a 256 < "$package")
else
    actual=$(sha256sum < "$package")
fi
if [ "${actual%% *}" != "$hash" ]; then start; exit 1; fi
if [ "$format" = deb ]; then
    pkexec /usr/bin/dpkg --install "$package" || fallback
    start
else
    # Stage beside the running bundle so both renames stay on one filesystem.
    stage=$(mktemp -d "$(dirname "$app")/.tandas-update.XXXXXXXX") || fallback
    if [ "$format" = zip ]; then
        next="$stage/Tandas Libre.app"
        /usr/bin/ditto -x -k "$package" "$stage" || fallback
        /usr/bin/codesign --verify --strict "$next" || fallback
    else
        next="$stage/next"
        cp "$package" "$next" || fallback
        chmod 755 "$next" || fallback
    fi
    mv "$app" "$stage/previous" || fallback
    if ! mv "$next" "$app" || ! start; then
        if [ -e "$app" ]; then mv "$app" "$stage/failed"; fi
        mv "$stage/previous" "$app"
        fallback
    fi
    rm -rf "$stage"
fi
rm -rf "$work"
