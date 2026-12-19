#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(python3 scripts/release.py status | python3 -c 'import json,sys; print(json.load(sys.stdin)["version"])')
cargo build --locked --release
mkdir -p dist
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
app="$work/AppDir"
doc="$app/usr/share/doc/tandaslibre"
icon="$app/usr/share/icons/hicolor/512x512/apps/tandaslibre.png"
desktop="$app/usr/share/applications/tandaslibre.desktop"
install -Dm755 target/release/tangodb "$app/usr/bin/tandaslibre"
install -Dm644 LICENSE "$doc/copyright"
install -m644 src/restoration/beats/LICENSE "$doc/BEATs-LICENSE.txt"
install -m644 discography/classics/LICENSE-Tango-Discographies.txt "$doc/"
mkdir -p "$(dirname "$icon")" "$(dirname "$desktop")"
convert assets/tands-libre.png -resize 512x512 "$icon"
cat > "$desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Tandas Libre
Exec=tandaslibre
Icon=tandaslibre
StartupWMClass=tandaslibre
Terminal=false
Categories=AudioVideo;Audio;Music;
EOF
desktop-file-validate "$desktop"

# Debian treats ~beta as older than the final version.
mkdir "$app/DEBIAN" "$work/debian"
touch "$work/debian/control"
deps=$(cd "$work" && dpkg-shlibdeps -O AppDir/usr/bin/tandaslibre)
cat > "$app/DEBIAN/control" <<EOF
Package: tandaslibre
Version: ${version/-beta./~beta.}
Section: sound
Priority: optional
Architecture: amd64
Maintainer: Fabien Grignoux <fgrx@users.noreply.github.com>
Depends: ${deps#shlibs:Depends=}
Description: Tango music library and DJ player
EOF
deb="dist/Tandas-Libre-$version-linux-amd64.deb"
dpkg-deb --root-owner-group --build "$app" "$deb"
dpkg-deb --info "$deb"
dpkg-deb --extract "$deb" "$work/check"
cmp target/release/tangodb "$work/check/usr/bin/tandaslibre"
rm -r "$app/DEBIAN"

# Type 2 AppImage: pinned runtime followed by the SquashFS filesystem.
ln -s usr/bin/tandaslibre "$app/AppRun"
cp "$desktop" "$icon" "$app/"
cp "$icon" "$app/.DirIcon"
image="dist/Tandas-Libre-$version-linux-x86_64.AppImage"
curl -fsSL --retry 3 -H 'Accept: application/octet-stream' \
    https://api.github.com/repos/AppImage/type2-runtime/releases/assets/657374641 -o "$work/runtime"
echo "617aa77314d57c8b8e4fae9c3f0b35af7b30d5529cb69e98f64f92510ed98a46  $work/runtime" | sha256sum -c -
mksquashfs "$app" "$work/fs" -root-owned -noappend -comp gzip
cat "$work/runtime" "$work/fs" > "$image"
chmod 755 "$image"
image="$PWD/$image"
(cd "$work" && "$image" --appimage-extract >/dev/null)
cmp target/release/tangodb "$work/squashfs-root/AppRun"
