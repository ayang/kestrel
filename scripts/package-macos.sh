#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd -- "$script_dir/.." && pwd)"
cd "$repo_root"

version="${VERSION:-}"
binary="target/release/kestrel"
out_dir="${DIST_DIR:-dist}"

usage() {
  cat <<'USAGE'
Usage: scripts/package-macos.sh [--version <version>] [--binary <path>] [--out-dir <dir>]

Builds macOS release packages (tar.gz and, when hdiutil is available, .dmg)
from an already built Kestrel binary. Run `cargo build --release --locked` first.
USAGE
}

while (($#)); do
  case "$1" in
    --version)
      version="${2:?--version requires a value}"
      shift 2
      ;;
    --binary)
      binary="${2:?--binary requires a value}"
      shift 2
      ;;
    --out-dir)
      out_dir="${2:?--out-dir requires a value}"
      shift 2
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "unknown argument: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

if [[ -z "$version" ]]; then
  version="$(sed -n 's/^version = "\([^"]*\)".*/\1/p' Cargo.toml | head -n 1)"
fi
if [[ -z "$version" ]]; then
  echo "could not determine version from Cargo.toml" >&2
  exit 1
fi
if [[ ! -f "$binary" ]]; then
  echo "binary not found: $binary (run cargo build --release --locked first)" >&2
  exit 1
fi

arch="$(uname -m)"
case "$arch" in
  arm64|aarch64) arch="arm64" ;;
  x86_64|amd64) arch="x86_64" ;;
esac

mkdir -p "$out_dir"
work_dir="$(mktemp -d)"
trap 'rm -rf -- "$work_dir"' EXIT

package_name="kestrel-${version}-macos-${arch}"
stage="$work_dir/$package_name"
app_dir="$stage/Kestrel.app"
mkdir -p "$app_dir/Contents/MacOS" "$app_dir/Contents/Resources"
install -m 755 "$binary" "$app_dir/Contents/MacOS/kestrel"
install -m 644 LICENSE "$stage/LICENSE"
install -m 644 README.md "$stage/README.md"

icon_png="$work_dir/kestrel-1024.png"
cargo run --quiet --release --locked --example export_icon -- "$icon_png" 1024

icon_key=""
if command -v sips >/dev/null 2>&1 && command -v iconutil >/dev/null 2>&1; then
  iconset="$work_dir/kestrel.iconset"
  mkdir -p "$iconset"
  for spec in \
    "16 icon_16x16.png" \
    "32 icon_16x16@2x.png" \
    "32 icon_32x32.png" \
    "64 icon_32x32@2x.png" \
    "128 icon_128x128.png" \
    "256 icon_128x128@2x.png" \
    "256 icon_256x256.png" \
    "512 icon_256x256@2x.png" \
    "512 icon_512x512.png" \
    "1024 icon_512x512@2x.png"; do
    size="${spec%% *}"
    name="${spec#* }"
    sips -z "$size" "$size" "$icon_png" --out "$iconset/$name" >/dev/null
  done
  if iconutil -c icns "$iconset" -o "$app_dir/Contents/Resources/kestrel.icns" >/dev/null 2>&1; then
    icon_key='  <key>CFBundleIconFile</key>
  <string>kestrel</string>'
  fi
fi

cat > "$app_dir/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleDisplayName</key>
  <string>Kestrel</string>
  <key>CFBundleExecutable</key>
  <string>kestrel</string>
  <key>CFBundleIdentifier</key>
  <string>dev.kestrel.Kestrel</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>Kestrel</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>$version</string>
  <key>CFBundleVersion</key>
  <string>$version</string>
  <key>LSMinimumSystemVersion</key>
  <string>11.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
$icon_key
</dict>
</plist>
PLIST

# Ad-hoc signing only; release builds are not Developer ID signed or notarized.
if command -v codesign >/dev/null 2>&1; then
  codesign --force --deep --sign - "$app_dir" >/dev/null 2>&1 || true
fi

tar -C "$work_dir" -czf "$out_dir/$package_name.tar.gz" "$package_name"
echo "Created $out_dir/$package_name.tar.gz"

if command -v hdiutil >/dev/null 2>&1; then
  dmg_stage="$work_dir/dmg"
  mkdir -p "$dmg_stage"
  cp -R "$app_dir" "$dmg_stage/Kestrel.app"
  ln -s /Applications "$dmg_stage/Applications"
  install -m 644 LICENSE "$dmg_stage/LICENSE"
  install -m 644 README.md "$dmg_stage/README.md"
  hdiutil create -quiet -volname "Kestrel" -srcfolder "$dmg_stage" -ov -format UDZO \
    "$out_dir/$package_name.dmg"
  echo "Created $out_dir/$package_name.dmg"
fi