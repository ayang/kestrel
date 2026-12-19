#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd -- "$script_dir/.." && pwd)"
cd "$repo_root"

out_dir="${DIST_DIR:-dist}"

usage() {
  cat <<'USAGE'
Usage: scripts/publish-release.sh <tag>

Uploads the packages in dist/ (kestrel-*.tar.gz, kestrel-*.zip, kestrel-*.dmg,
kestrel_*.deb) plus SHA256SUMS to the GitHub Release for <tag>. Creates the
release when it does not exist yet. Requires an authenticated `gh` CLI.
USAGE
}

tag="${1:-}"
if [[ -z "$tag" || "$tag" == "-h" || "$tag" == "--help" ]]; then
  usage
  exit 0
fi
if (( $# > 1 )); then
  echo "only one tag argument is supported" >&2
  usage >&2
  exit 2
fi
if [[ ! "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+([-.+][0-9A-Za-z.-]+)?$ ]]; then
  echo "tag must look like v0.1.0: $tag" >&2
  exit 2
fi

version="$(sed -n 's/^version = "\([^"]*\)".*/\1/p' Cargo.toml | head -n 1)"
if [[ -n "$version" && "$tag" != "v$version" ]]; then
  echo "warning: tag $tag does not match Cargo.toml version v$version" >&2
fi

if ! command -v gh >/dev/null 2>&1; then
  echo "the GitHub CLI (gh) is required" >&2
  exit 1
fi
if ! gh auth status >/dev/null 2>&1; then
  echo "gh is not authenticated (run: gh auth login)" >&2
  exit 1
fi

shopt -s nullglob
asset_paths=()
asset_names=()
for pattern in \
  "$out_dir"/kestrel-*.tar.gz \
  "$out_dir"/kestrel-*.zip \
  "$out_dir"/kestrel-*.dmg \
  "$out_dir"/kestrel_*.deb; do
  for file in $pattern; do
    [[ -f "$file" ]] || continue
    asset_paths+=("$file")
    asset_names+=("$(basename -- "$file")")
  done
done
if (( ${#asset_paths[@]} == 0 )); then
  echo "no release packages found in $out_dir; run the platform package scripts first" >&2
  exit 1
fi

if command -v sha256sum >/dev/null 2>&1; then
  (cd "$out_dir" && sha256sum "${asset_names[@]}" > SHA256SUMS)
else
  (cd "$out_dir" && shasum -a 256 "${asset_names[@]}" > SHA256SUMS)
fi

assets=("$out_dir/SHA256SUMS" "${asset_paths[@]}")
if gh release view "$tag" >/dev/null 2>&1; then
  gh release upload "$tag" "${assets[@]}" --clobber
else
  gh release create "$tag" "${assets[@]}" \
    --title "Kestrel $tag" \
    --generate-notes \
    --target "$(git rev-parse HEAD)"
fi