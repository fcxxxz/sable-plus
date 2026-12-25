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

## Build from a checkout or the matching source archive

Use Node 26 and pnpm 12.26.0 on macOS arm64. The repository includes the 26.12.3
model bindings and binary. To generate them again from the matching Mac release,
use the optional model.mjs command below. The script verifies the exact model,
JavaScript and service-worker hashes, and compares export arities with Rust.
For a fresh source build of the WASM packages see scripts/build/build-wasm.mjs
and the toolchain in rust-toolchain.toml.

For each target platform, download the matching ZIP from [Electron 45.6.1](https://github.com/electron/electron/releases/tag/v45.6.1). Extract the two native modules from the matching [Sable 26.12.3 desktop package](https://git.sable.moe/SableClient/sable-next/releases/tag/v26.12.3). They are under `Contents/Resources/app.asar.unpacked/dist` on macOS or `resources/app.asar.unpacked/dist` on Windows. The packaging script verifies all three SHA-256 digests for the selected platform. Only the files for your chosen platform are required.

```text
.desktop-cache/
├── electron-v45.6.1-darwin-arm64.zip
├── electron-v45.6.1-win32-x64.zip
└── native/
    ├── mac/
    │   ├── sable_node.node
    │   └── sable_audiofox.node
    └── windows/
        ├── sable_node.node
        └── sable_audiofox.node
```

The normal electron/build.mjs Cargo build remains available without the
SABLE_PREBUILT_DIR variable for developers rebuilding native code.

```sh
pnpm install --frozen-lockfile --ignore-scripts
# Optional, if regenerating the packaged model
# node scripts/desktop-fork/model.mjs "/Applications/Sable.app/Contents/Resources"

export SABLE_DESKTOP_ONLY=1 SABLE_BUILD_FLAVOR=stable SABLE_FOSS=1
export VITE_APP_VERSION=26.12.3 VITE_SENTRY_DSN="" SENTRY_AUTH_TOKEN=""
node_modules/.bin/vitest run --project node --project happy-dom --testTimeout=20000
node_modules/.bin/svelte-check --tsconfig ./tsconfig.desktop.json
VITE_SABLE_PLUS=1 node_modules/.bin/vite build
node scripts/desktop-fork/package.mjs mac .desktop-cache
node scripts/desktop-fork/package.mjs windows .desktop-cache
```

Package in sequence since the two native builds share electron/dist. Output
is under electron/release/mac-arm64 and electron/release/win-unpacked.
The Mac app uses an ad hoc signature. The Windows build is an unsigned
portable folder. Keep all files together and start Sable Plus.exe.

The desktop type configuration excludes browser-only Rust workers. The node
worker stack test uses its existing mock and desktop-only virtual import
resolution. Running a web client requires the full upstream web WASM build.
