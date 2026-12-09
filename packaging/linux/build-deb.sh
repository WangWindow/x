#!/usr/bin/env bash
# Builds a Debian package from an already-built x binary.
set -euo pipefail

if [[ $# -ne 4 ]]; then
    echo "usage: $0 <x-binary> <version> <amd64|arm64> <output-dir>" >&2
    exit 2
fi

binary=$1
version=$2
architecture=$3
output_dir=$4

case "$architecture" in
    amd64 | arm64) ;;
    *)
        echo "unsupported Debian architecture: $architecture" >&2
        exit 2
        ;;
esac
case "$version" in
    *[!0-9A-Za-z.+~-]* | "")
        echo "invalid package version: $version" >&2
        exit 2
        ;;
esac

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
package_root=$(mktemp -d "${TMPDIR:-/tmp}/x-deb.XXXXXX")
cleanup() {
    rm -rf -- "$package_root"
}
trap cleanup EXIT

install -Dm755 "$binary" "$package_root/usr/bin/x"
install -Dm644 "$root/packaging/linux/x.desktop" \
    "$package_root/usr/share/applications/x.desktop"
install -Dm644 "$root/assets/x.svg" \
    "$package_root/usr/share/icons/hicolor/scalable/apps/x.svg"
install -Dm644 "$root/assets/x.png" \
    "$package_root/usr/share/icons/hicolor/256x256/apps/x.png"

doc_dir="$package_root/usr/share/doc/x"
install -Dm644 "$root/LICENSE" "$doc_dir/copyright"
install -Dm644 "$root/THIRD_PARTY_NOTICES.md" "$doc_dir/THIRD_PARTY_NOTICES.md"
install -Dm644 "$root/crates/format7z/native/sdk/DOC/License.txt" \
    "$doc_dir/licenses/7zip/License.txt"
install -Dm644 "$root/crates/format7z/native/sdk/DOC/copying.txt" \
    "$doc_dir/licenses/7zip/copying.txt"
install -Dm644 "$root/crates/format7z/native/sdk/DOC/unRarLicense.txt" \
    "$doc_dir/licenses/7zip/unRarLicense.txt"

{
    printf 'x (%s) unstable; urgency=medium\n\n' "$version"
    printf '  * Release %s.\n\n' "$version"
    printf ' -- WangWindow <WangWindow@users.noreply.github.com>  %s\n' "$(date -R)"
} | gzip -9n > "$doc_dir/changelog.gz"

installed_kib=$(du -sk "$package_root/usr" | cut -f1)
mkdir -p "$package_root/DEBIAN"
cat > "$package_root/DEBIAN/control" <<EOF
Package: x
Version: $version
Section: utils
Priority: optional
Architecture: $architecture
Maintainer: WangWindow <WangWindow@users.noreply.github.com>
Installed-Size: $installed_kib
Depends: libc6 (>= 2.39), libstdc++6, libgcc-s1, libfontconfig1, libfreetype6, libwayland-client0, libwayland-cursor0, libwayland-egl1, libx11-6, libx11-xcb1, libxcb1, libxcb-render0, libxcb-shape0, libxcb-xfixes0, libxcb-xkb1, libxkbcommon0, libxkbcommon-x11-0, libxcursor1, libxi6, libxinerama1, libxrandr2, libxrender1
Recommends: xdg-utils
Homepage: https://github.com/WangWindow/x
Description: Bandizip-style archive manager for Linux
 x is a Linux archive manager built on the embedded 7-Zip Format7zF
 engine, with a CPUI desktop interface and a command-line interface.
 It reads and writes 7z and ZIP archives and reads other common formats.
EOF

cat > "$package_root/DEBIAN/postinst" <<'EOF'
#!/bin/sh
set -e
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database -q /usr/share/applications || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor || true
fi
exit 0
EOF
cp "$package_root/DEBIAN/postinst" "$package_root/DEBIAN/postrm"
chmod 755 "$package_root/DEBIAN/postinst" "$package_root/DEBIAN/postrm"

(
    cd "$package_root"
    find usr -type f -print0 | sort -z | xargs -0 md5sum > DEBIAN/md5sums
)

chmod 755 "$package_root"
mkdir -p "$output_dir"
package="$output_dir/x_${version}_${architecture}.deb"
rm -f -- "$package"
dpkg-deb --build --root-owner-group -Zxz "$package_root" "$package" >/dev/null
printf '%s\n' "$package"
