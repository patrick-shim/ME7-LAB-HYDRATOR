#!/bin/bash
# Installs or updates Microsoft ME7 Lab Hydrator on a Mac with Apple silicon, in one
# Terminal line:
#
#   curl -fsSL https://raw.githubusercontent.com/patrick-shim/ME7-LAB-HYDRATOR/main/scripts/install-mac.sh | bash
#
# It downloads the newest release's app, checks it against that release's
# SHA256SUMS, and puts it in /Applications, or in ~/Applications when this
# account cannot write to /Applications (a standard account). curl does not
# mark what it downloads, so macOS shows no "cannot be verified" warning and
# no xattr step is needed. Nothing else on the Mac is changed.
#
# ME7LAB_VERSION=1.2.3 installs that published version instead of the newest.
# ME7LAB_NO_OPEN=1 does not open the app at the end (for tests and scripts).
# ME7LAB_ARCHIVE=<file> installs that .app.tar.gz instead of downloading one
# (the release build tries an unpublished build this way).
set -euo pipefail

repo="https://github.com/patrick-shim/ME7-LAB-HYDRATOR"
name="Microsoft ME7 Lab Hydrator.app"
earlier="E7 Lab Hydrator.app" # its name up to 1.0.61

say() { printf '%s\n' "$*"; }
fail() { printf 'Not installed: %s\n' "$*" >&2; exit 1; }

[ "$(uname -s)" = "Darwin" ] || fail "this script is for a Mac. On Windows, download ME7-Lab-Hydrator-windows-setup.exe from $repo/releases/latest"
[ "$(uname -m)" = "arm64" ] || fail "this Mac has an Intel processor. The app is built for Apple silicon (M1 and later) only."

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

version=${ME7LAB_VERSION:-}
archive=${ME7LAB_ARCHIVE:-}
if [ -n "$archive" ]; then
  [ -f "$archive" ] || fail "there is no file $archive."
  version=$(basename "$archive" | sed -n 's/^ME7-Lab-Hydrator-\([0-9][0-9.]*[0-9]\)-macos-apple-silicon\.app\.tar\.gz$/\1/p')
elif [ -z "$version" ]; then
  say "Looking up the newest version..."
  curl -fsSL --retry 3 --retry-delay 2 -o "$work/latest.json" "$repo/releases/latest/download/latest.json" \
    || fail "could not reach github.com. Check the network, VPN or proxy, then run the line again."
  version=$(plutil -extract version raw -o - "$work/latest.json" 2>/dev/null) || fail "the release information could not be read."
fi
[ -z "$archive" ] || [ -n "$version" ] || fail "$archive is not named ME7-Lab-Hydrator-<version>-macos-apple-silicon.app.tar.gz."
case "$version" in
  [0-9]*.[0-9]*.[0-9]*) ;;
  *) fail "the release information names no version." ;;
esac
file="ME7-Lab-Hydrator-$version-macos-apple-silicon.app.tar.gz"

if [ -n "$archive" ]; then
  say "Installing Microsoft ME7 Lab Hydrator $version from $archive..."
  cp "$archive" "$work/$file"
else
  say "Downloading Microsoft ME7 Lab Hydrator $version..."
  curl -fSL --retry 3 --retry-delay 2 --progress-bar -o "$work/$file" "$repo/releases/download/v$version/$file" \
    || fail "the download stopped. Check the network, then run the line again."
  curl -fsSL --retry 3 --retry-delay 2 -o "$work/SHA256SUMS" "$repo/releases/download/v$version/SHA256SUMS" \
    || fail "the release's checksums could not be downloaded."
  expected=$(awk -v f="$file" '$2 == f || $2 == "*" f { print $1 }' "$work/SHA256SUMS")
  actual=$(shasum -a 256 "$work/$file" | awk '{ print $1 }')
  [ -n "$expected" ] && [ "$expected" = "$actual" ] || fail "the download does not match the release's SHA256SUMS, so it was not installed."
  say "Checksum matches the release."
fi

mkdir "$work/app"
tar -xzf "$work/$file" -C "$work/app"
[ -d "$work/app/$name" ] || fail "the download holds no $name."
codesign --verify --deep --strict "$work/app/$name" 2>/dev/null || fail "the app's signature does not check out, so it was not installed."

# /Applications when this account may write there, else ~/Applications.
target="/Applications"
left=""
if { [ -e "$target/$name" ] && [ ! -w "$target/$name" ]; } || [ ! -w "$target" ]; then
  [ -e "$target/$name" ] && left="An older copy stays in /Applications, which this account cannot change: drag it to the Trash (an administrator may need to confirm) so you always open the new one."
  target="$HOME/Applications"
  mkdir -p "$target"
fi

# The window app, asked by its bundle id (never started by asking). A
# command-line run uses the same program, so it is told apart below.
window_open() { [ "$(osascript -e 'application id "com.me7labs.hydrator" is running' 2>/dev/null)" = "true" ]; }
if window_open; then
  say "Microsoft ME7 Lab Hydrator is open. Quitting it (a run in progress continues from where it stopped when you open the app again)..."
  osascript -e 'tell application id "com.me7labs.hydrator" to quit' >/dev/null 2>&1 || true
  for _ in 1 2 3 4 5 6 7 8 9 10; do window_open || break; sleep 1; done
  window_open && fail "Microsoft ME7 Lab Hydrator is still open. Quit it (Command-Q), then run the line again."
fi
if pgrep -xq "me7-lab-hydrator" || pgrep -xq "e7-lab-hydrator"; then
  fail "A command-line command (me7lab ...) is still running in Terminal: let it finish, or press Control-C there, then run the line again."
fi

# Replace in one move, so a failed copy never leaves half an app behind.
ditto "$work/app/$name" "$target/.$name.new"
rm -rf "$target/$name"
mv "$target/.$name.new" "$target/$name"
# The copy under the earlier name goes: two copies would share one set of data.
for old in "/Applications/$earlier" "$HOME/Applications/$earlier"; do
  [ ! -e "$old" ] || rm -rf "$old" 2>/dev/null || left="An older copy, $old, could not be removed: drag it to the Trash (an administrator may need to confirm) so you always open the new one."
done
xattr -cr "$target/$name" 2>/dev/null || true

say "Installed Microsoft ME7 Lab Hydrator $version in $target."
if [ "$target" != "/Applications" ]; then
  say "Your account cannot write to /Applications, so the app is in the Applications folder in your home folder. Updates install there without a password."
fi
[ -z "$left" ] || say "$left"
say "Command line: \"$target/$name/Contents/MacOS/me7-lab-hydrator\" cli <command> (docs/cli.md shows an me7lab shortcut for Terminal)."
[ -n "${ME7LAB_NO_OPEN:-}" ] || open "$target/$name"
