#!/usr/bin/env bash
# Build the Linux Debian package for a cargo-dist target.
set -euo pipefail

usage() {
    echo "usage: $0 <target-triple> [output-directory]" >&2
    exit 2
}

[[ $# -ge 1 && $# -le 2 ]] || usage
target="$1"
output_dir="${2:-target/distrib}"

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd -- "$script_dir/.." && pwd)"
output_dir="$(mkdir -p "$output_dir" && cd -- "$output_dir" && pwd)"

case "$target" in
    x86_64-unknown-linux-gnu) architecture="amd64" ;;
    aarch64-unknown-linux-gnu) architecture="arm64" ;;
    *)
        echo "unsupported Debian target: $target" >&2
        exit 2
        ;;
esac

version="$(
    awk '
        /^\[workspace\.package\]$/ { in_section = 1; next }
        in_section && /^\[/ { exit }
        in_section && /^version[[:space:]]*=/ {
            gsub(/^version[[:space:]]*=[[:space:]]*"|"[[:space:]]*$/, "")
            print
            exit
        }
    ' "$repo_root/Cargo.toml"
)"
[[ -n "$version" ]] || {
    echo "could not read the workspace package version" >&2
    exit 1
}

cargo_target_dir="$(
    cargo metadata --no-deps --format-version 1 --manifest-path "$repo_root/Cargo.toml" |
        if command -v jq >/dev/null 2>&1; then
            jq -r '.target_directory'
        else
            sed -nE 's/.*"target_directory":"([^"]*)".*/\1/p'
        fi
)"
[[ -n "$cargo_target_dir" ]] || cargo_target_dir="$repo_root/target"
host_target="$(rustc -vV | sed -n 's/^host: //p')"

binary_dir=""
if [[ "$target" == "$host_target" ]]; then
    candidates=(
        "$cargo_target_dir/distrib/$target"
        "$cargo_target_dir/$target/dist"
        "$cargo_target_dir/$target/release"
        "$cargo_target_dir/release"
        "$repo_root/target/distrib/$target"
        "$repo_root/target/$target/dist"
        "$repo_root/target/$target/release"
        "$repo_root/target/release"
    )
else
    candidates=(
        "$cargo_target_dir/distrib/$target"
        "$cargo_target_dir/$target/dist"
        "$cargo_target_dir/$target/release"
        "$repo_root/target/distrib/$target"
        "$repo_root/target/$target/dist"
        "$repo_root/target/$target/release"
    )
fi
for candidate in "${candidates[@]}"; do
    if [[ -x "$candidate/ukmm" && -x "$candidate/ukmm-legacy" ]]; then
        binary_dir="$candidate"
        break
    fi
done
[[ -n "$binary_dir" ]] || {
    echo "could not find ukmm and ukmm-legacy for $target" >&2
    exit 1
}

package_root="$(mktemp -d)"
trap 'rm -rf "$package_root"' EXIT

install -Dm755 "$binary_dir/ukmm" "$package_root/usr/bin/ukmm"
install -Dm755 "$binary_dir/ukmm-legacy" "$package_root/usr/bin/ukmm-legacy"
install -Dm644 \
    "$repo_root/packaging/linux/ukmm.desktop" \
    "$package_root/usr/share/applications/ukmm.desktop"
install -Dm644 \
    "$repo_root/assets/ukmm.png" \
    "$package_root/usr/share/icons/hicolor/256x256/apps/ukmm.png"
install -Dm644 "$repo_root/README.md" "$package_root/usr/share/doc/ukmm/README.md"
install -Dm644 "$repo_root/LICENSE" "$package_root/usr/share/doc/ukmm/copyright"

mkdir -p "$package_root/DEBIAN"
installed_size="$(
    du -sk "$package_root" | awk '{ print $1 }'
)"
cat > "$package_root/DEBIAN/control" <<EOF
Package: ukmm
Version: $version
Section: games
Priority: optional
Architecture: $architecture
Depends: libvulkan1, libgtk-3-0
Recommends: mesa-vulkan-drivers
Installed-Size: $installed_size
Maintainer: Caleb Smith <c.smith@tuta.io>
Homepage: https://github.com/NiceneNerd/UKMM
Description: Manage and merge Breath of the Wild mods
 U-King Mod Manager installs, configures, and merges mods for The Legend of
 Zelda: Breath of the Wild on Wii U and Switch.
 .
 The ukmm executable uses GPUI and requires a working Vulkan driver on Linux.
 The ukmm-legacy executable is included as an EGUI/OpenGL fallback.
EOF

(
    cd "$package_root"
    find usr -type f -print0 | sort -z | xargs -0 md5sum
) > "$package_root/DEBIAN/md5sums"

package_path="$output_dir/ukmm_${version}_${architecture}.deb"
dpkg-deb --build --root-owner-group "$package_root" "$package_path" >/dev/null
(
    cd "$output_dir"
    sha256sum "$(basename "$package_path")" > "$(basename "$package_path").sha256"
)

echo "$package_path"
