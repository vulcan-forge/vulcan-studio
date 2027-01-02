# Vulcan Studio releases and updates

## Test a release candidate

Push a new tag like `v0.1.5-rc.16` on a reviewed commit from main. Use an
unused candidate number. This starts the same tests, four native builds,
signing, Apple notarization and signature verification as a stable release.
Review the exact commit before approving the macOS jobs in GitHub Actions.

Download the `verified-<tag>-<attempt>` artifact from the run within 14 days.
Actions artifacts in this public repository are accessible to signed-in users.
After a successful run, the candidate publisher verifies the tagged commit,
signatures and checksums and stages the immutable version folder in Spaces.
Only `rc/downloads.json` advances. It powers the optional candidate downloads
on the website. Stable aliases, the updater and GitHub Releases stay unchanged.
To retry or stage an earlier verified run, dispatch **Publish Studio release
candidate** from main with its numeric Actions run ID before artifacts expire.
An older candidate cannot replace a newer candidate index.

Stable Windows builds require the configured Vulcan Robotics EV certificate.
A hosted runner without that identity fails the stable build. Candidates use
only updater signing. Keep the token on a trusted signing machine.

## Publish a release

The [release workflow](../.github/workflows/desktop-release.yml) publishes
only new stable tags of the form `vMAJOR.MINOR.PATCH`. Tag the same reviewed
commit after testing its candidate. Stable builds use the final version and
require a fresh macOS approval.

1. Check [signing and storage credentials](#required-configuration) and run the
   [local checks](studio-guide.md#checks). All platforms must be ready.
2. Choose an unused version. Fetch the latest main branch and confirm the commit
   you intend to publish. Use a commit containing this workflow, since older
   commits carry their own workflow files.
3. Push only that tag. For example, to release the current remote main commit:

```sh
git fetch origin main --tags
git log -1 --oneline origin/main
git tag -a v0.1.5 origin/main -m "Vulcan Studio v0.1.5"
git push origin refs/tags/v0.1.5
```

Follow the [run](https://github.com/vulcan-forge/vulcan-studio/actions/workflows/desktop-release.yml).
The workflow verifies that the commit is on the history of main and stamps the
version into the build without committing manifest changes. It checks signing
configuration, runs frontend and integration tests, then runs Rust tests and
builds Windows x64, Linux x64, and both macOS architectures.

After verification, the workflow publishes **Vulcan Studio v0.1.5** (using the
pushed version) under [GitHub Releases](https://github.com/vulcan-forge/vulcan-studio/releases)
with generated notes, installers, signatures, and checksums. The **Latest**
marker follows the stable DigitalOcean feed. If a job fails, fix the cause and
rerun the failed job for the same tag when possible. Never move a published tag.

## Local build validation

To reproduce the native compilation locally after `bun run build:frontend`, run
`bun run build:ci`. Install the platform's Tauri prerequisites first. On
Windows, also run `rustup target add aarch64-unknown-linux-musl x86_64-unknown-linux-musl`
to compile the two robot microphone watchdogs. The build verifies
the exported frontend against the current source, and builds a debug executable
using the locked Rust dependencies. It skips bundling and signing. It does not
load `.env` signing credentials; Apple and updater signing variables are removed
from the compiler environment. Use the release commands below to create installers.

## Required configuration

Configure repository secrets in `vulcan-forge/vulcan-studio`:

- `TAURI_SIGNING_PRIVATE_KEY`: the existing desktop updater private key.
- `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`: optional for an unencrypted key.
- `SPACES_ACCESS_KEY_ID`, `SPACES_SECRET_ACCESS_KEY`: credentials permitted to
  read/write the desktop prefix in the `sourccey` bucket, region `nyc3`.

Store Apple credentials separately in the **macos-signing** GitHub environment.
Require a trusted release reviewer and restrict deployments to release tags.
Approve only after reviewing the exact commit, including its workflows and build scripts.
The Windows and Linux jobs use a separate **desktop-build** environment.

- `APPLE_CERTIFICATE` holds the base64-encoded Developer ID Application P12 with its private key.
- `APPLE_CERTIFICATE_PASSWORD` unlocks it. `APPLE_SIGNING_IDENTITY` is the certificate's full common name.
- `APPLE_API_PRIVATE_KEY` holds the base64-encoded App Store Connect team key (.p8).
- `APPLE_API_KEY` is its key ID. `APPLE_API_ISSUER` is the team issuer ID.

The macOS jobs import the identity into a temporary keychain and write the notarization
key under the runner's temporary directory. Cleanup runs even if packaging fails.
Never commit signing files or paste private keys into an issue or build log.

`bun run release:check` checks secret names, without retrieving values. It requires
an authenticated GitHub CLI with access to repository secret metadata.
The kiosk repository's secrets are not automatically shared with this repository.
Do not copy the kiosk update signing key: the desktop uses its own trust key.
Keep the updater public key already committed in `src-tauri/tauri.conf.json`.
A new private key cannot update installations that trust the old public key.

Windows candidates use `windows-2022` with Authenticode disabled. This removes
the physical EV token requirement while retaining cryptographic Tauri updater
signatures. Windows may show an unknown-publisher/SmartScreen warning on fresh
installation. To use the existing EV certificate on a local Windows build, set
`WINDOWS_AUTHENTICODE=true` and expose the SafeNet token to that account. The script
then checks its subject, issuer, expiry and private key, and verifies Authenticode
on both app and installer. Completing a stable build in CI requires changing the Windows
matrix to the dedicated signing runner. macOS signing and notarization remain
required for normal installation and updates.

## Publication order

The workflow exports and fingerprints the frontend once, transfers it to native
runners, builds each platform, and collects installer files, signatures and SHA-256
reports. All native builds must succeed before publication. Every updater signature
is verified against the committed desktop key using minisign.

`scripts/release/storage.json` defines an isolated DigitalOcean Spaces location:

```text
https://sourccey.nyc3.digitaloceanspaces.com/updater/sourccey-desktop/
  v0.1.5/       immutable installers, signatures, SHA256SUMS, latest.json, downloads.json
  latest/       permanent installer filenames, signatures when available, SHA256SUMS
  downloads.json  website download manifest, referencing immutable installers
  latest.json   stable discovery, promoted last
```

The publisher validates every checksum, all six updater targets (including Linux
package formats), each updater URL, and signatures. It uploads the complete version
folder, reads back and verifies every file, publishes an identical GitHub release
mirror, then promotes stable discovery. The discovery object uses no-cache headers;
versioned assets are immutable. The app uses the Spaces origin rather than a CDN
cache. Only stable tags can advance discovery; an older build finishing later
cannot downgrade it. All publisher jobs share a single queue. Do not run concurrent
manual publishing commands against this storage prefix.

The kiosk prefix and its feed remain untouched. Desktop URLs always point at the
immutable desktop version folder, so a newer discovery file cannot change the
bytes of an update already being downloaded.

## Permanent website links

Use these links in the website's download buttons. All are relative to
`https://sourccey.nyc3.digitaloceanspaces.com/updater/sourccey-desktop/`:

| Download | Permanent path |
| --- | --- |
| Windows x64 | `latest/Sourccey-windows-x64.exe` |
| Mac Apple Silicon | `latest/Sourccey-macos-arm64.dmg` |
| Mac Intel | `latest/Sourccey-macos-x64.dmg` |
| Linux x64 AppImage | `latest/Sourccey-linux-x64.AppImage` |
| Linux x64 Debian | `latest/Sourccey-linux-x64.deb` |
| Download metadata | `downloads.json` |
| Latest installer checksums | `latest/SHA256SUMS` |
| Desktop app updater | `latest.json` |

Stable publication copies each verified installer from its immutable version
folder to the fixed filename using Spaces server-side copy. Latest links use
attachment filenames and no-cache headers. Signatures are copied when the source
installer has one. Every copied file is read back and verified before website
metadata and the updater feed are advanced. Prereleases and older builds never
replace these stable links. Retries repair interrupted copies.

`downloads.json` includes a version plus a `downloads` object keyed by platform.
Each entry has `url` (the immutable installer), `latestUrl` (the permanent link),
and `sha256`. A website that reads this manifest can display the release version
and use the immutable URL for downloads. Configure Spaces CORS for your website's
origin if fetching this JSON from browser JavaScript; ordinary download links do
not require CORS. The manifest switches as one object after all copies verify;
individual fixed filenames switch one at a time during publication. The app's
`latest.json` continues to reference immutable signed files.

If publication fails, rerun **only the failed publish job** using its existing
native artifacts. The manifest date derives from the source commit, so an identical
retry is accepted. Conflicting bytes under an existing tag are rejected; rebuilding
native artifacts under the same version may differ and requires a new tag.
A mirror or upload failure leaves stable discovery unchanged.

To inspect a prepared publish bundle without credentials or uploads:

```sh
uv run scripts/release/publish-spaces.py --bundle .local/publish --tag v0.1.5 --latest --dry-run
```

This requires minisign on PATH to verify signatures. The workflow installs it.

## Installed update behavior

The desktop workspace checks quietly ten seconds after launch, every six hours
while visible, and when network connectivity returns. An available version shows
a **Review update** notice without interrupting the workspace. Failed background
checks stay quiet; manual checks display errors. A background check skips an open
update dialog, an update operation in progress, or a verified download waiting for
installation. Closing and reopening the dialog preserves progress and ready state.
Checks never download, install, or restart automatically.

**Settings → Update → Check for updates** checks the Spaces feed and compares
SemVer with the running app. The dialog displays version and notes, downloads with
progress, and enables **Install and restart** only after Tauri verifies the artifact
signature. Errors allow a retry. Re-checks and failed re-downloads clear stale ready
state. The legacy desktop update UI also uses the same native command, so it cannot
bypass installation guards.

Installation refuses active camera teleoperation or dataset export and blocks new
operations until installation finishes. Windows uses Tauri's passive installer;
macOS replaces the app and restarts; Linux selects the corresponding Debian or
AppImage target. Debian package updates may request administrator authorization.
App data is outside the bundle.

Existing installations still pointing at GitHub can discover a bridge release from
the GitHub mirror once it is marked latest. Installations pointing at the older
shared `/updater/latest.json` require a manual installer or a separately authorized
bridge release on that old feed. This pipeline never changes the shared legacy feed.

## Verification and rollout

Local automated checks:

```sh
bun run test
python3 -m unittest discover -s tests/release -p 'test_*.py'
bun run test:workspace-ui  # after building the static export
bun run test:rust desktop_environment --offline
```

Publisher tests cover incomplete uploads, resumable retries, immutable collisions,
corrupt packages, rejected signatures, missing targets, foreign URLs, prerelease
isolation and older build completion. Browser tests cover update checks, download
and signature errors, retry, stale ready-state removal and blocked installation.
These tests do not replace an installed-app upgrade test.

Before declaring the release system production-verified:

1. Configure the existing updater key, Apple credentials and Spaces credentials;
   run `bun run release:check`.
2. Build and test candidates locally on each target platform before tagging.
3. Push a stable tag. Check all four builds, the GitHub release, and both
   download locations. Test updates from an earlier installation on Windows,
   macOS Intel and Apple Silicon, Linux Debian and AppImage.
4. Check that settings/chat data remain intact where persisted, interrupted
   downloads retry, and robot activity blocks installation until stopped.
5. Test an older installation through its existing feed or document the required
   manual installer migration.

No release tag or live storage publication is created by editing this pipeline.
