# Releasing Ingestr

Everything here needs accounts and keys that only you hold, so none of it is in the
repository. The build works without any of it; you just get an unsigned app that macOS
warns about and that doesn't update itself.

## 1. Sign and notarize for macOS

1. Join the Apple Developer Program and create a **Developer ID Application** certificate
   (Xcode → Settings → Accounts → Manage Certificates, or developer.apple.com). Install it in
   your login keychain. Check it with:

   ```sh
   security find-identity -v -p codesigning
   ```

2. Create an **app-specific password** for your Apple ID at account.apple.com (for notarization).

3. Build:

   ```sh
   export APPLE_SIGNING_IDENTITY="Developer ID Application: Your Name (TEAMID)"
   export APPLE_ID="you@example.com"
   export APPLE_PASSWORD="xxxx-xxxx-xxxx-xxxx"   # the app-specific password
   export APPLE_TEAM_ID="TEAMID"
   scripts/release-mac.sh            # or: scripts/release-mac.sh universal  (Intel + Apple silicon)
   ```

   Tauri signs with the hardened runtime, submits to Apple's notary service, waits and
   staples the ticket. Keep the password out of shell history (e.g. a password manager CLI or
   `read -s APPLE_PASSWORD`).

Windows: sign the `.msi`/`.exe` with your code-signing certificate by setting
`bundle.windows.certificateThumbprint` (or a `signCommand`) — see Tauri's Windows signing
guide. Linux packages don't need signing.

## 2. Automatic updates (optional)

Updates are signed with a key of their own (separate from Apple's), so a compromised download
server can't push a fake update.

1. Make the key once and keep the private half safe (it can't be recovered; losing it means
   existing installs can't update):

   ```sh
   npm run tauri signer generate -- -w ~/.tauri/ingestr.key
   ```

2. In `src-tauri/tauri.updater.conf.json` replace the two `REPLACE_ME` values: `pubkey` with
   the contents of `~/.tauri/ingestr.key.pub`, and `endpoints` with the URL where you will
   publish `latest.json` (any static host or GitHub Releases works).

3. Build with the key in the environment; the release script then turns on the `updater`
   feature and produces the update archives and `.sig` files:

   ```sh
   export TAURI_SIGNING_PRIVATE_KEY="$(cat ~/.tauri/ingestr.key)"
   export TAURI_SIGNING_PRIVATE_KEY_PASSWORD="..."
   scripts/release-mac.sh
   ```

4. Bump `version` in `package.json`, `src-tauri/tauri.conf.json` and `src-tauri/Cargo.toml`,
   upload the `.app.tar.gz` (and `.sig`) plus a `latest.json` like this to the endpoint:

   ```json
   {
     "version": "0.2.0",
     "notes": "What changed",
     "pub_date": "2026-12-16T12:00:00Z",
     "platforms": {
       "darwin-aarch64": { "signature": "<contents of the .sig>", "url": "https://…/Ingestr_aarch64.app.tar.gz" },
       "darwin-x86_64": { "signature": "…", "url": "https://…/Ingestr_x64.app.tar.gz" }
     }
   }
   ```

With the feature on, *Check for Updates…* in the app menu (Help menu on Windows/Linux) and
Settings → General find and install updates; installing is refused while an ingest runs.
Builds without it have no menu item, and Settings shows "This build doesn't update itself".

## 3. ffmpeg: rely on the user's, or bundle it

Ingestr works without ffmpeg but needs it for video thumbnails, playing MXF/MTS and other
formats the system can't, and proxies. It looks, in order: the program chosen in
Settings → Tools & data, `INGESTR_FFMPEG`/`INGESTR_FFPROBE`, next to the Ingestr executable
(and `../Resources` in the macOS app), then the PATH and Homebrew/MacPorts/snap folders.

**Not bundled (current setup).** Smallest app, no licensing questions for you; users install
ffmpeg themselves (Homebrew, winget, apt) or point Settings at it.

**Bundled.** Add both programs as Tauri sidecars and they are found automatically:

1. Get static builds for each target and name them with the target triple, e.g.
   `src-tauri/binaries/ffmpeg-aarch64-apple-darwin`, `ffprobe-aarch64-apple-darwin`,
   `ffmpeg-x86_64-pc-windows-msvc.exe`, …
2. In `tauri.conf.json`: `"bundle": { "externalBin": ["binaries/ffmpeg", "binaries/ffprobe"] }`.
3. On macOS they must be signed with your Developer ID too; Tauri signs sidecars during the
   signed build.

Things to decide before bundling (this is a summary, not legal advice):

- **Size:** static ffmpeg + ffprobe add roughly 70–150 MB per platform/architecture.
- **License:** ffmpeg is LGPL 2.1+ by default, but builds with `--enable-gpl` (which include
  libx264) are GPL. Shipping either means including its license, saying which build it is and
  offering its source; check the terms of the build you pick. An LGPL build is the simpler
  choice to redistribute.
- **Proxies with an LGPL build:** on macOS proxies use Apple's hardware H.264 encoder
  (`h264_videotoolbox`), which LGPL builds have. On Windows/Linux the H.264 proxy uses libx264,
  which only GPL builds have; with an LGPL build choose ProRes Proxy instead.

## 4. Alpha releases for macOS

Without a Developer ID the app is signed ad hoc, so macOS asks people to allow it once
(System Settings → Privacy & Security → *Open Anyway*).

1. Set the version (e.g. `0.1.0-alpha.1`) in `package.json`, `src-tauri/tauri.conf.json` and
   `src-tauri/Cargo.toml`, commit and push.
2. Build: `gh workflow run build.yml -f platforms=macos`, then download the `ingestr-macOS`
   artifact from the run and try it.
3. Publish it: `gh release create v0.1.0-alpha.1 --prerelease --target main Ingestr_*.dmg`.
   Pre-release tags don't start another build.

## 5. Windows and Linux builds

See `.github/workflows/build.yml`: push a tag like `v0.2.0` (or run it by hand) on GitHub and
it builds macOS, Windows and Linux bundles. Signing secrets for it go in the repository's
GitHub Actions secrets, never in the workflow file.
