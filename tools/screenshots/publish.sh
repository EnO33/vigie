#!/usr/bin/env bash
# Publishes PNGs to the orphan branch `screenshots` as pr-<N>/<name>.png and prints one Markdown image line each.
#   publish.sh <pr-number> <png>...
# Env: VIGIE_SCREENSHOTS_REMOTE  remote name or URL (default: origin)
#      VIGIE_SCREENSHOTS_RAW_BASE  URL prefix of the raw files (default: derived from a github.com remote URL)
# The caller's checkout is never touched: the work happens in a temporary clone. Never force-pushes.
# Exit codes: 0 done, 1 refused (size, not a PNG, real profile) or push failed, 2 usage or environment error.
set -euo pipefail
die() { echo "publish.sh: $*" >&2; exit "${2:-2}"; }
refuse() { die "$1" 1; }
# 2 MiB: own policy for PR screenshots. GitHub's hard limit is 100 MiB per file in a repository
# (docs.github.com "About large files on GitHub"); raw.githubusercontent.com / image-proxy limits: not verified.
MAX_BYTES=2097152

[ $# -ge 2 ] && [[ $1 =~ ^[0-9]+$ ]] || die "usage: publish.sh <pr-number> <png>..."
pr="$1"; shift

tmp_root="$(realpath "${TMPDIR:-/tmp}")"
# The app reads XDG_DATA_HOME and XDG_CONFIG_HOME and ignores relative values: unset or relative = the real profile.
for var in XDG_DATA_HOME XDG_CONFIG_HOME; do
  val="${!var:-}"
  [[ $val == /* ]] || refuse "$var is unset or relative: refusing to run with a real profile (point it at a temporary directory)"
  case "$(realpath -m "$val")/" in
    "$tmp_root"/?*|/tmp/?*) ;;
    *) refuse "$var=$val is not under a temporary directory: refusing to run with a real profile" ;;
  esac
done

seen=""
for f in "$@"; do
  [ -f "$f" ] || die "not a file: $f"
  b="$(basename "$f")"
  [[ $b =~ ^[A-Za-z0-9._-]+$ ]] || refuse "unsafe file name (allowed: letters, digits, . _ -): $b"
  case "$seen" in *"/$b/"*) refuse "two files named $b" ;; esac
  seen="$seen/$b/"
  [ "$(stat -c %s "$f")" -le "$MAX_BYTES" ] || refuse "$f is larger than $MAX_BYTES bytes"
  [ "$(head -c 8 "$f" | od -An -tx1 | tr -d ' \n')" = 89504e470d0a1a0a ] || refuse "$f is not a PNG"
done

remote="${VIGIE_SCREENSHOTS_REMOTE:-origin}"
url="$(git remote get-url "$remote" 2>/dev/null || echo "$remote")"
raw="${VIGIE_SCREENSHOTS_RAW_BASE:-}"
if [ -z "$raw" ]; then
  slug="$(sed -nE 's#^(https://|git@|ssh://git@)github\.com[:/]([^/]+/[^/]+)$#\2#p' <<<"$url")"
  [ -n "$slug" ] || die "cannot derive the GitHub repository from '${url//\/\/*@/\/\/}'; set VIGIE_SCREENSHOTS_RAW_BASE"
  raw="https://raw.githubusercontent.com/${slug%.git}/screenshots"
fi
name="$(git config user.name || true)"; email="$(git config user.email || true)"
[ -n "$name" ] && [ -n "$email" ] || die "git user.name / user.email not configured"

work="$(mktemp -d)"; trap 'rm -rf "$work"' EXIT
rc=0
git ls-remote --exit-code --heads "$url" screenshots >/dev/null 2>&1 || rc=$?
if [ "$rc" -eq 0 ]; then
  git clone -q --depth 1 --single-branch --branch screenshots "$url" "$work/r" || die "clone failed"
elif [ "$rc" -eq 2 ]; then # 2 = reachable, no such branch
  git init -q "$work/r"
  git -C "$work/r" checkout -q --orphan screenshots
else
  die "cannot reach the remote (ls-remote exit $rc)"
fi
mkdir -p "$work/r/pr-$pr"
for f in "$@"; do cp "$f" "$work/r/pr-$pr/$(basename "$f")"; done
git -C "$work/r" add -A
if ! git -C "$work/r" diff --cached --quiet; then
  git -C "$work/r" -c user.name="$name" -c user.email="$email" commit -q -m "docs(screenshots): pr-$pr" || die "commit failed"
  git -C "$work/r" push -q "$url" screenshots:screenshots || refuse "push refused (see git's message above)"
fi
for f in "$@"; do
  b="$(basename "$f")"
  echo "![${b%.png}]($raw/pr-$pr/$b)"
done
