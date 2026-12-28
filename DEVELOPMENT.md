# SDH-Ludusavi Development Documentation

This document contains technical information for building, maintaining, and understanding the internal architecture of the SDH-Ludusavi plugin.

## Development Setup

Use `./run.sh` so Python virtual environments and caches stay outside Dropbox:

```bash
./run.sh uv sync --frozen
```

Python tooling state lives under `/tmp/sdh_ludusavi`. Rust build output is the exception:
`./run.sh` creates `/var/tmp/sdh_ludusavi` with mode 0700 if missing and sets
`CARGO_TARGET_DIR=/var/tmp/sdh_ludusavi/cargo-target`. Keep Rust target artifacts out of
Dropbox and the quota-limited `/tmp`.

Run Rust commands from `backend/` so Rustup discovers the pinned
`backend/rust-toolchain.toml` (including the toolchain and targets):

```bash
(
  cd backend
  ../run.sh cargo fmt --manifest-path Cargo.toml --check
  ../run.sh cargo clippy --manifest-path Cargo.toml --all-targets --locked -- -D warnings
  ../run.sh cargo test --manifest-path Cargo.toml --locked
)
```

## Project Structure

The installable Decky plugin is built from these required files:

- `plugin.json`: Decky plugin metadata.
- `package.json`: frontend package metadata and version.
- `backend/`: Rust source for the native Decky backend.
- `main.py`: the stock Decky SDK shim copied from revision `8e591b0`.
- `bin/backend`: the static musl executable added to the packaged ZIP.
- `src/index.tsx`: TypeScript frontend source.
- `assets/steamgrid/ludusavi/`: bundled local artwork source files for the plugin-managed Ludusavi launcher shortcut.
- `dist/`: generated frontend bundle, source map, and built frontend assets from `pnpm run build`, including hashed artwork files emitted from the local assets.
- `theme/`: CSS Loader manifest and status-row styles copied to `DECKY_HOME/themes/SDH-Ludusavi Status` when the plugin backend starts.
- `LICENSE`: redistributable license text.
- `NOTICE.md`: source lineage, third-party licenses, API integrations, and artwork provenance.

The Decky fork starts `bin/backend` directly using the `backend` field in `plugin.json`.
Stock Decky imports the root shim, which stages a runtime copy of the same executable and
relays RPCs and events. Neither loader uses a Python application backend.

### Frontend Dependencies

Install frontend dependencies when needed:

```bash
./run.sh pnpm install --frozen-lockfile --ignore-scripts
```

The repository uses `pnpm-lock.yaml` as the canonical frontend lockfile. Do not use `npm install` or add `package-lock.json`. The pnpm store and heavy virtual store are configured under `/tmp/sdh_ludusavi`; the local `node_modules/` directory is ignored and contains only pnpm links/bin shims needed by package scripts.

The project-owned `rollup.config.js` uses direct, build-only Rollup plugins for TypeScript, JSON, CommonJS, browser resolution, replacements, Decky globals, and bundled assets. It also removes only the generated `dist/` directory at the start of each build. Keep these direct dependencies and the configuration together when the build pipeline changes; they are not bundled runtime dependencies.

The exact `source-map-js` 1.2.2 override fixes indexed source-map denial of service
([GHSA-68fv-2mgg-jv7q](https://github.com/advisories/GHSA-68fv-2mgg-jv7q)).
Its matching quarantine exception is limited to that audited version; the normal
14-day release-age policy remains in force for other versions. This transitive
PostCSS/Vite dependency is development tooling, not plugin runtime code.

Vitest 4.1.12 fixes two `@vitest/mocker` redirect allowlist bypasses
([GHSA-qxg6-89mg-rqv8](https://github.com/advisories/GHSA-qxg6-89mg-rqv8),
[GHSA-xp26-3454-mjgp](https://github.com/advisories/GHSA-xp26-3454-mjgp)).
Its quarantine exceptions name only the exact 4.1.12 release set. The direct `vite`
8.1.6 pin fixes five Vite dev-server advisories, including
[GHSA-587h-7wmj-h5pm](https://github.com/advisories/GHSA-587h-7wmj-h5pm). Vite is a
Vitest peer dependency, so pnpm overrides do not replace it; 8.1.6 is older than
14 days and needs no exception. Both are test tooling, not plugin runtime code.

`react-dom` 18.3.1 and `linkedom` 0.18.12 are development-only dependencies for native status-row behavior tests. React DOM renders the row, and LinkeDOM supplies the DOM for selector and visibility checks. They are not bundled as Decky runtime dependencies. Live Deck checks are still required for computed Steam styles, native clipping, and MutationObserver behavior.

Native DOM fixture waits use standard timer callbacks wrapped in promises, not Node-specific promise timer APIs. Keep these fixtures compatible with the locked dependency graph on a clean install.

## Build & Packaging

Local packaging needs the bundled binary and license files. Fetch the pinned fork
release before packaging:

```bash
./run.sh uv run python scripts/fetch_ludusavi.py
```

The pin is `ludusavi-bundle.json`; downloads are cached under
`/var/tmp/sdh_ludusavi/ludusavi-bundle/`.

### Run the quality gates

```bash
./run.sh bash scripts/quality_gates.sh check
```

### Black-box backend RPC contract suite

The contract suite runs the same newline-delimited RPCs through either loader:

```bash
# Stock Decky shim (default); copies the built binary into an isolated plugin directory.
SDH_CONTRACT_BACKEND=shim ./run.sh uv run --frozen pytest tests/contract/

# Native fork path; starts the same executable directly.
SDH_CONTRACT_BACKEND=/var/tmp/sdh_ludusavi/cargo-target/x86_64-unknown-linux-musl/release/backend \
  ./run.sh uv run --frozen pytest tests/contract/
```

Build the binary as shown below first. `SDH_CONTRACT_SHIM_BINARY` can override the
binary copied by shim mode. Set `SDH_CONTRACT_LUDUSAVI_BIN` to a real Ludusavi
executable and `SDH_CONTRACT_REQUIRE_REAL=1` to require the real-Ludusavi cases.
CI uses the pinned fork binary for the real tier and runs the suite in both modes
against one musl backend binary.

The lifecycle tier exercises the preview-based restore decision, strict 120-second
timestamp margin, exact lease verification, pre-scope stop-only gate, cgroup freeze/thaw,
lease expiry and unload ordering.
The harness isolates Decky, HOME and XDG state and refuses to start unless its `flatpak` and
`systemctl` fakes resolve first on the backend's `PATH`; by default it does not invoke host
Ludusavi or `systemctl`. Gate fixtures use real user-systemd transient units with a unique ownership
marker, invocation identity, and ten-minute runtime limit. They refuse a pre-existing unit and
register independent cleanup before launch, including when the `systemd-run` client exits early.
The optional real tier uses the pinned fork binary from `ludusavi-bundle.json`
(release `v0.31.0-beallio.2`, reporting Ludusavi version 0.31.0):

```bash
SDH_CONTRACT_LUDUSAVI_BIN=/path/to/ludusavi SDH_CONTRACT_REQUIRE_REAL=1 \
  ./run.sh uv run pytest -o addopts='' tests/contract/test_contract.py -m real_ludusavi
```
The SDK example positive control has a separate selector; it is not a substitute for a production backend:

```bash
SDH_CONTRACT_SDK_EXAMPLE=/path/to/native_example \
  ./run.sh uv run pytest -o addopts='' tests/contract/test_contract.py -k native_sdk_protocol_positive_control
```

Without `SDH_CONTRACT_LUDUSAVI_BIN`, the real tier skips locally; `SDH_CONTRACT_REQUIRE_REAL=1`
makes a missing binary an error. The two network updater RPCs, `check_for_plugin_update` and
`revalidate_plugin_update`, are intentionally outside this contract suite.
Their discovery and validation decisions are checked without network access by Rust
tests using JSON data in `tests/contract/fixtures/github/recorded.json`.
Malformed manifests with missing or non-string source-version and generation-time fields are
rejected in both discovery and revalidation.
Updater checks snapshot settings before contacting the release client; concurrent settings changes,
unmatched install handoffs, and expired rate-limit cooldowns must not block updater calls.
Rust updater cache mutations reload the latest persisted state under the shared state lock, then
write atomically before publishing their in-memory result. Startup reconciliation uses the same
transaction so concurrent updater instances cannot overwrite a newer install handoff or notification.

### Build the Decky frontend:

```bash
./run.sh pnpm run build
```

### Run frontend supply-chain checks:

```bash
./run.sh pnpm run verify
```

### Create the Decky plugin zip locally:

Install `musl-gcc` first: the package is `musl-gcc` on Fedora and `musl-tools`
on Debian/Ubuntu. `run.sh` selects it for the musl target and reports a missing
compiler clearly. An explicitly configured `CC_x86_64_unknown_linux_musl` or
`CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER` takes precedence.

```bash
(cd backend && ../run.sh cargo build --target x86_64-unknown-linux-musl --release --locked)
./run.sh uv run --frozen python scripts/package_plugin.py
./run.sh uv run --frozen python scripts/validate_plugin_zip.py out/SDH-Ludusavi.zip
```

The release profile keeps backend code optimized for speed, optimizes dependency code
for size, and retains `panic = "unwind"` for SDK error replies and cleanup.

The packager defaults to `$CARGO_TARGET_DIR/x86_64-unknown-linux-musl/release/backend`;
use `--backend PATH` to select another static x86-64 backend executable. It rejects
missing or dynamically linked backend inputs. The ZIP also includes the bundled
glibc-linked x86-64 Ludusavi executable at `bin/ludusavi` with mode 0755, and
its licenses under `licenses/ludusavi/`, alongside the shim, frontend, theme,
README, LICENSE and NOTICE. The local post-commit hook builds the musl backend
and frontend and appends the git hash to the package version.

The ZIP also includes `theme/`. Startup deploys only the managed theme files into Decky's themes directory. Decky runs the same uninstall hook for updates and removal, so the hook keeps a small backup of CSS Loader's choices in the plugin runtime-data directory and restores it on the next install. CSS Loader may need its **Refresh** control after a first install because creating a new theme directory does not necessarily trigger its optional file watcher.

## Licensing and Provenance

Project-authored SDH-Ludusavi code is licensed under MIT. The project originally began as a fork
of GedasFX/decky-ludusavi, and retained portions from that project and the underlying
SteamDeckHomebrew Decky plugin template remain BSD-3-Clause. The copied stock-loader
shim is 0BSD. Frontend libraries, icon sets, external runtime
integrations, and SteamGridDB artwork retain their respective upstream terms. SDH-GameSync is
credited as design inspiration for the game-launch pause and pre-launch save-check concept; no
SDH-GameSync code is bundled. Keep `LICENSE` and `NOTICE.md` synchronized with dependency, asset,
and packaging changes.

### Release Packaging and Workflows

GitHub Actions is the only publisher for public releases. Do not build, upload, or tag releases manually on GitHub unless instructed.

#### Stable Release Process

To create a stable release:
1. Bump and align the versions in `package.json` and `plugin.json`:
   ```bash
   ./run.sh uv run python scripts/set_release_version.py X.Y.Z
   ```
2. Write the release notes at `docs/releases/vX.Y.Z.md`. The first line must be an H1
   (`# vX.Y.Z — Short summary`), which becomes the GitHub release title; everything below
   it becomes the release body. Also increment the demo `cacheBuster` in `README.md` so the
   image refreshes for the new tag.
3. Run quality checks locally:
   ```bash
   ./run.sh bash scripts/quality_gates.sh check
   ```
4. Commit the changes and tag it:
   ```bash
   git add package.json plugin.json assets/icon.png docs/releases/vX.Y.Z.md
   git commit -m "chore(release): prepare vX.Y.Z"
   git tag vX.Y.Z
   git push origin main vX.Y.Z
   ```
5. The GitHub Actions release workflow will trigger on tag push to validate, build, and publish the release.
   The publish step resolves `docs/releases/vX.Y.Z.md` via `scripts/release_notes.py`. If that file is
   absent the release still publishes, falling back to GitHub's auto-generated notes and the bare tag
   name as the title — so missing notes degrade, they do not block.
6. Immediately run the post-release sync script to bump `dev` to the next patch version and sync it with `main`:
   ```bash
   ./scripts/post_release_sync.sh
   ```
   This will automatically commit the version bump and push `dev`.

#### Prerelease (Dev) Release Process

To publish a development prerelease for testing, run:
```bash
./scripts/request_dev_release.sh <base_version> [commit]
```
This triggers the manual `dev-release.yml` GitHub workflow for the specified base version and commit.

`<base_version>` must be the next *unreleased* stable version. Both `request_dev_release.sh`
and the `dev-release.yml` workflow refuse a base that is not strictly ahead of the highest
released stable tag (not just an exact tag match), using the shared rule in
`scripts/version_guard.py` (`check-base`). This prevents the `dev` branch from drifting
behind `main` and emitting dev builds that sort *below* the current stable release. If you
hit this refusal, sync `main` into `dev` and bump `package.json`/`plugin.json` to the next
version first. The version guard checks that the declared version stays ahead of the latest stable tag.

#### Release Artifacts

The packaging automation produces the following versioned artifacts:
- `SDH-Ludusavi-vX.Y.Z.zip`: The Decky-compliant plugin archive containing a single `SDH-Ludusavi/` root directory.
- `SDH-Ludusavi-vX.Y.Z.zip.sha256`: A checksum file containing the SHA-256 hash of the ZIP.
- `SDH-Ludusavi-vX.Y.Z.manifest.json`: A manifest metadata file containing information about the release version, source version, release tag, update channel (e.g. `stable` or `dev`), and archive checksum.

## State and Runtime Privileges

The native backend stores compatible JSON settings in `DECKY_PLUGIN_SETTINGS_DIR/settings.json`
and cache data in `DECKY_PLUGIN_RUNTIME_DIR/cache.json`, preserving unknown keys. The cache
includes game status, app ID markers, shortcut IDs, and operation history. The plugin does not
write mutable data under `DECKY_PLUGIN_DIR`, because Decky can replace it during updates.
Python tooling caches live under `/tmp/sdh_ludusavi`; Rust output and disposable scratch live
under `/var/tmp/sdh_ludusavi`.

### Frontend Selected-Game State

The frontend deliberately keeps two game-selection values with different lifetimes. `selectedGame` is ephemeral view state: it identifies the game currently displayed in the QAM and may change through Steam-context selection, refresh resolution, or a manual dropdown choice. `settings.selected_game` is the persisted fallback preference. Within frontend settings mutations, only `onGameChange` writes that preference. `applySettings` must never change `selectedGame`; hydration may seed the displayed game from the persisted preference only while the displayed value is empty.

A deliberate dropdown choice suppresses exactly one subsequent Steam-context auto-selection while the QAM is visible, preventing dropdown-induced visibility churn from replacing that choice with the running game. The suppression is one-shot: after it is consumed, a genuine QAM close and reopen still auto-selects the running game.

`plugin.json` does not request Decky's `_root` flag. The backend runs as the Decky user so Ludusavi can access that user's configuration, backup metadata, and Flatpak runtime state.

## Ludusavi Integration Details

The backend first tries `<DECKY_PLUGIN_DIR>/bin/ludusavi` when it is a regular
executable file and `--config N --version` succeeds. If it exists but fails,
the backend warns and falls back to the existing Flatpak discovery. If neither
works, it reports: `Ludusavi is not available: the bundled copy could not run and the Ludusavi Flatpak was not found`.

`N` is `$XDG_CONFIG_HOME/ludusavi` when `XDG_CONFIG_HOME` is set and absolute,
otherwise `$HOME/.config/ludusavi`. `F` is
`$HOME/.var/app/com.github.mtkennerly.ludusavi/config/ludusavi`. Normal calls
are `[exe, "--config", N, ...args]` or
`[flatpak, "run", "com.github.mtkennerly.ludusavi", "--config", N, ...args]`.
The backend supplies Deck-compatible environment overrides, including
`XDG_RUNTIME_DIR` when Decky omits it, and clears `LD_LIBRARY_PATH` for
Ludusavi subprocesses without changing the backend environment.

On client creation for either runner, migration is idempotent and non-fatal:
errors are logged as warnings, and it is skipped if N and F canonicalize to the
same directory. If N's `config.yaml` is absent according to `symlink_metadata`
(a dangling symlink counts as present), and F's is a file following symlinks,
it creates N as needed and copies the bytes via a temporary file in N and rename.
It never overwrites or deletes files in N. It copies F's `manifest.yaml` and
`cache.yaml` via temporary files and rename only when neither exists in N, both
exist in F, and the present string `/manifest/url` values from
`<runner> --config F config show --api` and `--config N config show --api`
match. Otherwise it copies neither and Ludusavi downloads its own list.

The successful version check is cached in memory. For Flatpak, forced refresh
reuses it only when `flatpak info --show-location` resolves to the same canonical
deployment; a failed command or unavailable or changed deployment discards the
cached client. The Flatpak cache assumes immutable OSTree deployments.

### Ludusavi Launcher Shortcut

When launching the Ludusavi GUI, the plugin uses a visible non-Steam shortcut named `"Ludusavi"`. The plugin searches Steam's app list by that exact name before using the cached AppID. If a matching shortcut already exists, the plugin adopts the matching shortcut and refreshes its cached AppID instead of creating a duplicate.

If no named shortcut exists, the plugin validates the cached AppID and renames that shortcut to `"Ludusavi"` when it is still present. If the cache points to a deleted shortcut, the plugin creates a new visible `"Ludusavi"` shortcut, stores the new AppID, and updates its executable, launch options, compatibility tool, and bundled artwork before launch.

### QAM Cache Markers & Limitations

To support instant Quick Access Menu (QAM) load times (< 1ms) after a system reboot, the plugin utilizes a composite modification time marker. The adapter stats three core configuration and database metadata files in Ludusavi's config directory: `config.yaml`, `cache.yaml`, and `manifest.yaml`.

This composite marker changes whenever the user modifies Ludusavi settings, backs up/restores a game, or downloads a manifest update using the Ludusavi GUI or CLI.

In addition to the persisted config and Steam `installed_app_ids` markers, the backend tracks an in-memory removable-drive mount generation counter by watching `/proc/self/mounts` (`POLLPRI`) for mount additions and removals directly under `/run/media/<user>/<volume>`. Any matching mount change invalidates the QAM refresh cache immediately. On a mount addition, a background worker waits ~2 seconds to merge bursts and let Steam settle, runs a non-forced full scan once the operation lock is free, and pushes the resulting `RefreshResult` to the frontend over the `tracking_changed` Decky event so open UI surfaces update without pressing **Refresh Games**. Unmounts invalidate the cache without running an immediate scan; drives swapped while powered off still trust the persisted cache at boot, and if Steam updates `installed_app_ids` after mounting a Steam library, the next QAM open performs at most one fallback scan.

**Limitation on External Backups Modifications:**
Because the plugin uses an $O(1)$ constant-time metadata check to prevent blocking the Steam Deck UI thread, it does not scan the backups directory directly. If folders or files are added, modified, or deleted within the backups directory externally (e.g., via Dropbox, Syncthing, or manual folder management outside of the Ludusavi executable), the config markers remain unchanged. In such multi-device or manual sync environments, the cached status will not immediately update until a fresh backup/restore is run via Ludusavi or the user manually presses the refresh button in the QAM.

### SteamOS Multi-Window UI & CSS Styling Constraints

The Steam Deck user interface (SteamOS Big Picture Mode / Overlay / QAM) runs inside a multi-window Chromium Embedded Framework (CEF) environment. This has critical implications for UI styling and lifecycle logic:

#### Multi-Window DOM Isolation
- **The Problem:** The Quick Access Menu (QAM) overlay panel and the background plugin loader context run in separate window contexts with isolated `document` instances.
- **Why it matters:** Programmatically appending a stylesheet (`<style>` tag) to `document.head` during plugin initialization inside `definePlugin` only affects the background/main window. The stylesheet will **not** be loaded or visible inside the QAM's document window.
- **The Solution:** To style QAM components reliably, stylesheets must be rendered **declaratively directly within the React JSX tree** of the visible component (e.g. `<style>{dropdownStyleEl.textContent}</style>`). This forces React to mount the styles directly into the active QAM window's DOM.

#### Flexbox Layout & Text Truncation Constraints
- **Case-Insensitive Class Selectors:** SteamOS frequently updates its UI stylesheets, including randomized class suffixes (e.g., `.dropdown_DropdownButton_12345` vs `.dropdown_DropdownButton_Label_abcde`). CSS selectors targeting these elements should use case-insensitive matches (e.g., `[class*="dropdown" i]`) to prevent breaking changes on client updates.
- **Flex Shrink Propagation:** Interactive components (like `DropdownItem`) are nested inside several layers of flex containers. If a child element has `white-space: nowrap` (e.g., a long game title), it forces the flex items to expand to their maximum width unless `min-width: 0 !important` and `max-width: 100% !important` are recursively applied to all elements in the parent chain.

## Code Quality Boundaries

### Backend: Updater Orchestration and State
`backend/src/updater.rs` owns release selection, validation, cooldowns, installer
handoff and reconciliation. It uses the shared persistence layer to reload and
atomically save state under a lock; the service exposes the corresponding RPCs.
Settings and cache schemas remain compatible with the previous backend.

### Backend: Launch-Gate Scope Freezing

The launch gate requires a unified cgroup v2 hierarchy and a user systemd manager that
supports `systemctl --user freeze` and `systemctl --user thaw`. Steam may publish its lifetime
PID just before moving that process from the user's `app.slice` into its exact application
scope. The backend validates the PID's owner and `/proc/<pid>/stat` start ticks. It may use a
stop-only `SIGSTOP` gate only for the exact pre-scope membership patterns in the
contract: it confirms the thread group is stopped and the PID has no children, then
returns without retrying discovery while the process is stopped. Every other incomplete or
malformed cgroup path, changed identity, wrong owner, path escape, and invalid unit fails closed.

Once the exact scope appears, the backend derives the authoritative
`app-steam-app<appid>-<pid>.scope` from the bootstrap PID's own `/proc` cgroup membership,
accepts only the current user's exact scope beneath `app.slice`, and records its directory
device/inode identity. It never accepts a caller-provided unit or freezes a parent slice.
The `systemctl` child uses the Deck user's explicit systemd bus values or defaults
`XDG_RUNTIME_DIR` and `DBUS_SESSION_BUS_ADDRESS` when absent. A Decky/PyInstaller
`LD_LIBRARY_PATH` is cleared in the copied child environment without mutating the plugin
process environment.

A scoped pause succeeds only after `cgroup.freeze` reports the requested state and the
`frozen` field in `cgroup.events` reports completion. The bootstrap stop is released only after
the same PID identity is confirmed inside that verified scope; the freezer state is checked
again after release. An eligible pre-scope pause instead remains a stop-only lease whose
release is checked against that PID identity. Commands, scope acquisition, and state polling
have separate short bounded timeouts. Missing systemd or cgroup support, an invalid/stale
identity, and any incomplete transition fail closed, unwind the original PID stop when its
identity still matches, and best-effort thaw a partial scope. Renewals verify that the stored
scope remains frozen, or that a stop-only PID identity remains stopped. Leases last 30 seconds,
can be renewed, and have an absolute 240-second ceiling. Explicit resume, lease expiry, the
absolute watchdog ceiling, and plugin shutdown first request cancellation for the exact pinned
operation; the scope is thawed only after its cancellation callback returns and its worker
confirms completion. If process-group termination or reaping cannot be confirmed, the gate
remains held and release is reported as failed rather than risking concurrent save writes.

The watchdog blocks until notified when no leases exist; with leases, it waits for the
earliest renewal expiry or absolute ceiling, capped at one second.

Every start-side mutation — the normal start restore and both conflict choices including
`keep_local` — requires the exact backend-owned `(pid, lease_id)` pair. After the coordinator
lock is acquired, the watchdog atomically revalidates and pins that lease before the managed
executor can start Ludusavi. A missing, stale, mismatched, expired, resumed, or concurrently
released gate returns `gate_lost` and makes no mutation. Each real Ludusavi operation and every
preview/status check has a 180-second subprocess ceiling. The frontend running-status strip has
a separate 210-second cleanup boundary, and the backend launch-gate emergency boundary is 240
seconds. Automatic lifecycle checks may wait up to 30 seconds for the coordinator so they can
inspect fresh state; automatic mutations remain fail-fast after that check, preventing stale
decisions. A remaining `operation_running` result is a visible failure, not a silent autosync
completion. Syncthing's independent 120-second pre-game and 300/900-second post-game observation
limits are unchanged.

The Rust backend logs `Launch gate acquired for root PID ...` and
`Watchdog releasing launch gate for root PID ...: ...`. The log analyzer recognizes those
messages and historical process-tree and scope messages so `launch_gate.lease_expired` and
`launch_gate.resume_before_resolution` remain comparable across versions. It also recognizes
historical gate-startup failures as `launch_gate.scope_acquisition_failed`,
`launch_gate.scope_freeze_failed`, and `launch_gate.conflict_skipped` findings.

### Backend: Single-Instance Enforcement

At startup, the backend identifies stale siblings by the current UID, a strictly older
`/proc/<pid>/stat` start time, and a byte-for-byte match of the complete NUL-delimited
`/proc/<pid>/cmdline`. It never matches a command-line prefix. In the fork build, argument
zero is the backend executable path; under the stock Decky shim, the backend runs from its
runtime-directory copy. Requiring the complete command line prevents matching the Python
shim or an unrelated plugin invocation. At most eight stale siblings are handled; each gets
three seconds to exit after `SIGTERM`, then one second after `SIGKILL`. Process identity is
rechecked before signalling so a reused PID is not treated as the older instance.

### Backend: Syncthing Connectivity and Activity

Syncthing watch startup resolves the deepest configured folder containing Ludusavi's
backup path. The `/rest/system/connections` endpoint is used only to intersect currently
connected device IDs with the remote devices configured for that folder. Its global and
per-device byte counters are intentionally ignored because a single connection can carry
traffic for multiple folders.
Configured loopback API path prefixes are retained for every REST request, and a watch removes
itself from manager ownership when its TTL expires even if the frontend never sends a stop call.

BrowserView activity and transfer direction instead come from folder-scoped sources:
`/rest/db/status?folder=<folder-id>` and events whose `folder` matches the resolved
folder. Watched-folder syncing/download/item evidence indicates downloading. For a
post-game watch, the backend also obtains a `/rest/db/completion` baseline for each
currently connected relevant peer and reduces `FolderCompletion` only when both its
folder and its remote device belong to the resolved folder. A peer is behind when its
completion is below 100% or any of `needBytes`, `needItems`, or `needDeletes` is positive.

A watched-folder local-index advance marks an outbound mutation. Each connected relevant
peer must provide a completion observation made after that mutation before it can
acknowledge the change; the implementation compares event ordering and monotonic
observation times, never the remote `FolderCompletion.sequence` with the Deck's local
sequence. Newly observed mutation or incomplete-peer evidence has a 2.5-second
observation hold, so an index update and a final completion in one REST event batch remain
visible to the frontend's 500 ms poller. Post-game COMPLETE therefore requires local
settlement plus fresh, no-need reports from every peer that is still connected and relevant.
Disconnected or offline configured peers are deliberately outside that confirmation.

Non-empty watched-folder `RemoteDownloadProgress` remains supplemental upload evidence,
but is not authoritative: a remote puller's transient block requests can be absent while
the peer is still catching up. Pre-game watches never query peer completion and retain
their local/incoming launch-gate classification unchanged. Scan, index, sequence, and need
signals may keep an update in progress without inventing a transfer direction. Transition
diagnostics report only phase, peer counts, and aggregate need totals; they never log or
return device IDs, completion payloads, or connection byte counters.

### Frontend: Steam Runtime and View Ownership
The frontend strictly isolates untyped runtime access and splits massive components by responsibility:
- **Steam Runtime Validation**: All direct accesses to private global objects like `(window as any).SteamClient` are banned outside `steamRuntime.ts`. This module safely guards, wraps, and exposes the required Steam runtime methods, preventing fatal crashes during render.
- **Controller/Source/Surface Ownership**:
  - **Controllers**: Modules like `gameLifecycleController.tsx` and `pluginUpdateController.tsx` handle business logic and state machine transitions.
  - **Sources**: Modules like `steamLifecycleSource.ts` adapt Decky/Steam events (e.g. `onAppStart`) into standard observables for the controllers.
  - **Surfaces**: React UI components (like `autoSyncStatusSurface.tsx`) act as thin adapters, delegating DOM operations to decoupled rendering modules (`autoSyncStatusRenderer.tsx`) and native view management (`autoSyncStatusBrowserView.ts`).

## Technical Reference: Status & Operations

### Frontend Diagnostic Logging

Frontend user flows log through `src/utils/logging.ts`, which writes to the matching
browser console level and forwards the same entry to the backend diagnostic log buffer.
Structured UI entries use this format:

```text
SDH-Ludusavi:[LABEL] [GAME_NAME]: message
```

Fields are sorted for stable searching. UI code should log transitions at controller
and action boundaries: requested, started, completed, skipped, superseded, failed, or
rolled back.

**Diagnostic Logging Contract:**
Do not log React renders, full settings objects, environment values, full checksums, or high-frequency polling samples.
Explicitly prohibited in routine logs:
- Full RPC-result object serialization (e.g., `JSON.stringify(operationResult)`).
- Raw save paths, home directories (e.g., `/home/deck`), or nested file registries.
- Massive JSON payloads or runtime property inventories.

Instead, use `summarizeLifecycleResult` or similar pure summary helpers to log bounded fields (status, operation, reason, canonical game, and aggregate counts).

**Log Regression Analyzer:**
To run deterministic regression checks against field logs, pull them to `/tmp/sdh_ludusavi` and run the analyzer:
```bash
./run.sh uv run python scripts/pull_plugin_logs.py --host steamdeck
./run.sh uv run python scripts/analyze_plugin_logs.py /tmp/sdh_ludusavi/steamdeck/logs
./run.sh uv run python scripts/analyze_plugin_logs.py --strict --format json <path>...
```
The JSON format output can be inspected for automated processing. The analyzer checks for the following stable rule IDs:
- `launch_gate.backend_match_after_untracked_start`
- `launch_gate.resume_before_resolution`
- `launch_gate.lease_expired`
- `syncthing.watch_ttl_expired`
- `diagnostics.error_or_traceback`
- `diagnostics.oversized_or_raw_payload`

**Deck Screenshots:**
To capture what the Deck is showing right now (useful for UI verification alongside the logs):
```bash
./scripts/deck_screenshot.sh                 # writes out/deck-screenshot-<UTC stamp>.png
./scripts/deck_screenshot.sh /tmp/shot.png   # or an explicit path
```
The Deck runs a gamescope session, so `grim`/`spectacle` do not work; the script drives
`gamescopectl screenshot` over SSH. Because `gamescopectl` returns before the PNG is written,
the script polls for a stable file size before copying it back and then removes the remote temp
file. Override `DECK_HOST` (default `steamdeck`), `DECK_UID` (default `1000`), or
`DECK_SCREENSHOT_TIMEOUT` (default `15` seconds) as needed. The script runs directly, not through
`./run.sh`: it needs no project virtualenv.

The primary operation labels are:

- `ui`: plugin, QAM, initialization, and cache-selection events.
- `ui_settings`: optimistic settings requests and persistence outcomes.
- `refresh`: manual game-list refresh events.
- `Backup` / `Restore`: manual game operations.
- `launcher`: Ludusavi launcher actions.
- `logs`: plugin and Ludusavi log-modal actions.
- `lifecycle`: Steam lifecycle source setup, fallback, and failures.

### Game Status Values
- `has_backup`: Ludusavi recognizes at least one backup for the game.
- `needs_first_backup`: Ludusavi recognizes the game, but no backup exists yet.
- `configured`: Fallback state for ambiguous status data.
- `error`: Ludusavi reported a failed file, registry item, or invalid game state.

### Operation Result Values
- `backed_up`: A backup operation completed.
- `restored`: A restore operation completed.
- `skipped`: The plugin intentionally did not run backup or restore.
- `failed`: The frontend caught an unexpected operation failure.

### Skip Reasons
- `auto_sync_disabled`: Automatic Sync is off.
- `operation_running`: A lifecycle check exceeded its 30-second coordinator wait, or an
  automatic mutation encountered the fail-fast coordinator lock. This is surfaced as one visible
  autosync failure instead of a silent skip.
- `unmatched_game`: Confident match with a Ludusavi game name failed.
- `no_backup`: Restore requested, but no backup exists.
- `local_current`: Local save is already current.
- `ambiguous_recency`: Recency could not be proven; launch-gated conflict modal was shown.
- `conflict_unresolved`: User dismissed the conflict modal.

### Durable History Entries
- `last_backup`: Latest successful backup.
- `last_restore`: Latest successful restore.
- `last_skip`: Latest intentional skip.
- `last_failure`: Latest game-scoped exception.

### Operation Status Fields
- `is_running`: `true` while the global operation lock is held.
- `name`: Active operation name (`refresh`, `backup`, `restore`, `versions`).
- `game_name`: Game associated with the active operation.
- `last_result`: `ok`, `failed`, or `null`.
- `last_error`: Latest operation error text.

## Validation

Before committing changes, run:

```bash
./run.sh bash scripts/quality_gates.sh check
./run.sh bash scripts/check_tdd.sh
```
