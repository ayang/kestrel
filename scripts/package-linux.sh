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
Usage: scripts/package-linux.sh [--version <version>] [--binary <path>] [--out-dir <dir>]

Builds Linux release packages (tar.gz and, when dpkg-deb is available, .deb)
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
  x86_64)
    arch_label="x86_64"
    deb_arch="amd64"
    ;;
  aarch64|arm64)
    arch_label="aarch64"
    deb_arch="arm64"
    ;;
  *)
    arch_label="$arch"
    deb_arch="$arch"
    ;;
esac

mkdir -p "$out_dir"
work_dir="$(mktemp -d)"
trap 'rm -rf -- "$work_dir"' EXIT

icon_png="$work_dir/kestrel.png"
cargo run --quiet --release --locked --example export_icon -- "$icon_png" 256

package_name="kestrel-${version}-linux-${arch_label}"
stage_root="$work_dir/$package_name"
mkdir -p "$stage_root"
install -m 755 "$binary" "$stage_root/kestrel"
install -m 644 LICENSE "$stage_root/LICENSE"
install -m 644 README.md "$stage_root/README.md"
install -m 644 "$icon_png" "$stage_root/dev.kestrel.Kestrel.png"

cat > "$stage_root/dev.kestrel.Kestrel.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=Kestrel
Comment=Fast, local-first, cross-platform desktop launcher
Exec=kestrel
Icon=dev.kestrel.Kestrel
Terminal=false
Categories=Utility;
StartupNotify=false
DESKTOP

cat > "$stage_root/install.sh" <<'INSTALL'
#!/bin/sh
set -eu
here="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
prefix="${PREFIX:-$HOME/.local}"
install -d "$prefix/bin" "$prefix/share/applications" "$prefix/share/icons/hicolor/256x256/apps"
install -m 755 "$here/kestrel" "$prefix/bin/kestrel"
install -m 644 "$here/dev.kestrel.Kestrel.desktop" "$prefix/share/applications/dev.kestrel.Kestrel.desktop"
install -m 644 "$here/dev.kestrel.Kestrel.png" "$prefix/share/icons/hicolor/256x256/apps/dev.kestrel.Kestrel.png"
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "$prefix/share/applications" >/dev/null 2>&1 || true
fi
printf 'Installed Kestrel to %s\n' "$prefix/bin/kestrel"
INSTALL
chmod 755 "$stage_root/install.sh"

tar -C "$work_dir" --owner=0 --group=0 --numeric-owner \
  -czf "$out_dir/$package_name.tar.gz" "$package_name"
echo "Created $out_dir/$package_name.tar.gz"

if command -v dpkg-deb >/dev/null 2>&1; then
  deb_root="$work_dir/deb-root"
  mkdir -p \
    "$deb_root/DEBIAN" \
    "$deb_root/usr/bin" \
    "$deb_root/usr/share/applications" \
    "$deb_root/usr/share/icons/hicolor/256x256/apps" \
    "$deb_root/usr/share/doc/kestrel"
  install -m 755 "$binary" "$deb_root/usr/bin/kestrel"
  install -m 644 "$stage_root/dev.kestrel.Kestrel.desktop" \
    "$deb_root/usr/share/applications/dev.kestrel.Kestrel.desktop"
  install -m 644 "$icon_png" \
    "$deb_root/usr/share/icons/hicolor/256x256/apps/dev.kestrel.Kestrel.png"
  install -m 644 LICENSE "$deb_root/usr/share/doc/kestrel/copyright"
  install -m 644 README.md "$deb_root/usr/share/doc/kestrel/README.md"

  installed_size="$(du -sk "$deb_root/usr" | cut -f1)"
  cat > "$deb_root/DEBIAN/control" <<CONTROL
Package: kestrel
Version: $version
Section: utils
Priority: optional
Architecture: $deb_arch
Installed-Size: $installed_size
Maintainer: Kestrel Maintainers <maintainers@kestrel.invalid>
Description: Fast, local-first, cross-platform desktop launcher
 Kestrel is a keyboard-first desktop launcher with an embedded JavaScript
 extension engine. It indexes applications and files locally and keeps user
 data on the local machine.
CONTROL

  cat > "$deb_root/DEBIAN/postinst" <<'POSTINST'
#!/bin/sh
set -e
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database /usr/share/applications >/dev/null 2>&1 || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -q /usr/share/icons/hicolor >/dev/null 2>&1 || true
fi
POSTINST
  chmod 755 "$deb_root/DEBIAN/postinst"

  dpkg-deb --root-owner-group --build "$deb_root" \
    "$out_dir/kestrel_${version}_${deb_arch}.deb" >/dev/null
  echo "Created $out_dir/kestrel_${version}_${deb_arch}.deb"
fi