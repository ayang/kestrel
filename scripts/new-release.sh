#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd -- "$script_dir/.." && pwd)"
cd "$repo_root"

push=0
dry_run=0
skip_checks=0
target=""

usage() {
  cat <<'USAGE'
Usage: scripts/new-release.sh <major|minor|patch|x.y.z> [options]

Bumps the version in Cargo.toml and Cargo.lock, validates the workspace
(fmt, clippy, tests), commits the version change and creates a v<version>
tag. With --push the release commit and tag are pushed to origin; pushing
the tag triggers the "Release" GitHub Actions workflow that builds all
platform packages and publishes the GitHub Release.

Arguments:
  major|minor|patch   Increment the current Cargo.toml version
  x.y.z (or vx.y.z)   Use an explicit version

Options:
  --push              Push the release commit and tag to origin
  --dry-run           Validate and print the plan without changing anything
  --skip-checks       Skip cargo fmt/clippy/test before committing
  -h, --help          Show this help

Examples:
  bash scripts/new-release.sh patch
  bash scripts/new-release.sh 0.2.0 --push
USAGE
}

while (( $# )); do
  case "$1" in
    -h|--help)
      usage
      exit 0
      ;;
    --push)
      push=1
      ;;
    --dry-run)
      dry_run=1
      ;;
    --skip-checks)
      skip_checks=1
      ;;
    -*)
      echo "unknown option: $1" >&2
      usage >&2
      exit 2
      ;;
    *)
      if [[ -n "$target" ]]; then
        echo "only one version argument is supported" >&2
        usage >&2
        exit 2
      fi
      target="$1"
      ;;
  esac
  shift
done

if [[ -z "$target" ]]; then
  usage >&2
  exit 2
fi

branch="$(git symbolic-ref --short -q HEAD || true)"
if [[ -z "$branch" ]]; then
  echo "error: detached HEAD; check out a branch before creating a release" >&2
  exit 1
fi
if ! git remote get-url origin >/dev/null 2>&1; then
  echo "error: no git remote named origin" >&2
  exit 1
fi
dirty="$(git status --porcelain)"
if [[ -n "$dirty" ]]; then
  echo "error: working tree is not clean; commit or stash changes first" >&2
  printf '%s\n' "$dirty" >&2
  exit 1
fi

current_version="$(sed -n 's/^version = "\([^"]*\)".*/\1/p' Cargo.toml | head -n 1)"
if [[ ! "$current_version" =~ ^([0-9]+)\.([0-9]+)\.([0-9]+)$ ]]; then
  echo "error: Cargo.toml version is not a simple X.Y.Z version: ${current_version:-<missing>}" >&2
  exit 1
fi
cur_major="${BASH_REMATCH[1]}"
cur_minor="${BASH_REMATCH[2]}"
cur_patch="${BASH_REMATCH[3]}"

case "$target" in
  major)
    new_version="$((10#$cur_major + 1)).0.0"
    ;;
  minor)
    new_version="${cur_major}.$((10#$cur_minor + 1)).0"
    ;;
  patch)
    new_version="${cur_major}.${cur_minor}.$((10#$cur_patch + 1))"
    ;;
  *)
    new_version="${target#v}"
    if [[ ! "$new_version" =~ ^[0-9]+\.[0-9]+\.[0-9]+([-.+][0-9A-Za-z.-]+)?$ ]]; then
      echo "error: expected major, minor, patch, x.y.z or vx.y.z; got: $target" >&2
      exit 2
    fi
    ;;
esac

if [[ "$new_version" == "$current_version" ]]; then
  echo "error: version is already $current_version" >&2
  exit 1
fi
numeric_new="${new_version%%[-+]*}"
IFS=. read -r new_major new_minor new_patch <<< "$numeric_new"
if (( 10#$new_major < 10#$cur_major \
    || (10#$new_major == 10#$cur_major && 10#$new_minor < 10#$cur_minor) \
    || (10#$new_major == 10#$cur_major && 10#$new_minor == 10#$cur_minor && 10#$new_patch <= 10#$cur_patch) )); then
  echo "error: new version $new_version must be greater than current $current_version" >&2
  exit 1
fi

tag="v$new_version"
if git rev-parse -q --verify "refs/tags/$tag" >/dev/null; then
  echo "error: tag $tag already exists locally" >&2
  exit 1
fi
if (( push )); then
  remote_tags="$(git ls-remote --tags origin "refs/tags/$tag" 2>/dev/null || true)"
  if [[ -n "$remote_tags" ]]; then
    echo "error: tag $tag already exists on origin" >&2
    exit 1
  fi
fi

if (( dry_run )); then
  echo "current version:  $current_version"
  echo "new version:      $new_version"
  echo "tag:              $tag"
  echo "branch:           $branch"
  if (( skip_checks )); then
    echo "checks:           skipped (--skip-checks)"
  else
    echo "checks:           cargo fmt/clippy/test"
  fi
  if (( push )); then
    echo "push:             origin $branch and $tag (triggers the GitHub Release workflow)"
  else
    echo "push:             not now; rerun with --push or push manually"
  fi
  exit 0
fi

cargo_tmp=""
lock_tmp=""
cleanup() {
  [[ -n "$cargo_tmp" ]] && rm -f -- "$cargo_tmp"
  [[ -n "$lock_tmp" ]] && rm -f -- "$lock_tmp"
  return 0
}
trap cleanup EXIT

cargo_tmp="$(mktemp Cargo.toml.XXXXXX)"
lock_tmp="$(mktemp Cargo.lock.XXXXXX)"

awk -v new="$new_version" '
  BEGIN { updated = 0 }
  !updated && /^version = "/ {
    sub(/^version = "[^"]*"/, "version = \"" new "\"")
    updated = 1
  }
  { print }
  END { if (!updated) exit 1 }
' Cargo.toml > "$cargo_tmp"

awk -v new="$new_version" '
  BEGIN { in_kestrel = 0; updated = 0 }
  /^\[\[package\]\]$/ { in_kestrel = 0 }
  /^name = "kestrel"$/ { in_kestrel = 1; print; next }
  in_kestrel && /^version = "/ {
    sub(/^version = "[^"]*"/, "version = \"" new "\"")
    in_kestrel = 0
    updated = 1
    print
    next
  }
  { print }
  END { if (!updated) exit 1 }
' Cargo.lock > "$lock_tmp"

mv -- "$cargo_tmp" Cargo.toml
cargo_tmp=""
mv -- "$lock_tmp" Cargo.lock
lock_tmp=""

echo "Bumping Kestrel $current_version -> $new_version"

restore_version_files() {
  git checkout -- Cargo.toml Cargo.lock
}

if (( ! skip_checks )); then
  echo "==> cargo fmt --all -- --check"
  if ! cargo fmt --all -- --check; then
    restore_version_files
    echo "error: format check failed; Cargo.toml/Cargo.lock restored" >&2
    exit 1
  fi
  echo "==> cargo clippy --all-targets --locked -- -D warnings"
  if ! cargo clippy --all-targets --locked -- -D warnings; then
    restore_version_files
    echo "error: clippy failed; Cargo.toml/Cargo.lock restored" >&2
    exit 1
  fi
  echo "==> cargo test --locked"
  test_tmp="$(mktemp -d "${TMPDIR:-/tmp}/kestrel-release-test.XXXXXX")"
  if ! KESTREL_CONFIG_DIR="$test_tmp/config" \
       KESTREL_DATA_DIR="$test_tmp/data" \
       KESTREL_CACHE_DIR="$test_tmp/cache" \
       KESTREL_IPC_PORT="${KESTREL_IPC_PORT:-$((43000 + RANDOM % 2000))}" \
       cargo test --locked; then
    rm -rf -- "$test_tmp"
    restore_version_files
    echo "error: tests failed; Cargo.toml/Cargo.lock restored" >&2
    exit 1
  fi
  rm -rf -- "$test_tmp"
fi

git add Cargo.toml Cargo.lock
git commit -m "release: $tag"
git tag -a "$tag" -m "Kestrel $tag"

echo
echo "Release $tag prepared:"
echo "  version: $current_version -> $new_version"
echo "  commit:  $(git rev-parse --short HEAD) ($(git log -1 --pretty=%s))"
echo "  tag:     $tag"

if (( push )); then
  echo "==> git push origin $branch"
  git push origin "$branch"
  echo "==> git push origin refs/tags/$tag"
  git push origin "refs/tags/$tag"
  echo
  echo "Pushed $branch and $tag. GitHub Actions will build and publish the GitHub Release."
else
  echo
  echo "Next step: push the branch and tag to let GitHub create the Release:"
  echo "  git push origin $branch"
  echo "  git push origin $tag"
fi
