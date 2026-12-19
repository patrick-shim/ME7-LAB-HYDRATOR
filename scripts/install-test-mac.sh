#!/bin/bash
# Tries the Mac app the way the people who get it install it, on a clean Mac,
# before a release is drafted (release.yml, install-test):
#
#   dmg       the disk image as a browser leaves it (with the download mark),
#             dragged to Applications, the guide's Terminal line, first start
#   one-line  scripts/install-mac.sh with this build's archive, first start
#   standard  the one-line install as a standard (non-administrator) account
#
# Each case starts from nothing and removes the app and its data at the end.
# It adds a user account, so it runs only on a GitHub Actions runner.
#
#   install-test-mac.sh <dmg> <app.tar.gz> <version> [out folder]
set -uo pipefail
[ "${GITHUB_ACTIONS:-}" = "true" ] || { echo "This test adds a user account: it runs only on a GitHub Actions runner."; exit 1; }

dmg=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
archive=$(cd "$(dirname "$2")" && pwd)/$(basename "$2")
version=$3
out=${4:-install-test}
mkdir -p "$out"
out=$(cd "$out" && pwd)
here=$(cd "$(dirname "$0")" && pwd)

app_name="E7 Lab Hydrator.app"
data="$HOME/Library/Application Support/E7LabHydrator"
results=()
failed=0

note() { printf '  %s\n' "$*"; }

clear_app() {
  pkill -x e7-lab-hydrator 2>/dev/null; sleep 2; pkill -9 -x e7-lab-hydrator 2>/dev/null
  rm -rf "/Applications/$app_name" "$HOME/Applications/$app_name" "$data"
}

# Opens the app as a person does and waits until it runs and answers:
# the process, the command line reaching the window, no startup error.
start_app() { # <app path> <name>
  local app=$1 name=$2 bin="$1/Contents/MacOS/e7-lab-hydrator" i
  v=$("$bin" cli version 2>&1) || { echo "cli version failed: $v"; return 1; }
  case "$v" in *"$version"*) ;; *) echo "cli version printed '$v', not $version"; return 1 ;; esac
  open "$app" || { echo "open refused the app"; return 1; }
  for i in $(seq 1 45); do
    sleep 2
    pgrep -x e7-lab-hydrator >/dev/null && "$bin" cli session >/dev/null 2>&1 && break
  done
  [ -f "$data/logs/startup-error.txt" ] && { echo "The app could not start: $(cat "$data/logs/startup-error.txt")"; return 1; }
  pgrep -x e7-lab-hydrator >/dev/null || { echo "The app did not start within 90 s."; return 1; }
  "$bin" cli session >/dev/null 2>&1 || { echo "The command line could not reach the window."; return 1; }
  note "Started in about $((i * 2)) s and answers."
  sleep 8
  screencapture -x "$out/$name.png" 2>/dev/null || note "No screenshot on this runner."
  pgrep -x e7-lab-hydrator >/dev/null || { echo "The app ended by itself after starting."; return 1; }
  [ -s "$data/logs/crash.log" ] && { echo "The app wrote a crash report: $(tail -5 "$data/logs/crash.log")"; return 1; }
  return 0
}

quit_app() {
  local i
  osascript -e 'quit app "E7 Lab Hydrator"' >/dev/null 2>&1
  for i in $(seq 1 20); do
    sleep 1
    pgrep -x e7-lab-hydrator >/dev/null || { note "Quit in ${i} s."; return 0; }
  done
  echo "The app did not quit within 20 s."
  return 1
}

run_case() { # <name> <what> <function>
  local name=$1 what=$2 fn=$3 start=$SECONDS detail result status log
  echo "::group::$name - $what"
  clear_app
  log="$out/$name.txt"
  # A subshell outside any if, so set -e in the case stops it at the first failure.
  ( set -e; $fn ) > "$log" 2>&1
  status=$?
  cat "$log"
  detail=$(tail -1 "$log")
  if [ "$status" = 0 ]; then result=passed; else result=FAILED; failed=$((failed + 1)); echo "::error::$name - $detail"; fi
  [ -d "$data/logs" ] && cp -R "$data/logs" "$out/$name-logs" 2>/dev/null
  clear_app
  echo "::endgroup::"
  results+=("| $name | $what | $result | $((SECONDS - start)) s | ${detail//|//} |")
}

case_dmg() {
  local work mark mnt
  work=$(mktemp -d)
  cp "$dmg" "$work/app.dmg"
  # The mark Safari, Chrome or Edge put on a download.
  mark="0083;$(printf %x "$(date +%s)");Microsoft Edge;"
  xattr -w com.apple.quarantine "$mark" "$work/app.dmg"
  mnt=$(mktemp -d)
  hdiutil attach -nobrowse -readonly -mountpoint "$mnt" "$work/app.dmg" >/dev/null
  [ -d "$mnt/$app_name" ] || { echo "The disk image holds no $app_name"; return 1; }
  [ -e "$mnt/Applications" ] || { echo "The disk image has no Applications shortcut to drag onto"; return 1; }
  ditto "$mnt/$app_name" "/Applications/$app_name"
  hdiutil detach "$mnt" >/dev/null
  # Copied out of a marked disk image, the app carries the mark too.
  xattr -w com.apple.quarantine "$mark" "/Applications/$app_name"
  if spctl --assess --type execute "/Applications/$app_name" 2>/dev/null; then
    note "Gatekeeper accepts the app as it is (signed with a Developer ID and notarized)."
  else
    note "Gatekeeper asks first, as the guide says (not notarized): running the guide's Terminal line."
    xattr -cr "/Applications/$app_name"
  fi
  codesign --verify --deep --strict "/Applications/$app_name"
  start_app "/Applications/$app_name" dmg-first-start
  quit_app
  echo "disk image, Terminal line, first start and quit worked"
}

case_one_line() {
  E7LAB_ARCHIVE="$archive" E7LAB_NO_OPEN=1 bash "$here/install-mac.sh"
  [ -d "/Applications/$app_name" ] || { echo "Not installed in /Applications"; return 1; }
  if xattr -p com.apple.quarantine "/Applications/$app_name" >/dev/null 2>&1; then echo "The installed app carries the download mark"; return 1; fi
  start_app "/Applications/$app_name" one-line-first-start
  quit_app
  echo "one-line install, first start and quit worked"
}

case_standard() {
  local user=e7std home=/Users/e7std copy
  id "$user" >/dev/null 2>&1 || sudo sysadminctl -addUser "$user" -fullName "E7 standard" -password "$(openssl rand -hex 16)" >/dev/null 2>&1
  sudo mkdir -p "$home" && sudo chown "$user" "$home"
  # A standard account cannot read the runner's work folder: hand it a copy.
  copy=$(sudo -u "$user" mktemp -d /tmp/e7std.XXXXXX)
  sudo cp "$archive" "$here/install-mac.sh" "$copy/" && sudo chown -R "$user" "$copy"
  sudo -u "$user" -H env E7LAB_ARCHIVE="$copy/$(basename "$archive")" E7LAB_NO_OPEN=1 bash "$copy/install-mac.sh" | tee "$out/standard.txt"
  sudo test -d "$home/Applications/$app_name" || { echo "Not installed in the standard account's ~/Applications"; return 1; }
  v=$(sudo -u "$user" -H "$home/Applications/$app_name/Contents/MacOS/e7-lab-hydrator" cli version 2>&1)
  case "$v" in *"$version"*) ;; *) echo "As the standard account, cli version printed '$v'"; return 1 ;; esac
  sudo rm -rf "$home/Applications/$app_name" "$copy"
  echo "installed and runs for a standard account"
}

sw_vers
echo "Testing $version: $dmg"
run_case dmg "Disk image with the download mark, guide's Terminal line, first start" case_dmg
run_case one-line "One-line install, first start" case_one_line
run_case standard "One-line install as a standard account" case_standard

summary=("### Mac install test ($(sw_vers -productVersion), $(uname -m))" "" "| Case | What | Result | Time | Detail |" "|---|---|---|---|---|" "${results[@]}")
printf '%s\n' "${summary[@]}"
[ -n "${GITHUB_STEP_SUMMARY:-}" ] && printf '%s\n' "${summary[@]}" >> "$GITHUB_STEP_SUMMARY"
[ "$failed" = 0 ] || { echo "$failed install case(s) failed."; exit 1; }
