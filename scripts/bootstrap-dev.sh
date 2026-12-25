#!/usr/bin/env bash
# Prepares a Mac with Apple silicon to build and run Microsoft ME7 Lab Hydrator from source.
# Installs what is missing: Xcode Command Line Tools, Homebrew, Node.js LTS,
# Rust (rustup), PowerShell 7 (used by tenant setup). Then installs the npm
# packages and builds the Rust side once. Safe to run again.
#
#   bash scripts/bootstrap-dev.sh
set -euo pipefail
cd "$(dirname "$0")/.."
step() { printf '\n\033[36m==> %s\033[0m\n' "$1"; }
have() { command -v "$1" >/dev/null 2>&1; }

[ "$(uname -s)" = Darwin ] || { echo "This script is for macOS. On Windows use scripts/bootstrap-dev.ps1."; exit 1; }
[ "$(uname -m)" = arm64 ] || echo "Note: only Apple silicon is supported; continuing anyway."

step "Xcode Command Line Tools"
if ! xcode-select -p >/dev/null 2>&1; then
  xcode-select --install || true
  echo "Finish the Command Line Tools installer that just opened, then run this script again."
  exit 1
fi
echo "already installed"

step "Homebrew"
if ! have brew; then
  /bin/bash -c "$(curl -fsSL https://raw.githubusercontent.com/Homebrew/install/HEAD/install.sh)"
fi
eval "$(/opt/homebrew/bin/brew shellenv 2>/dev/null || brew shellenv)"

step "Node.js LTS"
if ! have node; then brew install node@22 && brew link --overwrite node@22; fi
step "PowerShell 7"; have pwsh || brew install powershell/tap/powershell

step "Rust"
if ! have rustup; then
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
fi
# shellcheck disable=SC1091
source "$HOME/.cargo/env"
rustup toolchain install stable --profile minimal --component clippy
rustup default stable
rustup target add aarch64-apple-darwin

step "npm packages"
npm ci

if [ "${1:-}" != "--skip-build" ]; then
  step "First build of the Rust side (a few minutes)"
  cargo build --manifest-path src-tauri/Cargo.toml
fi

printf '\n\033[32mReady.\033[0m Open a new terminal in this folder, then:\n'
echo "  npm run desktop                                              # run the app from source"
echo "  npx tauri build --target aarch64-apple-darwin --bundles dmg  # build the .dmg"
echo "  npm test; npm run test:rust                                  # tests"
