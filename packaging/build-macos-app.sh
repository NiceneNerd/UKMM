#!/usr/bin/env bash
# Build a macOS application bundle for a cargo-dist target.
set -euo pipefail

usage() {
    echo "usage: $0 <target-triple> [output-directory]" >&2
    exit 2
}

[[ $# -ge 1 && $# -le 2 ]] || usage
target="$1"
output_dir="${2:-target/distrib}"

case "$target" in
    x86_64-apple-darwin|aarch64-apple-darwin) ;;
    *)
        echo "unsupported macOS target: $target" >&2
        exit 2
        ;;
esac

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd -- "$script_dir/.." && pwd)"
output_dir="$(mkdir -p "$output_dir" && cd -- "$output_dir" && pwd)"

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

work_dir="$(mktemp -d)"
trap 'rm -rf "$work_dir"' EXIT
bundle="$work_dir/U-King Mod Manager.app"
mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Resources"

install -m755 "$binary_dir/ukmm" "$bundle/Contents/MacOS/ukmm"
install -m755 "$binary_dir/ukmm-legacy" "$bundle/Contents/MacOS/ukmm-legacy"
install -m644 "$repo_root/assets/ukmm.icns" "$bundle/Contents/Resources/ukmm.icns"
install -m644 "$repo_root/README.md" "$bundle/Contents/Resources/README.md"
install -m644 "$repo_root/LICENSE" "$bundle/Contents/Resources/LICENSE"

sed \
    -e "s/@VERSION@/$version/g" \
    -e "s/@YEAR@/$(date +%Y)/g" \
    "$repo_root/packaging/macos/Info.plist" \
    > "$bundle/Contents/Info.plist"

if command -v plutil >/dev/null 2>&1; then
    plutil -lint "$bundle/Contents/Info.plist" >/dev/null
fi

archive_path="$output_dir/ukmm_${version}_${target}.app.zip"
rm -f "$archive_path"
if command -v ditto >/dev/null 2>&1; then
    ditto -c -k --sequesterRsrc --keepParent "$bundle" "$archive_path"
else
    (
        cd "$work_dir"
        zip -qry "$archive_path" "U-King Mod Manager.app"
    )
fi

(
    cd "$output_dir"
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$(basename "$archive_path")" > "$(basename "$archive_path").sha256"
    else
        shasum -a 256 "$(basename "$archive_path")" > "$(basename "$archive_path").sha256"
    fi
)

echo "$archive_path"
