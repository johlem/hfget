#!/usr/bin/env bash
set -euo pipefail
die() { echo "$*" >&2; exit 1; }
(( EUID != 0 )) || die "Run hfget without sudo."
current=$1
cfg=${XDG_CONFIG_HOME:-"$HOME/.config"}/hfget
source_ref=${2:-${HFGET_UPDATE_SOURCE:-}}
if [[ -z $source_ref && -f $cfg/source ]]; then source_ref=$(cat "$cfg/source"); fi
source_ref=${source_ref:-github:johlem/hfget}
[[ $source_ref != *$'\n'* ]] || die "Invalid source"
case "$source_ref" in
  github:*|gitlab:*|git+https://*|path:/*) ;;
  *) [[ -f "$source_ref/flake.nix" ]] || die "Missing flake.nix or invalid source."
     source_ref="path:$(realpath -- "$source_ref")";;
esac
nx() { nix --extra-experimental-features 'nix-command flakes' "$@"; }
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
echo "Checking $source_ref…"
nx build --refresh --no-write-lock-file --out-link "$tmp/result" "$source_ref"
out=$(readlink -f "$tmp/result")
version=$("$out/bin/hfget" --version)
[[ $version =~ ^hfget\ ([0-9]+\.[0-9]+\.[0-9]+)$ ]] || die "Unrecognized hfget version."
next=${BASH_REMATCH[1]}
"$out/bin/hfget" --help >/dev/null
if [[ $current != 0 ]]; then
  [[ $(printf '%s\n' "$current" "$next" | sort -V | head -1) == "$current" ]] || die "Refusing downgrade to $next."
fi
remember() {
  if [[ -n ${2:-} ]]; then
    mkdir -p "$cfg"
    local file
    file=$(mktemp "$cfg/source.XXXXXX")
    printf '%s\n' "$source_ref" > "$file"
    mv -f "$file" "$cfg/source"
  fi
}
if [[ $current == "$next" ]]; then
  remember "$@"
  echo "hfget $next is already up to date."
  exit 0
fi
if ! nx profile add "$out" 2>"$tmp/error"; then
  if ! grep -Eq '^[[:space:]]*nix profile remove hfget[[:space:]]*$' "$tmp/error" ||
     ! grep -Eq '/nix/store/[a-z0-9]+-hfget-[0-9.]+/bin/hfget' "$tmp/error"; then
    cat "$tmp/error" >&2
    exit 1
  fi
  echo "Updating hfget in your profile…"
  nx profile remove hfget
  if ! nx profile add "$out"; then
    echo "Update failed. Restoring your previous profile…" >&2
    nx profile rollback || echo "Rollback failed. Check nix profile history." >&2
    exit 1
  fi
fi
if [[ $current != 0 ]]; then remember "$@"; fi
echo "hfget $next installed."
