#!/usr/bin/env bash
# Builds the Mac disk image people install from: the app and an Applications
# shortcut on a background that says to drag one onto the other.
#   scripts/make-dmg.sh <path to Microsoft ME7 Lab Hydrator.app> <output .dmg>
# Runs on macOS (hdiutil). Needs Python 3.11 or later for dmgbuild.
set -euo pipefail

app=${1:?path to the .app}
out=${2:?output .dmg}
here=$(cd "$(dirname "$0")/.." && pwd)
settings="$here/src-tauri/dmg/settings.py"
volume="Microsoft ME7 Lab Hydrator"

[ -d "$app" ] || { echo "No app at $app" >&2; exit 1; }
python3 -m pip install --quiet --disable-pip-version-check "dmgbuild==2.0.0"
rm -f "$out"
python3 -m dmgbuild -s "$settings" -D app="$app" -D here="$here/src-tauri/dmg" "$volume" "$out"

# Check what people will get: the app, the shortcut, the picture and the
# layout file, and an app whose signature is intact.
mnt=$(mktemp -d)
hdiutil attach -nobrowse -readonly -mountpoint "$mnt" "$out" >/dev/null
trap 'hdiutil detach "$mnt" >/dev/null 2>&1 || true' EXIT
name=$(basename "$app")
[ -d "$mnt/$name" ] || { echo "The image has no $name" >&2; exit 1; }
[ "$(readlink "$mnt/Applications")" = "/Applications" ] || { echo "The image has no Applications shortcut" >&2; exit 1; }
[ -f "$mnt/Open me first.txt" ] || { echo "The image has no Open me first.txt" >&2; exit 1; }
ls "$mnt"/.background.* >/dev/null 2>&1 || { echo "The image has no background picture" >&2; exit 1; }
[ -f "$mnt/.DS_Store" ] || { echo "The image has no window layout" >&2; exit 1; }
[ -f "$mnt/.VolumeIcon.icns" ] || { echo "The image has no disk icon" >&2; exit 1; }
codesign --verify --deep --strict "$mnt/$name"
echo "Disk image ready: $out"
