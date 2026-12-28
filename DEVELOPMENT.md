# SDH-Ludusavi Development Documentation

Technical reference for building, testing, releasing, and maintaining SDH-Ludusavi.

## Contents

- **Part 1: Contributor Workflow**
  - [Development Setup & Cache Isolation](#development-setup--cache-isolation)
  - [Repository & Package Layout](#repository--package-layout)
  - [Frontend Build & Supply-Chain Policy](#frontend-build--supply-chain-policy)
  - [Quality Gates, Contract Suite & Local Packaging](#quality-gates-contract-suite--local-packaging)
  - [Diagnostic Logging & Field Debugging](#diagnostic-logging--field-debugging)
  - [Releases, Provenance & Artifact Signing](#releases-provenance--artifact-signing)
- **Part 2: Architecture & Technical Reference**
  - [State Persistence, Cache Invalidation & Single-Instance Lifecycle](#state-persistence-cache-invalidation--single-instance-lifecycle)
  - [Ludusavi Runner, Flatpak Migration & Launcher Shortcut](#ludusavi-runner-flatpak-migration--launcher-shortcut)
  - [Automatic Lifecycle, Launch Gate & Conflict Resolution](#automatic-lifecycle-launch-gate--conflict-resolution)
  - [Syncthing Activity Watcher](#syncthing-activity-watcher)
  - [Frontend Architecture, Status Surfaces & CSS Loader Theme](#frontend-architecture-status-surfaces--css-loader-theme)
  - [State, Durable History & Status Schema Reference](#state-durable-history--status-schema-reference)

---

# Part 1: Contributor Workflow

## Development Setup & Cache Isolation

Always run project tooling through `./run.sh` so virtual environments, caches, and build artifacts stay outside the repository:

- Python virtual environment and tooling caches (`uv`, `ruff`, `pytest`, `coverage`, `pnpm` store) live under `/tmp/sdh_ludusavi`.
- Rust target output, disposable scratch files, and downloaded Ludusavi bundles live under `/var/tmp/sdh_ludusavi` (`./run.sh` creates `/var/tmp/sdh_ludusavi` with mode `0700` and exports `CARGO_TARGET_DIR=/var/tmp/sdh_ludusavi/cargo-target`).

Install Python and frontend dependencies:

```bash
./run.sh uv sync --frozen
./run.sh pnpm install --frozen-lockfile --ignore-scripts
```

Run Rust commands from `backend/` so `rustup` picks up `backend/rust-toolchain.toml` (including pinned toolchain and `x86_64-unknown-linux-musl` target):

```bash
(
  cd backend
  ../run.sh cargo fmt --manifest-path Cargo.toml --check
  ../run.sh cargo clippy --manifest-path Cargo.toml --all-targets --locked -- -D warnings
  ../run.sh cargo test --manifest-path Cargo.toml --locked
)
```

## Repository & Package Layout

| Path | Purpose |
| --- | --- |
| `plugin.json` | Decky plugin metadata (`api_version: 1`, `backend: "bin/backend"`). Never requests `_root`. |
| `package.json` | Frontend package metadata, version, scripts, and `pnpm` overrides. |
| `backend/` | Rust source for the native Decky backend (`bin/backend` in the packaged ZIP). |
| `main.py` | Stock Decky SDK shim copied from revision `8e591b0` (0BSD). |
| `src/` | TypeScript/React frontend source (`src/index.tsx` entry point). |
| `assets/steamgrid/ludusavi/` | Bundled local PNG artwork (`grid_p.png`, `grid_l.png`, `hero.png`, `logo.png`) for the `"Ludusavi"` shortcut. |
| `dist/` | Rollup-built frontend bundle, source map, and hashed assets from `pnpm run build`. |
| `theme/` | CSS Loader manifest (`theme.json`) and stylesheets (`layout.css`, `clean.css`, `custom.css`) deployed to `DECKY_HOME/themes/SDH-Ludusavi Status`. |
| `docs/releases/` | Authored user-facing release notes (`vX.Y.Z.md`) resolved by `scripts/release_notes.py` during release publishing. |
| `bin/backend`, `bin/ludusavi`, `licenses/ludusavi/` | Packaged executables and bundled Ludusavi licenses assembled by `scripts/package_plugin.py`. |
| `README.md`, `LICENSE`, `NOTICE.md` | Packaged user documentation and legal provenance/attributions. |

The native-plugin Decky fork starts `bin/backend` directly using `plugin.json`. Stock Decky imports `main.py`, which stages a runtime copy of the same executable and relays newline-delimited JSON RPCs and events. Neither loader runs a Python application backend. Both run as the Decky user (not root) so Ludusavi can read user configuration, backups, and Flatpak state.

## Frontend Build & Supply-Chain Policy

Build and verify the frontend:

```bash
./run.sh pnpm run build
./run.sh pnpm run verify
```

- **Canonical lockfile:** `pnpm-lock.yaml` is the only frontend lockfile. Do not run `npm install` or commit `package-lock.json`. The `pnpm` store and virtual store live under `/tmp/sdh_ludusavi`; local `node_modules/` is gitignored and holds only package links/shims.
- **Rollup pipeline:** `rollup.config.js` uses direct build-only Rollup plugins (TypeScript, JSON, CommonJS, browser resolution, replacements, Decky globals, and bundled assets) and cleans only `dist/` at build start. Keep those dev dependencies synchronized with `rollup.config.js`.
- **Release-age quarantine & overrides:** `pnpm-workspace.yaml` enforces a 14-day release-age policy (`minimumReleaseAge`), with narrow version-pinned quarantine exceptions and `package.json` overrides/peers used only when needed for audited security fixes in development tooling.
- **DOM test harness:** `react-dom` and `linkedom` are development-only dependencies for native status-row behavior tests (never bundled at runtime). Native DOM fixture waits use standard promise-wrapped timer callbacks rather than Node-specific promise timer APIs. Live Deck verification is still required for computed Steam styles, clipping, and `MutationObserver` timing.

#### Known Potential Vulnerability: npm package-lock Checks

This project intentionally keeps `pnpm-lock.yaml` as the canonical frontend lockfile. The npm-only controls requested for `package-lock.json` are therefore tracked as a known potential gap rather than implemented as a second lockfile.

If the project migrates to npm in the future, replace the pnpm checks with:

- `npm ci --ignore-scripts`
- `npm audit --audit-level=moderate`
- `npm audit signatures`
- `npx osv-scanner --lockfile package-lock.json`
- `package-lock.json` inspection for dependencies with `hasInstallScript: true`

Current pnpm equivalents:

- `pnpm install --frozen-lockfile --ignore-scripts`
- `pnpm audit --audit-level moderate`
- `osv-scanner --lockfile pnpm-lock.yaml` when available
- `scripts/check_pnpm_install_scripts.py pnpm-lock.yaml` for `requiresBuild: true`

## Quality Gates, Contract Suite & Local Packaging

### Full Validation Gates

Run before every commit:

```bash
./run.sh bash scripts/quality_gates.sh check
./run.sh bash scripts/check_tdd.sh
```

`scripts/quality_gates.sh` runs Ruff check/format, Rust `fmt`/`clippy`/`test`, static `x86_64-unknown-linux-musl` release build, `ty` type-checking on `scripts/` and `tests/`, `pnpm install --frozen-lockfile`, `pytest` (including contract tests), and `pnpm run verify`. `scripts/check_tdd.sh` enforces that staged changes to production Rust code in `backend/src/` include a corresponding unit-test region or `tests/contract/` change.

### Black-Box Backend RPC Contract Suite

`tests/contract/` executes the same newline-delimited RPC contract through either loader path (build the musl binary first):

```bash
# Stock Decky shim (default); copies the built binary into an isolated plugin directory.
SDH_CONTRACT_BACKEND=shim ./run.sh uv run --frozen pytest tests/contract/

# Native fork path; starts the static executable directly.
SDH_CONTRACT_BACKEND=/var/tmp/sdh_ludusavi/cargo-target/x86_64-unknown-linux-musl/release/backend \
  ./run.sh uv run --frozen pytest tests/contract/
```

Key environment variables and isolation guarantees:

- `SDH_CONTRACT_SHIM_BINARY` overrides the binary staged by shim mode.
- The harness isolates `DECKY_*`, `HOME`, and `XDG_*` state and refuses to start unless its `flatpak` and `systemctl` fakes resolve first on the backend `PATH`.
- Launch-gate fixtures use real user-systemd transient units with a unique ownership marker, invocation identity, and 10-minute runtime ceiling; they refuse pre-existing units and register independent cleanup before launch.
- Optional real-Ludusavi tier (uses the pinned fork binary from `ludusavi-bundle.json`, fetched into `/var/tmp/sdh_ludusavi/ludusavi-bundle/` via `./run.sh uv run python scripts/fetch_ludusavi.py`):

  ```bash
  SDH_CONTRACT_LUDUSAVI_BIN=/path/to/ludusavi SDH_CONTRACT_REQUIRE_REAL=1 \
    ./run.sh uv run pytest -o addopts='' tests/contract/test_contract.py -m real_ludusavi
  ```

  Without `SDH_CONTRACT_LUDUSAVI_BIN`, real-Ludusavi cases skip locally; `SDH_CONTRACT_REQUIRE_REAL=1` turns a missing binary into a failure.
- SDK example positive control (separate selector; not a substitute for the production backend):

  ```bash
  SDH_CONTRACT_SDK_EXAMPLE=/path/to/native_example \
    ./run.sh uv run pytest -o addopts='' tests/contract/test_contract.py -k native_sdk_protocol_positive_control
  ```

- The two network updater RPCs (`check_for_plugin_update` and `revalidate_plugin_update`) are intentionally outside the live contract suite and are tested offline by Rust unit tests against recorded GitHub payloads in `tests/contract/fixtures/github/recorded.json`.

### Local Packaging (`musl`)

Install `musl-gcc` first (`musl-gcc` on Fedora, `musl-tools` on Debian/Ubuntu); `./run.sh` selects it automatically unless `CC_x86_64_unknown_linux_musl` or `CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER` is already set. Fetch the pinned Ludusavi bundle, build the static musl backend, package, and validate:

```bash
./run.sh uv run python scripts/fetch_ludusavi.py
(cd backend && ../run.sh cargo build --target x86_64-unknown-linux-musl --release --locked)
./run.sh uv run --frozen python scripts/package_plugin.py
./run.sh uv run --frozen python scripts/validate_plugin_zip.py out/SDH-Ludusavi.zip
```

- The Cargo release profile optimizes workspace code for speed, optimizes dependency crates for size, and retains `panic = "unwind"` for SDK error replies and cleanup.
- `scripts/package_plugin.py` defaults to `$CARGO_TARGET_DIR/x86_64-unknown-linux-musl/release/backend` (`--backend PATH` overrides it), rejects missing or dynamically linked backend binaries, packages `bin/ludusavi` (`0755`) and `licenses/ludusavi/`, and appends the git short hash (`+<sha>`) to local build versions.
- `scripts/validate_plugin_zip.py` enforces the single `SDH-Ludusavi/` archive root, required files (`README.md`, `LICENSE`, `NOTICE.md`, `main.py`, `bin/backend`, `bin/ludusavi`, `dist/index.js`, `theme/*`), and forbids development paths (`docs/`, `src/`, `backend/`, `tests/`, caches).

## Diagnostic Logging & Field Debugging

### Frontend & Backend Logging Contract

Frontend flows log via `src/utils/logging.ts`, writing to the browser console and forwarding entries to the backend diagnostic log buffer using:

```text
SDH-Ludusavi:[LABEL] [GAME_NAME]: message
```

Primary operation labels: `ui`, `ui_settings`, `refresh`, `Backup`, `Restore`, `launcher`, `logs`, `lifecycle`.

Log at controller and action boundaries (`requested`, `started`, `completed`, `skipped`, `superseded`, `failed`, `rolled back`) with sorted fields. Never log React renders, full settings objects, environment variables, raw save paths or `/home/...` paths, full checksums, high-frequency poll samples, or `JSON.stringify(operationResult)`. Use `summarizeLifecycleResult` and bounded counts/reasons instead. The backend keeps internal logger verbosity enabled while the user's `debug_logging` toggle controls the sink filter and latches optional post-release Syncthing diagnostic observation.

### Pulling & Analyzing Deck Logs

```bash
./run.sh uv run python scripts/pull_plugin_logs.py --host steamdeck
./run.sh uv run python scripts/analyze_plugin_logs.py /tmp/sdh_ludusavi/steamdeck/logs
./run.sh uv run python scripts/analyze_plugin_logs.py --strict --format json <path>...
```

Stable regression rule IDs checked by `scripts/analyze_plugin_logs.py`:

- `launch_gate.backend_match_after_untracked_start`
- `launch_gate.resume_before_resolution`
- `launch_gate.lease_expired`
- `launch_gate.scope_acquisition_failed` (historical)
- `launch_gate.scope_freeze_failed` (historical)
- `launch_gate.conflict_skipped` (historical)
- `syncthing.watch_ttl_expired`
- `diagnostics.error_or_traceback`
- `diagnostics.oversized_or_raw_payload`

The Rust backend emits `Launch gate acquired for root PID ...` and `Watchdog releasing launch gate for root PID ...: ...`, which the analyzer maps alongside historical process-tree/scope messages for cross-version comparability.

### On-Device Screenshots

```bash
./scripts/deck_screenshot.sh                 # writes out/deck-screenshot-<UTC stamp>.png
./scripts/deck_screenshot.sh /tmp/shot.png   # explicit destination path
```

The script drives `gamescopectl screenshot` over SSH (since `grim`/`spectacle` do not work under gamescope), polls for a stable file size before copying back, and cleans up the remote temporary file. Override `DECK_HOST` (default `steamdeck`), `DECK_UID` (default `1000`), or `DECK_SCREENSHOT_TIMEOUT` (default `15`). Run directly without `./run.sh`.

## Releases, Provenance & Artifact Signing

GitHub Actions is the sole publisher for public releases. Never upload mutable public ZIP aliases or manually publish releases unless explicitly instructed.

### Stable Releases

1. Update and align versions in `package.json` and `plugin.json`:
   ```bash
   ./run.sh uv run python scripts/set_release_version.py X.Y.Z
   ```
2. Author user-facing release notes at `docs/releases/vX.Y.Z.md`. The first line must be an H1 (`# vX.Y.Z — Short summary`), which becomes the GitHub release title; everything below becomes the body. Increment the `cacheBuster` query parameter on `README.md` images when tagging.
3. Run quality gates:
   ```bash
   ./run.sh bash scripts/quality_gates.sh check
   ```
4. Commit, tag, and push:
   ```bash
   git add package.json plugin.json assets/icon.png docs/releases/vX.Y.Z.md README.md
   git commit -m "chore(release): prepare vX.Y.Z"
   git tag vX.Y.Z
   git push origin main vX.Y.Z
   ```
5. `release.yml` validates, builds, resolves `docs/releases/vX.Y.Z.md` via `scripts/release_notes.py` (gracefully falling back to GitHub auto-notes if absent), and publishes versioned assets:
   - `SDH-Ludusavi-vX.Y.Z.zip`
   - `SDH-Ludusavi-vX.Y.Z.zip.sha256`
   - `SDH-Ludusavi-vX.Y.Z.manifest.json`
6. Run `./scripts/post_release_sync.sh` immediately after release to sync `main` into `dev` and bump `dev` to the next patch version.

### Development Prereleases

```bash
./scripts/request_dev_release.sh <base_version> [commit]
```

Triggers `dev-release.yml` to publish `vX.Y.Z-dev.SHORTSHA`. Both `request_dev_release.sh` and `dev-release.yml` enforce `scripts/version_guard.py check-base`, requiring `<base_version>` to be strictly ahead of the highest released stable tag.

### Artifact Signing Decision

- **Status:** Deferred (recorded 2026-06-12).
- **Current verification chain:** Manifest SHA-256 validation in `backend/src/updater.rs`, asset-name pinning, pre-install `revalidate()` SHA-256 verification, and hash handoff to Decky's installer. Manifest and ZIP share the GitHub account as a single trust root.
- **Why minisign/Ed25519 signing is deferred:** Keeping a signing key in GitHub Actions secrets collapses back to account-equals-trust-root; meaningful separation requires an offline signing key and a manual release signing step, plus selecting and maintaining a verifier crate.
- **Revisit trigger:** Revisit if distributing outside the Decky Store ecosystem at scale where offline release signing justifies the operational cost.

### Licensing & Provenance

Project-authored code is MIT-licensed. Retained portions from `GedasFX/decky-ludusavi` and the SteamDeckHomebrew Decky plugin template remain BSD-3-Clause; `main.py` is 0BSD; bundled Ludusavi, frontend libraries, icon sets, and SteamGridDB artwork keep their upstream terms. `SDH-GameSync` is credited for design inspiration for the game-launch pause and pre-launch save-check concept (no code is bundled). Keep `LICENSE` and `NOTICE.md` synchronized with dependency, asset, and packaging changes.

---

# Part 2: Architecture & Technical Reference

## State Persistence, Cache Invalidation & Single-Instance Lifecycle

### Persistence & Updater State

- Settings persist in `DECKY_PLUGIN_SETTINGS_DIR/settings.json`; runtime cache and durable history persist in `DECKY_PLUGIN_RUNTIME_DIR/cache.json`. Unknown keys are preserved across writes. Empty, corrupt, unreadable, or non-object state files fall back safely (`auto_sync_enabled: false`) with a warning.
- The backend never writes mutable state under `DECKY_PLUGIN_DIR` because Decky replaces that directory during updates.
- `backend/src/updater.rs` snapshots settings before calling the release client so concurrent settings edits, unmatched install handoffs, and expired cooldowns never block updater checks. Malformed manifests with missing or non-string source-version or generation-time fields are rejected in both discovery and revalidation. All cache mutations and startup reconciliation reload the latest persisted state under the shared persistence lock (`backend/src/persistence.rs`) and write atomically before publishing in-memory state.

### Single-Instance Enforcement (`backend/src/singleton.rs`)

At startup, the backend finds stale sibling processes matching the current UID, a strictly older `/proc/<pid>/stat` start time, and a byte-for-byte match of the full NUL-delimited `/proc/<pid>/cmdline` (never a prefix match, avoiding the Python shim or unrelated plugins). Up to eight stale siblings are terminated cleanly: 3 seconds after `SIGTERM`, then 1 second after `SIGKILL`, rechecking process identity before every signal to guard against PID reuse.

### Concurrency & Async RPC Dispatch

- Blocking file I/O and subprocess calls run on Tokio's blocking pool so RPC handling stays responsive.
- A single global operation lock serializes refresh, backup, restore, and version-probe execution.
- `get_ludusavi_command` returns `LudusaviLaunchCommand` when found, `None` when not found, and an `RpcStatus` (`{"status": "failed", "message": "..."}`) on error.

### Fast QAM Cache Validation & Removable-Drive Watcher

To keep Quick Access Menu opens under 1 ms across reboots, the backend validates cached game state using three markers:

1. **Composite Ludusavi config `mtime_ns`:** stats `config.yaml`, `cache.yaml`, and `manifest.yaml` in Ludusavi's config directory.
2. **Normalized Steam `installed_app_ids`:** frontend-supplied input is bounded, parsed, deduplicated, and sorted before comparison or persistence; malformed/oversized payloads are ignored.
3. **In-memory removable-drive `mount_generation` (`backend/src/mount_watcher.rs`):** monitors `/proc/self/mounts` (`POLLPRI`) for mount additions and removals matching `/run/media/<user>/<volume>` (comparing `(source, mount_point)` pairs). Matching changes bump `mount_generation` immediately (never persisted to `cache.json`); additions also advance `target_add`. Only a successful full scan—sampling `mount_generation` *before* invoking Ludusavi—advances `seen_mount_generation`. On a mount addition, a background worker debounces ~2 seconds to coalesce bursts and let Steam settle, runs one non-forced full scan (retrying every ~2 seconds on `OperationError::Locked`, stopping on non-contention errors while leaving cache stale), and emits the `tracking_changed` Decky event with the `RefreshResult` payload so open UI surfaces update without pressing **Refresh Games**. Unmounts invalidate cache without spawning a scan.

Game lists are ordered by Unicode casefolded title.

**External backup directory trade-off ($O(1)$ limitation):** Because fast QAM validation never scans the backup directory, external modifications from Syncthing, Dropbox, or manual file management do not change Ludusavi's config `mtime` markers. Displayed QAM status stays cached until a Ludusavi operation runs or the user presses **Refresh Games**; backup/restore/launch paths always inspect live Ludusavi state before acting.

## Ludusavi Runner, Flatpak Migration & Launcher Shortcut

### Discovery & Subprocess Environment

1. The backend first tries `<DECKY_PLUGIN_DIR>/bin/ludusavi` when it is a regular executable and `--config N --version` succeeds.
2. If the bundled binary is missing or fails, it logs a warning and falls back to Flatpak `com.github.mtkennerly.ludusavi`.
3. If neither succeeds, it returns: `Ludusavi is not available: the bundled copy could not run and the Ludusavi Flatpak was not found`.

Paths and invocations:

- `N`: `$XDG_CONFIG_HOME/ludusavi` (when `XDG_CONFIG_HOME` is set and absolute), otherwise `$HOME/.config/ludusavi`.
- `F`: `$HOME/.var/app/com.github.mtkennerly.ludusavi/config/ludusavi`.
- Commands: `[exe, "--config", N, ...args]` or `[flatpak, "run", "com.github.mtkennerly.ludusavi", "--config", N, ...args]`.
- Subprocesses receive Deck-compatible overrides (including `XDG_RUNTIME_DIR` when Decky omits it) and a cleared `LD_LIBRARY_PATH` without mutating the backend process environment.
- Version checks are cached in memory. On forced refresh, Flatpak reuses the cached client only if `flatpak info --show-location` resolves to the same canonical immutable OSTree deployment; otherwise the cache is discarded.

### Idempotent Flatpak Config Migration (`F -> N`)

On client creation for either runner, migration is non-fatal (errors log warnings) and skipped if `N` and `F` canonicalize to the same directory. It never overwrites or deletes files in `N`:

- If `N/config.yaml` is absent per `symlink_metadata` (dangling symlinks count as present) and `F/config.yaml` resolves to a regular file, create `N` and copy atomically via temp file + rename.
- Copy `F/manifest.yaml` and `F/cache.yaml` via temp files + rename only when neither exists in `N`, both exist in `F`, and the `/manifest/url` string from `<runner> --config F config show --api` matches `--config N config show --api`. Otherwise copy neither so Ludusavi fetches its own manifest.

### Visible `"Ludusavi"` Shortcut & Local Artwork

`src/ludusaviLauncher.ts` launches the Ludusavi GUI via a single visible non-Steam shortcut named `"Ludusavi"`:

1. Search Steam's app list for an existing shortcut named exactly `"Ludusavi"` and adopt it (updating the cached AppID in backend state) to prevent duplicates.
2. Otherwise validate the cached AppID from `get_ludusavi_launcher_shortcut_id` and rename it to `"Ludusavi"` if still present.
3. Otherwise create a new visible `"Ludusavi"` shortcut and persist its AppID via `set_ludusavi_launcher_shortcut_id`.

Before each `SteamClient.Apps.RunGame` call, the launcher updates executable, launch options, compatibility tool, and applies bundled PNG artwork (`assets/steamgrid/ludusavi/{grid_p,grid_l,hero,logo}.png`) via `SetCustomArtworkForApp` (`src/shortcutArtwork.ts`), with zero runtime network calls.

## Automatic Lifecycle, Launch Gate & Conflict Resolution

### Lifecycle RPC Split & Conflict Decision Rules

Automatic sync splits check and mutation RPCs so the UI can show `VERIFYING GAME SAVE` before acting:

- `check_game_start(game_name, app_id?)`
- `restore_game_on_start(game_name, app_id?, gate_pid?, gate_lease_id?)`
- `resolve_game_start_conflict(game_name, app_id?, resolution, gate_pid?, gate_lease_id?)`
- `check_game_exit(game_name, app_id?)`
- `backup_game_on_exit(game_name, app_id?)`
- Legacy compatibility wrappers: `handle_game_start(game_name, app_id?)`, `handle_game_exit(game_name, app_id?)`.

On game start, if game lookup misses while `seen_mount_generation != mount_generation`, the backend runs one full refresh before treating the game as `unmatched_game`. Start-side restore runs only when Ludusavi preview output proves backup data is newer than local saves outside the strict **120-second timestamp recency margin**. Ambiguous recency opens the **Conflict Detected** modal (`keep_local` vs `restore_backup`; dismissal yields `conflict_unresolved` without mutating saves). On game exit, the backend skips if auto-sync is disabled, unmatched, or locked; otherwise it backs up and refreshes cached game status.

### Launch-Gate Scope Freezing (`backend/src/launch_gate.rs`, `watchdog.rs`)

The launch gate requires unified cgroup v2 and a user systemd manager supporting `systemctl --user freeze` and `systemctl --user thaw`:

- **Pre-scope vs scoped pause:** Steam may emit the lifetime PID just before moving the process from `app.slice` into its app scope. The backend validates PID ownership and `/proc/<pid>/stat` start ticks. Only the exact contracted pre-scope membership patterns may use a stop-only `SIGSTOP` lease (confirming the thread group is stopped and the PID has no children, returning without retrying discovery while stopped). All malformed paths, path escapes, wrong owners, changed identities, or invalid units fail closed.
- **Authoritative scope derivation:** Once inside its scope, the backend derives `app-steam-app<appid>-<pid>.scope` directly from the PID's `/proc` cgroup membership under the current user's `app.slice`, records its directory device/inode identity, never accepts caller-provided unit names, and never freezes a parent slice. `systemctl` children default `XDG_RUNTIME_DIR` and `DBUS_SESSION_BUS_ADDRESS` when absent and clear `LD_LIBRARY_PATH` without mutating the backend environment.
- **Freeze verification & fail-closed unwind:** A scoped freeze succeeds only after `cgroup.freeze` reflects the requested state and `cgroup.events` reports `frozen=1`. The bootstrap stop is released only after verifying the same PID identity inside that scope and rechecking freezer state. Failures unwind the PID stop (if identity matches) and best-effort thaw partial scopes.
- **Lease pinning & watchdog ceilings:**
  - Renewable leases last **30 seconds** with an absolute **240-second** watchdog ceiling (the watchdog blocks until notified when idle, or waits for the earliest renewal/ceiling capped at 1 second).
  - Every start-side mutation—automatic restore and both conflict resolutions including `keep_local`—requires the exact backend-owned `(pid, lease_id)` pair. After acquiring the coordinator lock, the watchdog atomically revalidates and pins that lease before invoking Ludusavi; any missing, stale, expired, or mismatched gate returns `gate_lost` without mutating saves.
  - Explicit resume, lease expiry, ceiling expiry, and plugin shutdown request cancellation for the pinned command first and thaw only after cancellation returns and the worker confirms completion. If process-group termination/reaping cannot be confirmed, the gate remains frozen and release fails loudly rather than allowing concurrent save writes.
- **Timeout boundaries:**
  - Automatic lifecycle *checks* wait up to **30 seconds** for the coordinator lock; automatic *mutations* are fail-fast on contention and surface `operation_running` as a visible failure + failure toast (never a silent skip).
  - Real Ludusavi operations and previews: **180 seconds**.
  - Frontend stuck-strip cleanup ceiling: **210 seconds** (180 s + 30 s margin; late failures still emit a toast).
  - Backend launch-gate emergency ceiling: **240 seconds**.
  - Syncthing limits: **120 seconds** pre-game, **300 seconds** frontend no-evidence / **900 seconds** backend hard ceiling post-game.

## Syncthing Activity Watcher

Implemented in `backend/src/syncthing/` and driven by `src/controllers/syncthingMonitor.ts`:

- **Advisory & non-blocking:** Syncthing errors or slow transfers never block game launch or exit permanently; conflicts stop monitoring until a resolution is chosen.
- **Config & folder resolution:** Reads Syncthing's XML configuration (decoding predefined XML entities and numeric character references for API key and GUI address), preserves configured loopback API path prefixes on all REST calls, resolves the deepest configured folder containing Ludusavi's backup path, and removes watches automatically on TTL expiry even without a frontend stop call.
- **Peer connectivity gate & privacy:** `/rest/system/connections` is used *only* to intersect currently connected device IDs with the watched folder's configured remote devices (global and per-device byte counters are ignored because connections multiplex folders). Zero configured remote devices yields `folder_not_shared` (`LOCAL BACKUP SAVED - PATH NOT SHARED`); configured devices with none connected yields `no_connected_peers` (`LOCAL BACKUP SAVED - NO SYNCTHING PEERS ONLINE`, skipped silently pre-game). Device IDs and raw completion payloads are never logged or returned via RPC.
- **Scoped `/rest/events` cursor:** Syncthing scopes event `id` to the `events=` filter subscription (`globalID` is process-wide and must not be used). Cursor seeding and every `/rest/events` poll must pass the identical `EVENT_TYPES` filter.
- **Pre-game watch (incoming settlement):**
  - Never queries `/rest/db/completion` or lets remote peer lag extend the launch gate.
  - Uses folder-local `/rest/db/status` and watched-folder events (`DownloadProgress`, state, scan, item, index) with a **15-second** quiet window (`DEFAULT_ACTIVE_WINDOW_SECONDS`).
  - The frontend's `!sample.settled` display guard is load-bearing so a delete-only tail does not masquerade as downloading and stall launch.
  - When incoming activity is observed during launch, the flow is **observe → 3 distinct settled samples → re-publish `VERIFYING GAME SAVE` → re-run `check_game_start` → decide → resume**. An interrupted active transfer fails closed with `UNABLE TO SYNC`.
- **Post-game watch (outbound content completion):**
  - Fetches a `/rest/db/completion` baseline for each currently connected relevant peer and reduces watched-folder, relevant-device `FolderCompletion` events.
  - A peer is content-incomplete only when `needBytes > 0 || needItems > 0`. `needDeletes` and the completion percentage (which Syncthing drops for pending deletes) are kept strictly as count-only transition diagnostics and never gate completion.
  - After a watched-folder local-index mutation, freshness requires event ordering and monotonic observation time (`observed >= mutation`), never comparing remote `FolderCompletion.sequence` with local sequence numbers. A **2.5-second** observation hold prevents an index mutation and rapid completion in one event batch from vanishing between 500 ms frontend polls.
  - Post-game `settled` uses `POST_GAME_SETTLE_QUIET_WINDOW_SECONDS = 3.0` (local recency flags and pruning retain 15 seconds) and confirms once **at least one** connected relevant peer is fresh and content-complete for **3 consecutive backend observations**. `RemoteDownloadProgress` is supplemental upload evidence only.
  - **Stop ownership:** Backend completion latches `settled` without stopping the watch so `timestamp_unix` keeps advancing; the frontend publishes `SYNCTHING COMPLETE` only after observing **3 distinct settled timestamps** after post-game handoff, then calls `stopWatch`. Stopping early in the backend would freeze `latest_sample` timestamps and prevent frontend quorum. If `debug_logging` was latched at watch start, a released watch may continue backend-only diagnostic observation until connected peers drain pending deletes or hit the hard ceiling without changing visible status.
  - **Incomplete boundaries:** **90 seconds** without a decrease in aggregate content need (stall), **300 seconds** frontend no-evidence ceiling awaiting fresh confirmation, or **900 seconds** backend hard ceiling publish amber `LOCAL BACKUP SAVED - SYNCTHING UPLOAD INCOMPLETE` (reserving `syncthing_unavailable` for API/init errors).

## Frontend Architecture, Status Surfaces & CSS Loader Theme

### Runtime Isolation, State Ownership & Multi-Window CEF

- **Steam runtime boundary:** All direct `(window as any).SteamClient` access is forbidden outside `src/utils/steamRuntime.ts`.
- **Controller / Source / Surface split:** Controllers (`gameLifecycleController.tsx`, `pluginUpdateController.tsx`, `syncthingMonitor.ts`) own state machines and RPC orchestration; Sources (`steamLifecycleSource.ts`) adapt Steam/Decky notifications; Surfaces (`autoSyncStatusSurface.tsx`, `autoSyncStatusRenderer.tsx`, `autoSyncStatusBrowserView.ts`, `gameDetailsStatus.tsx`) stay thin rendering/DOM adapters.
- **Selected-game lifetimes:** `selectedGame` is ephemeral QAM view state (updated by Steam context, refresh resolution, or dropdown choice); `settings.selected_game` is the persisted fallback written only by `onGameChange`. `applySettings` never overwrites `selectedGame` (hydration seeds it only while empty). An explicit dropdown pick suppresses exactly one subsequent Steam-context auto-selection while QAM stays open, then resets on close/reopen.
- **Multi-window CEF styling:** QAM runs in an isolated `document` from the background plugin context, so stylesheets appended to `document.head` during `definePlugin` never reach QAM. Render QAM styles declaratively inside React JSX (`QamStyles.tsx`), use case-insensitive class substrings (`[class*="dropdown" i]`) to survive randomized Steam class suffixes, and propagate `min-width: 0 !important; max-width: 100% !important` through flex parents to prevent long titles from breaking truncation.

### Dual Status Surfaces

1. **BrowserView overlay strip (`autoSyncStatusBrowserView.ts`, `autoSyncStatusRenderer.tsx`):**
   - Plugin registers with `alwaysRender: true`; strip renders a local `data:text/html` document inside a normalized BrowserView wrapper (checking root, `m_browserView`, `browserView`, `BrowserView`, and nested `m_browserView.m_browserView`) without React portals, focus targets, or private `SetOverlayState`/`SetComposition` APIs.
   - Viewport-ratio bounds: **4.75%** height, **2.625%** bottom menu offset (on 1280×800 OLED: 38 px strip at `y=741` above the 21 px bottom bar).
   - Color tokens: Steam Blue (`#66c0f4`) for checking/transfer/success, amber (`#f59e0b`) for `unknown`, `conflict`, `conflict_unresolved`, and non-error Syncthing warnings (`syncthing_upload_incomplete`, `syncthing_folder_not_found`, `syncthing_no_peers`), red (`#ef4444`) for `error`. Terminal outcomes auto-hide after **2 seconds**; running states clear at the **210-second** stuck-bar ceiling.
   - Post-game fallback documents match the native row's 16 px static glyphs, 12 px bold Motiva Sans, 22 px line height, 0.5 px tracking, 1.5 s busy pulse, and 2 px side dividers (omitted for problem states). Because a separate BrowserView does not inherit main-window fonts, it fetches and caches `https://steamloopback.host/custom_fonts/clientui.uifont?MotivaSans-Bold` once per view API instance (falling back gracefully if unavailable without retrying in a loop).
2. **Native `/library/app/:appid` details-page status row (`gameDetailsStatus.tsx`, `gameDetailsStatusModel.ts`):**
   - Appears only after matching native app details load and both Steam Cloud enable flags are **not** simultaneously enabled (display-only rule; never mutates Steam Cloud data or sync eligibility).
   - Route patch clones Decky's dispatcher preserving key/ref and forwards all native props and peer-patched `renderFunc` calls with original receiver/arguments so peer plugins (such as HLTB and PlayTime) continue patching the real Provider child. A same-contract reload handoff preserves mounted pages without forcing route redraws.
   - A separate tokenized route-lifecycle component claims mounted `/library/app/:appid` pages independently of row geometry. Post-game presentation requires a same-app page claim (Home and other games stay quiet).
   - Reuses Steam's native Cloud-status CSS module classes and static 16 px `currentColor` SVG glyphs (36-unit coordinate canvas; no inline fonts/sizes/dividers).
   - **Same-page fallback ownership:** A visible, unclipped, un-truncated row suppresses duplicate BrowserView pixels. Transparent unpainted wrappers hit by `elementsFromPoint` do not forfeit ownership; any painted/bordered/shadowed/text occlusion, clipping, truncation, or hidden visibility yields to the same-page fallback strip. Hit-testing pauses during Steam's `pointer-events: none` page-exit fade and page-enter opacity transitions to prevent fallback flash.
   - **Steam Cloud vocabulary alignment:** Compact row labels mirror Steam's English Cloud UI strings while keeping precise local-result vs remote-observation wording in accessible descriptions:

| State | Compact Row Label | Steam Cloud Equivalent |
| --- | --- | --- |
| In-progress check / local / remote | `Checking...`, `Backing up...`, `Restoring...`, `Uploading...`, `Downloading...` | `Checking...`, `Uploading...`, `Downloading...` |
| Backup present / current / settled | `Up to date` | `Up to date` |
| Tracked, no backup yet | `Out of sync` | `Out of sync` |
| Ambiguous recency | `File conflict` | `File conflict` |
| Auto-sync disabled globally or per game | `Disabled` | `Disabled` |
| Unrecognized by Ludusavi | `Not tracked` | *(plugin-specific)* |
| Failure / unsafe state | `Unable to sync` | `Unable to sync` |
| Insufficient state | `Unknown` | `Unknown` |

### Managed CSS Loader Theme (`backend/src/status_theme.rs`, `src/runtime/cssLoaderThemeRefresh.ts`)

- Backend startup deploys managed files (`theme/theme.json`, `layout.css`, `clean.css`, `custom.css`) into `DECKY_HOME/themes/SDH-Ludusavi Status` with an ownership marker, enabling `Default` on first install and preserving CSS Loader user config on updates.
- `layout.css` reserves a 30 px empty-slot spacer before Activity on pages without a status bar and extends Clean Gameview's hero artwork minimum (`calc(var(--CGV-image-height, 0px) + 30px)`) in pure CSS without moving Play controls or writing Clean Gameview CSS variables.
- When managed files change on startup, the frontend reloads CSS Loader via `loader/call_plugin_method` (`reset`, required by the Rust CSS Loader fork). Only on the exact Decky `api_version 1 or newer is required...` rejection (stock DeckThemes CSS Loader declares `api_version: 0`) does it retry once with `loader/call_legacy_plugin_method`.
- Because Decky runs `_uninstall` for both updates and removals, the hook backs up `config_USER.json`, `config_ROOT.json`, and `PRIORITY` to `DECKY_PLUGIN_RUNTIME_DIR` before deleting owned theme files (leaving unowned, symlinked, or user-modified directories untouched) and restores them on the next install.

## State, Durable History & Status Schema Reference

### Durable Per-Game History (`cache.json` → `game_history`)

Keyed by canonical Ludusavi game name (never Steam AppID), preserved across refreshes (never pruned when games disappear temporarily), and returned in every `RefreshResult.history` path (cache hit, forced refresh, dependency error):

- **Summary fields (`GameOperationHistory`):** `last_backup`, `last_restore`, `last_skip`, `last_failure`, `last_operation` (each `GameOperationHistoryEntry | null`).
- **Entry fields (`GameOperationHistoryEntry`):** `operation` (`backup | restore | start | exit`), `trigger` (`manual_backup | manual_restore | auto_start | auto_exit`), `status` (`backed_up | restored | skipped | failed`), `reason` (`string | null`), `message` (`string | null`), `timestamp` (`YYYY-MM-DD HH:MM:SS`).
- **Recording rules:** Records only matched-game backup/restore successes, matched-game skips (`no_backup`, auto-start/exit skips), and game-scoped failures. Global auto-sync-disabled gates, lock skips before matching, unmatched events, and refresh/launcher/log operations are not recorded.
- **UI semantics:** QAM displays `selectedHistory` (`last_operation`) under **Last Operation**. The Game Mode details row uses only `last_operation` as its retained local result after reload (so an older `last_failure` cannot revive over a newer success; `skipped/local_current` maps to `Up to date`), and resets frontend-only Syncthing observations to remote-unverified on reload.

### Status & Result Enumerations

| Category | Values |
| --- | --- |
| `GameStatus.status` | `has_backup`, `needs_first_backup`, `configured`, `error` |
| `OperationResult.status` | `backed_up`, `restored`, `skipped`, `failed` |
| Skip `reason` values | `auto_sync_disabled`, `operation_running` (surfaced as visible autosync failure), `unmatched_game`, `no_backup`, `local_current`, `ambiguous_recency`, `conflict_unresolved`, `gate_lost` |
| `OperationStatus` fields | `is_running`, `name` (`refresh \| backup \| restore \| versions`), `game_name`, `last_result` (`ok \| failed \| null`), `last_error` |
| `AutoSyncStatusKind` | `checking`, `backing_up`, `restoring`, `conflict`, `conflict_unresolved`, `game_sync_disabled`, `has_backup`, `unknown`, `error`, `syncthing_pending_upload`, `syncthing_downloading`, `syncthing_uploading`, `syncthing_complete`, `syncthing_upload_incomplete`, `syncthing_unavailable`, `syncthing_folder_not_found`, `syncthing_no_peers` |
