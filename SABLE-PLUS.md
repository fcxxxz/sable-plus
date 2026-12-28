# Sable Plus for desktop

Independent fork of Sable 26.12.3, modified 2026-12-25. Copyright in upstream
code and assets belongs to the original contributors. This local distribution
is independent of SableClient. See LICENSE (AGPL-3.0-or-later), LICENSE.sound,
TRADEMARKS.md, and the highlight.js BSD license included under licenses.

Upstream source is at https://git.sable.moe/SableClient/sable-next under tag
v26.12.3. The fork is maintained at https://github.com/fcxxxz/sable-plus. Distribute
the matching source archive with copies of the application. Links to Sable inside the application refer to upstream services.

## Desktop changes

The desktop package uses Electron, Svelte and the original Rust Matrix core.
It uses the local.sable.plus application and keyring namespace. Log in with
your Matrix homeserver, not the URL of a password manager. Manual server input
takes precedence over MXID-based discovery. Membership, role badges, presence,
resizable panels, offline grammars, searchable forwarding targets and local
history search are customized. For an empty first page from an eligible homeserver query, the desktop app
checks the local message index and keeps the same ordering for subsequent pages.
Desktop image clicks open the original in the default system viewer. Temporary
image copies use a private application directory and are removed after 15 minutes
or on quit. The default viewer may keep its own history. Only bitmap formats
recognized by the desktop handler are eligible. The fork has no automatic binary update channel.
It registers only its own login scheme and leaves existing Matrix handlers alone.
The optional upstream crash reporting service has no configured DSN.

## Global window shortcut

While Sable Plus is running, Command+Shift+S on macOS and Control+Shift+S on
Windows bring the main window to the front, restore it when minimized, or hide
it when focused. Change the switch under Settings → Desktop → Window. The
shortcut is registered by the app itself and released when it quits.

## Desktop releases

Run **Actions → Sable Plus Desktop Release → Run workflow** on a branch for a build-only check. The `desktop-*` artifacts and checksums are kept for seven days. GitHub presents them as artifact ZIPs. Extract the outer ZIP before checking the downloaded package.

A push of a version tag such as `v1.2.3` publishes a GitHub Release after every check succeeds. A suffix such as `-rc.1` marks a pre-release. The label on each binary follows the tag. A manual run uses the checked-out version. Each release contains the five desktop archives, source from the same commit and `SHA256SUMS`. No personal access token or signing keys are required. Only the job triggered by pushing a tag can write releases. Do not reuse or move a published tag.

## Local build

Use Node 26.15.1, pnpm 12.26.0, Python 3.9 or later, and curl. Windows packaging also requires 7-Zip. macOS packaging requires macOS with codesign and ditto. The repository includes the WASM model and bindings for Sable 26.12.3. Regenerating those from a matching Mac installation is optional.

```sh
pnpm install --frozen-lockfile --ignore-scripts
export SABLE_DESKTOP_ONLY=1 SABLE_BUILD_FLAVOR=stable SABLE_FOSS=1
export VITE_APP_VERSION=26.12.3 VITE_SENTRY_DSN="" SENTRY_AUTH_TOKEN=""
python3 -m unittest discover -s scripts/desktop-fork -p 'test_*.py'
pnpm exec svelte-kit sync
pnpm exec svelte-check --tsconfig ./tsconfig.desktop.json
pnpm exec vitest run --project node --project happy-dom --testTimeout=20000
VITE_SABLE_PLUS=1 pnpm exec vite build

# Choose one of mac, mac-x64, windows, linux-x64 or linux-arm64.
target=mac
python3 scripts/desktop-fork/prepare.py "$target" .desktop-cache
node scripts/desktop-fork/package.mjs "$target" .desktop-cache
python3 scripts/desktop-fork/archive.py "$target" electron/release/archives
```

When building multiple targets locally, run the final three commands sequentially. The targets share `electron/dist`. Each job on GitHub runs in a separate workspace.

## Native inputs

The desktop packaging path downloads verified runtime archives for Electron 45.6.1 and extracts the native addons from the corresponding Sable 26.12.3 release without executing the upstream installer. The pinned archives and module hashes are in [targets.json](scripts/desktop-fork/targets.json). The Linux bundles include the matching architecture of Venmic. If a cached file fails verification, replace it with a clean copy and investigate the mismatch.

These packages reuse pinned upstream Rust binaries. Changes to native Rust sources need a native rebuild and updated pins before they can ship. See [electron/build.mjs](electron/build.mjs) for the Cargo path without SABLE_PREBUILT_DIR, and [scripts/build/build-wasm.mjs](scripts/build/build-wasm.mjs) for the full web WASM build. Desktop tests exclude the browser-only workers from type checking and use the existing browser worker mock for the stack trace test.

The Mac binaries are ad hoc signed, without notarization. Windows packages are unsigned. Extract each archive as a whole before running. On Linux use the sable-plus executable in the extracted directory.
