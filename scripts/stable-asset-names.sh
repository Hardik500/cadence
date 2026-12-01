#!/usr/bin/env bash
# Copies a release's installers to names without the version, so that
# https://github.com/Hardik500/cadence/releases/latest/download/<name> always
# fetches the newest file (the landing page and README link to these).
#
#   scripts/stable-asset-names.sh <tag> [--dry-run]
#
# Needs `gh` with write access. Run by .github/workflows/release.yml before a
# release is published; safe to re-run (uploads use --clobber).
set -euo pipefail
tag="$1"
dry="${2:-}"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# versioned pattern  ->  stable name
pairs=(
  "*_universal.dmg|Cadence-macos-universal.dmg"
  "*_aarch64.dmg|Cadence-macos-arm64.dmg"
  "*_x64.dmg|Cadence-macos-x64.dmg"
  "*_x64-setup.exe|Cadence-windows-x64-setup.exe"
  "*_x64_en-US.msi|Cadence-windows-x64.msi"
  "*_amd64.AppImage|Cadence-linux-x86_64.AppImage"
  "*_amd64.deb|Cadence-linux-amd64.deb"
  "*.x86_64.rpm|Cadence-linux-x86_64.rpm"
)

names="$(gh release view "$tag" --json assets -q '.assets[].name')"
mkdir -p "$work/stable"
for pair in "${pairs[@]}"; do
  pattern="${pair%%|*}" stable="${pair##*|}"
  # The first versioned file matching the pattern (never an earlier stable copy).
  src="$(grep -v '^Cadence-\(macos\|windows\|linux\)-' <<<"$names" | while read -r n; do [[ "$n" == $pattern ]] && { echo "$n"; break; }; done || true)"
  if [[ -z "$src" ]]; then
    echo "no file matches $pattern; skipping $stable"
    continue
  fi
  echo "$src -> $stable"
  [[ "$dry" == "--dry-run" ]] && continue
  gh release download "$tag" -p "$src" -D "$work" --clobber
  cp "$work/$src" "$work/stable/$stable"
done

if [[ "$dry" != "--dry-run" ]]; then
  shopt -s nullglob
  files=("$work"/stable/*)
  (( ${#files[@]} )) || { echo "::error::no installers found in $tag"; exit 1; }
  gh release upload "$tag" "${files[@]}" --clobber
fi
