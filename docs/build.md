# Build Microsoft ME7 Lab Hydrator yourself

Most people should download a ready-made installer from the repository's **Releases** page (see the README). This page is for building from source.

## Supported platforms

| Platform | Rust target | Installer |
| --- | --- | --- |
| Windows, Intel or AMD | `x86_64-pc-windows-msvc` | NSIS `.exe` |
| Windows on ARM | `aarch64-pc-windows-msvc` | NSIS `.exe` |
| macOS, Apple silicon | `aarch64-apple-darwin` | `.dmg` |

## 1. Prepare the machine (once)

Clone the repository, then run the bootstrap script for your platform from the repository folder. It installs only what is missing and is safe to run again.

**Windows** (PowerShell):

```powershell
git clone <repository URL>
cd ME7-LAB-HYDRATOR
powershell -ExecutionPolicy Bypass -File scripts\bootstrap-dev.ps1
```

It needs `winget` (it stops with a message if `winget` is missing) and installs with it: Git, Node.js LTS, PowerShell 7, the WebView2 runtime, Visual Studio 2022 Build Tools (C++ workload, Windows 11 SDK, plus the ARM64 tools on Windows on ARM), Rust (rustup, stable toolchain with clippy, MSVC target) and, on Windows on ARM, LLVM (the `ring` crypto crate needs clang there). Then it runs `npm ci` and a first `cargo build`.

**macOS** (Terminal):

```bash
git clone <repository URL>
cd ME7-LAB-HYDRATOR
bash scripts/bootstrap-dev.sh
```

It installs the Xcode Command Line Tools, Homebrew, Node.js 22 (`node@22`), PowerShell 7 and Rust (rustup, stable toolchain with clippy, `aarch64-apple-darwin` target), then runs `npm ci` and a first `cargo build`.

Open a new terminal afterwards so the PATH changes apply.

## 2. Run from source

```
npm run desktop
```

## 3. Build an installer

| Platform | Command | Output |
| --- | --- | --- |
| Windows x64 | `npx tauri build --target x86_64-pc-windows-msvc --bundles nsis` | `src-tauri/target/x86_64-pc-windows-msvc/release/bundle/nsis/` |
| Windows ARM | `npx tauri build --target aarch64-pc-windows-msvc --bundles nsis` (clang on PATH) | `src-tauri/target/aarch64-pc-windows-msvc/release/bundle/nsis/` |
| macOS | `npx tauri build --target aarch64-apple-darwin --bundles app`, then `scripts/make-dmg.sh <the .app> "Microsoft ME7 Lab Hydrator.dmg"` (Python 3.11 or later) | the .app in `src-tauri/target/aarch64-apple-darwin/release/bundle/macos/`, the .dmg where you said |

These commands build the per-chip Windows installers only. The universal Windows installer is built by the release workflow from the x64 and ARM64 ones. The Windows installer upgrades an existing installation in place, without asking you to uninstall first.

The Mac disk image opens as a window with the app on the left and an Applications shortcut on the right, so installing is one drag. `scripts/make-dmg.sh` builds it with dmgbuild, which writes the window layout itself (Tauri's own disk image loses the layout on build machines where Finder cannot be scripted). The picture is `src-tauri/dmg/background.png` plus `background@2x.png` for Retina screens; after changing `src-tauri/dmg/background.html`, run `node scripts/render-dmg-background.mjs` (Playwright). A push that changes these files runs the **Mac disk image preview** workflow, which uploads the disk image and a picture of its window.

The pictures of the Windows installer (`src-tauri/installer/sidebar.bmp` and `header.bmp`) are drawn by `scripts/installer-art.py`; run it again after changing the app's colours or icon.

## 4. Test

```
npm test
npm run test:rust
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
```

The Rust tests run every step against a scripted fake of the Microsoft APIs, so they need no tenant.

## Releases (maintainers)

`.github/workflows/release.yml` first runs the tests and lints on the tagged commit and checks that the tag matches the version, then builds the Windows x64 and ARM64 installers, the universal Windows installer and the Mac `.dmg`, tries them on clean machines (below), and attaches them to a **draft** GitHub Release named after the version in `package.json`:

1. Bump the version in `package.json` and `package-lock.json` (`npm version <version> --no-git-tag-version` changes both), `src-tauri/tauri.conf.json` and `src-tauri/Cargo.toml`, then run `cargo update -p me7-lab-hydrator` in `src-tauri` so `Cargo.lock` matches (the release build uses `--locked` and fails on a stale lock).
2. Commit, push it to `main`, then tag that same commit and push the tag: `git tag v<version> && git push origin v<version>` (or run the workflow by hand from the Actions tab). Push nothing that changes `.github/workflows` until the release job has finished (see "When the draft release is refused").

   To try the installers of a branch without a release, run the workflow by hand with **build_only** ticked (`gh workflow run release.yml --ref <branch> -f build_only=true`); the installers are then the run's artifacts `windows-x64`, `windows-arm64` and `macos-apple-silicon` (`gh run download <run id> -n windows-arm64`).
3. Check the draft release, then publish it. Publishing is what ships it: installed apps read `releases/latest/download/latest.json` when they start and update themselves.

Before tagging, check:

- [ ] `npm test`, `npm run test:rust` and clippy pass (they include the check that a log line never carries a token).
- [ ] `package.json`, `package-lock.json`, `tauri.conf.json`, `Cargo.toml` and `Cargo.lock` show the new version (the release's first job checks all five).
- [ ] `docs/releases/<version>.md` exists: it becomes the "What changed" text the app shows after it updates. Write it for the people using the app (what they get, what to do after updating), with no test counts or code-structure notes.
- [ ] The README and the guides in `docs/` (guide, lab reference, Perception, setup, support, command line) describe what changed, and the pictures in `docs/img` match the app (`npm run docs:images` renders them from `docs/img/src`).
- [ ] Regenerate `docs/ME7-Lab-Overview.docx` and `docs/ME7-Lab-Overview.pdf` from the README for every release. Open both and check that bold and italic render (no literal `**` in the output).
- [ ] On a test PC: install, open the lab, run **Save diagnostics** and open the zip: `status.json` shows the new version and the log has today's lines.

**Install test.** Before the draft is made, the `install-test` job installs the build the way people do, on clean GitHub machines (Windows x64, Windows on ARM and a Mac with Apple silicon), and the draft is made only if every case passes. On Windows (`scripts/install-test.ps1`, with the universal installer): a first install, first start (the window with this version, WebView2 running for it, the command line reaching it), closing it, starting it again and closing it while minimized, and uninstalling. It runs again without administrator rights, with the PowerShell Gallery blocked, and without WebView2 where Windows lets the test remove it. On the Mac (`scripts/install-test-mac.sh`): the disk image with a browser's download mark and the guide's Terminal line, the one-line install (`ME7LAB_ARCHIVE` points `install-mac.sh` at the build's archive), and the one-line install as a standard account. The run's summary lists each case, and the `install-test-*` artifacts hold screenshots and the app's logs. For a small fix (window text or layout, nothing the installers or the first start touch), the test can be left out: put `[skip install test]` in the tag's message (`git tag -a v1.2.3 -m "1.2.3 [skip install test]"`), or turn off **install_test** when starting the workflow by hand. The run's summary then says it was left out, and the draft is made without it.

Assets are named `ME7-Lab-Hydrator-<version>-windows-setup.exe` (one installer for both Windows chips: `src-tauri/installer/universal.nsi` carries the two below and runs the one that matches the PC, passing its command line through), `-windows-x64-setup.exe`, `-windows-arm64-setup.exe` and `-macos-apple-silicon.dmg`. The release also carries the same files without the version in the name (`ME7-Lab-Hydrator-windows-setup.exe`, `ME7-Lab-Hydrator-macos-apple-silicon.dmg`; these are the ones the `releases/latest/download/` links use), the update signatures (`.sig`), the Mac `.app.tar.gz` update archive, `latest.json` and `SHA256SUMS`. The updater's `latest.json` keeps pointing each installed app at the setup for its own chip. Whether they are code-signed depends on the settings below; the release notes say which, and tell people how to open them when they are not.

**Supply chain.** Every GitHub action is pinned to a full commit SHA, with its version as a comment; `.github/workflows/audit.yml` fails on one that is not. The same workflow runs `npm audit` and `cargo audit` on every push, pull request and release, and every Monday on `main`; a known vulnerability stops the release build. To move an action to a new version, look up the commit of its tag (`git ls-remote --tags https://github.com/actions/checkout`), read what changed, and replace both the SHA and the comment. If an advisory cannot reach the app, list it with the reason in `src-tauri/.cargo/audit.toml` (`[advisories]`, `ignore`). The job that builds the installers restores no caches, installs with `npm ci` and builds with `--locked`. The update key is only in the job `sign-updates` and in the job that signs notices, which compile nothing and run no package's install script; workflow tokens can only read, except in the jobs that make the draft and publish notices; and the NSIS compiler for the universal installer is checked against a fixed SHA-256.

**Updates.** After the build, the job `sign-updates` signs both per-chip Windows installers and the Mac `.app.tar.gz` with the project's update key (minisign, `tauri signer sign`), checks each signature against the key the app trusts, and hands the `.sig` files to the release. It reads the key from the repository secrets `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. `scripts/latest-json.mjs` then writes `latest.json` (version, the release notes from `docs/releases/<version>.md`, and a URL and signature for `windows-x86_64`, `windows-aarch64` and `darwin-aarch64`); a missing platform fails the release. The app accepts an update only if the signature matches the public key in `tauri.conf.json` (`plugins.updater.pubkey`) and the URL is this repository's release for exactly the announced version.

- The private key and its password are kept offline by the maintainer. **If they are lost, no update can be signed again**: a new key means a new public key in the app, and everyone reinstalls once by hand.
- `tauri build` itself, locally and in the release, makes no update signature and needs no key.
- Debug builds (`npm run desktop`) never check for updates.

**Changes at Microsoft.** `src-tauri/src/engine/previews.json` lists every preview feature the app uses: Microsoft Graph and Exchange Online beta addresses and Azure preview API versions, each with the steps and source files that use it. The window marks those steps **beta api**. A test fails when the code uses one that is not on the list. Every Monday `.github/workflows/microsoft.yml` runs `scripts/check-microsoft.mjs`, which compares the list with Microsoft's public metadata and fails when something is gone, renamed or has an end date; it also says when a feature has reached a stable version.

**Notices.** When Microsoft changes something before a fixed version is out, a notice can tell everyone who has the app, and can have the steps it names wait. It can do nothing else, and it ends on its own date, at most 90 days ahead. Write it in `notices/notices.json` on `main` and raise `serial`:

```json
{ "id": "2027-01-gsa", "versions": "<1.0.72", "until": "2027-02-15", "steps": ["gsa-tenant"], "pause": true,
  "text": { "en": "...", "ko": "...", "ja": "..." } }
```

Then start the workflow **Notices** by hand. It checks the file, signs it with the update key in a job that runs nothing else, and puts it on the prerelease `notices`, where installed apps look when they start, every six hours and at **Check for updates**. Every installed app shows it, so publish one like a release. To take notices away, publish an empty list with a higher `serial`.

**Code signing.** The installers are not code-signed today. The release build signs them as soon as one of these settings exists, and skips signing without it:

- **Windows, through SignPath.** In the repository's **Settings > Secrets and variables > Actions**: the secret `SIGNPATH_API_TOKEN` (a SignPath user with the Submitter role), and the variables `SIGNPATH_ORGANIZATION_ID`, `SIGNPATH_PROJECT_SLUG`, `SIGNPATH_POLICY_SLUG` and, if the project has more than one, `SIGNPATH_ARTIFACT_CONFIGURATION_SLUG`. The artifact configuration on SignPath signs the one installer inside the zip GitHub hands over:

  ```xml
  <artifact-configuration xmlns="http://signpath.io/artifact-configuration/v1">
    <zip-file>
      <pe-file path="*-setup.exe" product-name="Microsoft ME7 Lab Hydrator">
        <authenticode-sign />
      </pe-file>
    </zip-file>
  </artifact-configuration>
  ```

  Only a run for a version tag (`v*`) is sent for signing; a hand-started build of a branch stays unsigned. Each Windows build of a tag then waits (up to two hours) for the approval on SignPath, checks that the signature is valid, and signs the update package again over the signed bytes (`tauri signer sign --app-version`), because the app only accepts an update whose signature names its version.
- **Mac, Apple Developer ID and notarization.** Secrets: `APPLE_CERTIFICATE` (the "Developer ID Application" certificate with its key, exported as .p12, then base64), `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY` (for example `Developer ID Application: <name> (<team id>)`), and an App Store Connect API key with the Developer role: `APPLE_API_KEY_ID`, `APPLE_API_ISSUER` and `APPLE_API_KEY_P8` (the text of the .p8 file). The build signs the app with the Developer ID, Apple notarizes it, the disk image is signed, notarized and stapled too, and the check step requires all of that. With these settings the app opens without the Terminal line.

**When the draft release is refused.** Once, GitHub answered the workflow's token with `HTTP 403: Resource not accessible by integration` when it created the draft, although the job had `contents: write`. At that moment `main` already carried a newer `release.yml` than the tagged commit, which is the one difference from the releases that worked. The release job now:

- refreshes an existing draft for the tag instead of failing (a re-run after a draft was made by hand), and never touches a published release;
- when the draft still cannot be made, keeps the installers, `latest.json`, `SHA256SUMS` and the notes in the run's artifact `release-files`, warns if `main`'s workflow files differ from the tag's, and prints the two commands that make the draft by hand:

  ```sh
  gh run download <run id> -n release-files -D release-files
  gh release create v<version> release-files/out/* --draft --title "Microsoft ME7 Lab Hydrator <version>" --notes-file release-files/notes.md --target <tagged commit>
  ```

- uses the optional repository secret `RELEASE_TOKEN` instead of the workflow token when it exists: a fine-grained personal access token for this repository only, with **Contents: Read and write** and an expiry date.

`.github/workflows/ci.yml` runs the build, the UI tests, the Rust tests and clippy on Windows and macOS for every push and pull request. `.github/workflows/update-test.yml`, started by hand, installs a published older version on clean Windows x64, Windows ARM and Mac machines and checks that the app's own updater brings it to the newest published version.

## Notes

- **Tenant setup needs no PowerShell**: the app makes the Microsoft Graph calls itself after a Global Administrator signs in in the browser. `templates/bootstrap.ps1` is only a manual alternative.
- **npm registry:** `package-lock.json` points at the public npm registry. If your network uses an internal mirror, set it in your user `.npmrc`; npm uses it in place of the public registry automatically.
