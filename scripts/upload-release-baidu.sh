#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd -- "$script_dir/.." && pwd)"
cd "$repo_root"

repo=""
remote_dir="/分享/kestrel"
latest_name="latest"
local_dir=""
policy="${BAIDUPCS_POLICY:-overwrite}"
pcs="${BAIDUPCS_GO:-BaiduPCS-Go}"

usage() {
  cat <<'USAGE'
Usage: scripts/upload-release-baidu.sh [options]

Downloads the assets of the latest GitHub Release and uploads them to Baidu
Netdisk with BaiduPCS-Go (https://github.com/qjfoidnh/BaiduPCS-Go).

Remote layout:
  <remote-dir>/<tag>/      one directory per release version (kept)
  <remote-dir>/<latest>/   always holds the latest release; old files are
                           removed before the new release is placed there

Options:
  --repo <owner/repo>   GitHub repository (default: parsed from git origin)
  --remote-dir <path>   Baidu Netdisk root directory (default: /分享/kestrel)
  --latest-name <name>  Name of the "latest" subdirectory under
                        <remote-dir> (default: latest)
  --local-dir <dir>     Keep downloaded assets in <dir> (default: temp dir)
  --policy <name>       BaiduPCS-Go upload policy: skip, overwrite, rsync
                        (default: overwrite; pass "" to omit the flag for
                        BaiduPCS-Go versions older than v4.0.0)
  --pcs <path>          BaiduPCS-Go executable (default: $BAIDUPCS_GO or
                        "BaiduPCS-Go" from PATH)

Environment:
  GITHUB_TOKEN / GH_TOKEN  Optional GitHub token for API calls (used when the
                           GitHub CLI `gh` is unavailable or not logged in)
  BAIDUPCS_GO              Default BaiduPCS-Go executable
  BAIDUPCS_POLICY          Default upload policy

The latest Release is fetched with the authenticated `gh` CLI when available,
otherwise via the GitHub REST API (with GITHUB_TOKEN/GH_TOKEN, or anonymous).
`gh auth login` is recommended to avoid anonymous API rate limits.

Requirements: curl, jq or python3, and an already logged-in BaiduPCS-Go
(run `BaiduPCS-Go login -bduss=... -stoken=...` once beforehand).
USAGE
}

while (($#)); do
  case "$1" in
    --repo)
      repo="${2:?--repo requires a value}"
      shift 2
      ;;
    --remote-dir)
      remote_dir="${2:?--remote-dir requires a value}"
      shift 2
      ;;
    --latest-name)
      latest_name="${2:?--latest-name requires a value}"
      shift 2
      ;;
    --local-dir)
      local_dir="${2:?--local-dir requires a value}"
      shift 2
      ;;
    --policy)
      policy="${2-}"
      shift 2
      ;;
    --pcs)
      pcs="${2:?--pcs requires a value}"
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

if [[ -z "$repo" ]]; then
  remote_url="$(git remote get-url origin 2>/dev/null || true)"
  case "$remote_url" in
    https://github.com/*) repo="${remote_url#https://github.com/}" ;;
    git@github.com:*) repo="${remote_url#git@github.com:}" ;;
    ssh://git@github.com/*) repo="${remote_url#ssh://git@github.com/}" ;;
  esac
  repo="${repo%.git}"
fi
if [[ ! "$repo" =~ ^[A-Za-z0-9._-]+/[A-Za-z0-9._-]+$ ]]; then
  echo "could not determine GitHub repository; pass --repo <owner/repo>" >&2
  exit 2
fi

if [[ "$remote_dir" != /* || "$remote_dir" == *".."* || "$remote_dir" == *"//"* ]]; then
  echo "remote directory must be an absolute Netdisk path without '..': $remote_dir" >&2
  exit 2
fi
remote_dir="${remote_dir%/}"
if [[ -z "$remote_dir" ]]; then
  echo "remote directory must not be the filesystem root" >&2
  exit 2
fi
if [[ ! "$latest_name" =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ ]]; then
  echo "latest directory name must be a single safe path component: $latest_name" >&2
  exit 2
fi

case "$policy" in
  ""|skip|overwrite|rsync) ;;
  *)
    echo "unsupported upload policy: $policy (expected skip, overwrite or rsync)" >&2
    exit 2
    ;;
esac

if ! command -v curl >/dev/null 2>&1; then
  echo "curl is required" >&2
  exit 1
fi
if ! command -v jq >/dev/null 2>&1 && ! command -v python3 >/dev/null 2>&1; then
  echo "jq or python3 is required to parse the GitHub API response" >&2
  exit 1
fi
if [[ ! -x "$pcs" ]] && ! command -v "$pcs" >/dev/null 2>&1; then
  echo "BaiduPCS-Go not found: $pcs (install it or pass --pcs <path>)" >&2
  exit 1
fi

token="${GITHUB_TOKEN:-${GH_TOKEN:-}}"

work_dir="$local_dir"
owns_work_dir=0
if [[ -z "$work_dir" ]]; then
  work_dir="$(mktemp -d)"
  owns_work_dir=1
fi
cleanup() {
  if (( owns_work_dir )); then
    rm -rf -- "$work_dir"
  fi
}
trap cleanup EXIT
mkdir -p "$work_dir"

release_json="$work_dir/.release.json"
fetch_release() {
  if command -v gh >/dev/null 2>&1 && gh auth status >/dev/null 2>&1; then
    gh api "repos/$repo/releases/latest" > "$release_json" && return 0
  fi
  local api_headers=(
    -H "Accept: application/vnd.github+json"
    -H "X-GitHub-Api-Version: 2022-11-28"
  )
  if [[ -n "$token" ]]; then
    api_headers+=(-H "Authorization: Bearer $token")
  fi
  curl -fsSL --retry 3 --connect-timeout 15 "${api_headers[@]}" \
    "https://api.github.com/repos/$repo/releases/latest" -o "$release_json"
}
if ! fetch_release; then
  echo "failed to fetch the latest release for $repo" >&2
  if [[ -z "$token" ]] && { ! command -v gh >/dev/null 2>&1 || ! gh auth status >/dev/null 2>&1; }; then
    echo "hint: run 'gh auth login' or set GITHUB_TOKEN/GH_TOKEN (anonymous API calls are rate limited)" >&2
  fi
  exit 1
fi

parse_release() {
  if command -v jq >/dev/null 2>&1; then
    jq -r '"TAG\t" + (.tag_name // ""),
      (.assets[]? | "ASSET\t" + .name + "\t" + .browser_download_url)' "$release_json"
  else
    python3 - "$release_json" <<'PY'
import json
import sys

with open(sys.argv[1], encoding="utf-8") as fh:
    data = json.load(fh)
print("TAG\t" + str(data.get("tag_name") or ""))
for asset in data.get("assets") or []:
    print("ASSET\t%s\t%s" % (asset.get("name", ""), asset.get("browser_download_url", "")))
PY
  fi
}

tag=""
asset_names=()
asset_urls=()
while IFS=$'\t' read -r kind name url; do
  case "$kind" in
    TAG)
      tag="$name"
      ;;
    ASSET)
      if [[ ! "$name" =~ ^[A-Za-z0-9._+-]+$ ]]; then
        echo "refusing asset with unexpected name: $name" >&2
        exit 1
      fi
      case "$url" in
        https://github.com/*|https://objects.githubusercontent.com/*|https://release-assets.githubusercontent.com/*) ;;
        *)
          echo "refusing asset URL outside GitHub: $name" >&2
          exit 1
          ;;
      esac
      asset_names+=("$name")
      asset_urls+=("$url")
      ;;
    *) ;;
  esac
done < <(parse_release)

if [[ -z "$tag" ]]; then
  echo "no latest release found for $repo" >&2
  exit 1
fi
if [[ ! "$tag" =~ ^[A-Za-z0-9][A-Za-z0-9._+-]*$ ]]; then
  echo "refusing release tag with unexpected characters: $tag" >&2
  exit 1
fi
if (( ${#asset_names[@]} == 0 )); then
  echo "release $tag has no downloadable assets" >&2
  exit 1
fi

echo "Latest release of $repo: $tag (${#asset_names[@]} assets)"

local_paths=()
for i in "${!asset_names[@]}"; do
  name="${asset_names[$i]}"
  target="$work_dir/$name"
  echo "Downloading $name"
  if ! curl -fsSL --retry 3 --connect-timeout 15 -o "$target" "${asset_urls[$i]}"; then
    echo "failed to download $name" >&2
    exit 1
  fi
  local_paths+=("$target")
done

if [[ -f "$work_dir/SHA256SUMS" ]]; then
  if command -v sha256sum >/dev/null 2>&1; then
    (cd "$work_dir" && sha256sum -c SHA256SUMS >/dev/null) || {
      echo "checksum verification failed" >&2
      exit 1
    }
    echo "Checksums verified"
  elif command -v shasum >/dev/null 2>&1; then
    (cd "$work_dir" && shasum -a 256 -c SHA256SUMS >/dev/null) || {
      echo "checksum verification failed" >&2
      exit 1
    }
    echo "Checksums verified"
  fi
fi

if ! "$pcs" who 2>&1 | grep -q "当前帐号"; then
  echo "BaiduPCS-Go is not logged in; run: $pcs login -bduss=... -stoken=..." >&2
  exit 1
fi

# BaiduPCS-Go exits with status 0 even when ls/mkdir/rm/cp fail, so these
# helpers inspect the command output instead of the exit code.
pcs_ls_exists() {
  local out
  out="$("$pcs" ls "$1" 2>&1 || true)"
  [[ "$out" == *"当前目录:"* ]]
}

ensure_remote_dir() {
  local dir="$1"
  if pcs_ls_exists "$dir"; then
    return 0
  fi
  echo "Creating Netdisk directory $dir"
  local parts=()
  local current=""
  IFS='/' read -ra parts <<< "${dir#/}"
  for part in "${parts[@]}"; do
    [[ -z "$part" ]] && continue
    current="$current/$part"
    "$pcs" mkdir "$current" >/dev/null 2>&1 || true
  done
  pcs_ls_exists "$dir"
}

clear_remote_dir() {
  local dir="$1"
  local out
  out="$("$pcs" rm "$dir/*" 2>&1 || true)"
  if [[ "$out" == *"操作成功"* ]]; then
    return 0
  fi
  # Removing a wildcard that matches nothing reports param error / 文件不存在.
  if [[ "$out" == *"param error"* || "$out" == *"文件不存在"* || "$out" == *"未找到"* ]]; then
    return 0
  fi
  echo "failed to clear $dir: $out" >&2
  return 1
}

copy_remote_files() {
  local out
  out="$("$pcs" cp "$@" 2>&1 || true)"
  if [[ "$out" == *"操作成功"* ]]; then
    return 0
  fi
  echo "$out" >&2
  return 1
}

version_dir="$remote_dir/$tag"
latest_dir="$remote_dir/$latest_name"

if ! ensure_remote_dir "$version_dir"; then
  echo "failed to create Netdisk directory: $version_dir" >&2
  exit 1
fi
if ! ensure_remote_dir "$latest_dir"; then
  echo "failed to create Netdisk directory: $latest_dir" >&2
  exit 1
fi

upload_args=()
if [[ -n "$policy" ]]; then
  upload_args=(--policy "$policy")
fi

echo "Uploading ${#local_paths[@]} asset(s) to $version_dir"
"$pcs" upload ${upload_args[@]+"${upload_args[@]}"} "${local_paths[@]}" "$version_dir"

echo "Clearing previous files in $latest_dir"
if ! clear_remote_dir "$latest_dir"; then
  exit 1
fi

copy_paths=()
for name in "${asset_names[@]}"; do
  copy_paths+=("$version_dir/$name")
done
echo "Copying release $tag to $latest_dir"
if ! copy_remote_files "${copy_paths[@]}" "$latest_dir"; then
  echo "copy failed, uploading assets directly to $latest_dir" >&2
  "$pcs" upload ${upload_args[@]+"${upload_args[@]}"} "${local_paths[@]}" "$latest_dir"
fi

echo "Uploaded release $tag to $version_dir and $latest_dir"