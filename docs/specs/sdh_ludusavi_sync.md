# SDH-ludusavi Sync Spec

## Identity

The plugin name is `SDH-ludusavi`. The backend is Rust, and the JavaScript
package name is `sdh-ludusavi`.

## Ludusavi Integration

The backend first discovers `<DECKY_PLUGIN_DIR>/bin/ludusavi` if it is a regular
executable file and `[exe, "--config", N, "--version"]` succeeds. If the bundled
file exists but fails, log a warning and try the existing Flatpak discovery.
If neither works, report: `Ludusavi is not available: the bundled copy could not run and the Ludusavi Flatpak was not found`.

`N` is `$XDG_CONFIG_HOME/ludusavi` if `XDG_CONFIG_HOME` is set and absolute,
otherwise `$HOME/.config/ludusavi`. `F` is
`$HOME/.var/app/com.github.mtkennerly.ludusavi/config/ludusavi`. Normal
invocations are `[exe, "--config", N, ...args]` for the bundled binary or
`[flatpak, "run", "com.github.mtkennerly.ludusavi", "--config", N, ...args]`
for Flatpak. The backend supplies a suitable `XDG_RUNTIME_DIR` when Decky
omits one and clears `LD_LIBRARY_PATH` for Ludusavi subprocesses without
mutating the plugin process environment.

On client creation for either runner, migrate idempotently from F to N; errors
are non-fatal and logged as warnings. Skip migration entirely if N and F
canonicalize to the same directory. Never overwrite or delete anything in N.
If N's `config.yaml` does not exist according to `symlink_metadata` (a dangling
symlink counts as existing), and F's `config.yaml` is a file following symlinks,
create N if necessary and copy the bytes atomically using a temporary file in N
and rename.

Copy F's `manifest.yaml` and `cache.yaml` using temporary files in N and rename
only if neither exists in N, both exist in F, and `/manifest/url` is present as
an equal string in the results of `<runner> --config F config show --api` and
`<runner> --config N config show --api`. Otherwise copy neither; Ludusavi
downloads its own list.

Ludusavi game names are canonical game IDs. Steam app IDs are optional metadata.

## Settings

`auto_sync_enabled` controls automatic sync only. Manual backup and restore remain
available when automatic sync is disabled, subject to game status and the global
operation lock.

Settings are stored in `DECKY_PLUGIN_SETTINGS_DIR/settings.json`; cached runtime
state is stored separately in `DECKY_PLUGIN_RUNTIME_DIR/cache.json`. Unknown keys
are preserved across updates.

The persisted state includes settings, cached game metadata, normalized Steam app
membership metadata, and a backend-owned Ludusavi config modification marker. The cache
is valid for fast QAM open only when the Steam app marker, the Ludusavi config marker,
and the in-memory removable-drive mount generation still match the current runtime state.
The Ludusavi marker is based on the active config file's `st_mtime_ns` value.
Game lists returned after refresh or from cache are ordered by Unicode casefolded title.

The backend monitors `/proc/self/mounts` (`POLLPRI`) for mount entries whose mount point
matches `/run/media/<user>/<volume>` (exactly two non-empty path segments under
`/run/media/`, comparing `(source, mount_point)` pairs so device replacements and stacked
mounts count as additions). Matching additions and removals increment an in-memory
`mount_generation` counter (initialized to match the loaded registry at startup and never
persisted to `cache.json`); additions also advance `target_add`. Only a successful full
scan—sampling `mount_generation` *before* invoking Ludusavi—may advance the registry's
`seen_mount_generation`. Targeted refreshes after backups/restores and failed scans never
advance `seen_mount_generation`, so a pending or mid-scan mount event leaves the cache
stale until a full scan succeeds.

On a matching mount addition, a backend refresh worker waits ~2 seconds to coalesce bursts
and allow Steam library registration, then runs one non-forced full scan (preserving stored
`installed_app_ids`) if `seen_mount_generation` is still behind `target_add`. On lock
contention (`OperationError::Locked`), the worker retries after ~2 seconds until the
generation is covered or shutdown begins; on non-contention failures, it logs once and
stops retrying until a newer mount addition arrives while leaving the cache stale. On
success, the backend emits the `tracking_changed` Decky event with the `RefreshResult`
object as its single argument, which the frontend validates and applies directly to the
store (reconciling `selectedGame` silently without calling `refresh_games`). Removals bump
`mount_generation` without waking the worker.

`installed_app_ids` is treated as frontend-provided input. The backend must bound,
parse, deduplicate, and sort it before comparison or persistence. Malformed or oversized
values are ignored and are never saved raw to state.

External backup status changes are not cache invalidators. Backup and restore operation
paths must validate current Ludusavi state before acting; stale backup-status display
can be corrected by refresh.

Empty, corrupt, unreadable, or non-object state files are ignored with a warning and
default to `auto_sync_enabled: false`.

## Game Status

Each game has one of these statuses:

- `configured`: Ludusavi recognizes the game.
- `has_backup`: Ludusavi recognizes at least one backup for the game.
- `needs_first_backup`: Ludusavi recognizes the game but no backup exists.
- `error`: the latest Ludusavi operation reported an error for the game.

## Operation Lock

The backend uses a single global operation lock. Only one refresh, backup, restore,
or version probe can run at a time.

## Automatic Sync

On game start, the backend skips when automatic sync is disabled, the game is
unmatched, no backup exists, an operation is running, or recency cannot be determined
conservatively. If a game lookup misses while `seen_mount_generation` differs from the
current removable-drive `mount_generation`, the backend performs one full refresh before
treating the game as unmatched. It restores only when Ludusavi output clearly reports
backup data newer than local saves.

On game exit, the backend skips when automatic sync is disabled, the game is unmatched,
or an operation is running (including the narrow window where a background removable-drive
scan acquires the operation lock between `check_game_exit` and `backup_game_on_exit`).
Otherwise it backs up the matched game and refreshes the cached status.

### Syncthing Activity Monitoring

To track synchronization of backup data to other devices, the plugin monitors Syncthing activity in the background.

- **Non-blocking Behavior**: Monitoring is advisory and display-only. Syncthing connection/API issues or slow sync will never block game launch or game exit.
- **Credentials**: The API key and GUI address read from Syncthing's XML configuration
  resolve numeric character references and predefined XML entities before use.
- **Path Resolution**: The watched folder is resolved dynamically by matching Syncthing configured folders against Ludusavi's backup path.
- **Conflict Handling**: The monitor is stopped when a conflict is detected and is restarted only after a resolution operation is chosen, preventing the conflict screen from being overridden by temporary Syncthing statuses.
- **Peer Connectivity Gate**: Peer connectivity, not internet connectivity, controls monitoring. Before a watch starts, the backend intersects the matched folder's configured remote devices with the currently connected devices from `/rest/system/connections`. A folder with no configured remote devices is classified `folder_not_shared` (rendered as `LOCAL BACKUP SAVED - PATH NOT SHARED`); configured devices with none connected is classified `no_connected_peers`. Connected devices that do not share the matched folder do not count.
- **No Peers Online**: After a successful backup with no relevant peers connected, the frontend immediately publishes the terminal `LOCAL BACKUP SAVED - NO SYNCTHING PEERS ONLINE` warning (amber, auto-hidden by the result-status timeout) instead of waiting through the detection grace period. The local backup remains successful and no failure toast is emitted. Pre-game monitoring is skipped silently. If every relevant peer disconnects while a watch is active, the watcher stops with the same terminal `no_connected_peers` result. Device IDs are never logged or returned through RPC.
- **Event Cursor Subscription**: Syncthing scopes an event `id` to the subscription
  selected by the `events=` filter, and `since` is matched against that scoped
  `id`. `globalID` is process-wide and must not be used as the cursor. Every
  `/rest/events` call in the watcher, including cursor seeding, uses the same
  `EVENT_TYPES` filter so its cursor and event reads address one subscription.
- **Post-game Peer Completion**: For a post-game watch only, the backend reads `/rest/db/completion` once for each currently connected relevant peer, then accepts `FolderCompletion` events only when both the watched folder and a configured remote device match. A peer is content-incomplete only when it reports positive `needBytes` or `needItems`. `needDeletes` and the completion percentage remain transition diagnostics, but never gate completion: Syncthing reduces its percentage for pending deletes, as shown by the 2026-08-09 capture at `completion=95`, `needBytes=0`, `needItems=0`, and `needDeletes=12`. After a watched-folder local-index mutation, a content-complete peer is fresh only when its observation follows that mutation; freshness is based on event ordering and monotonic observation time, not `FolderCompletion.sequence`, which describes the remote device database and is not comparable to the Deck's local sequence. The post-game watch confirms completion when at least one connected relevant peer is fresh and content-complete for three consecutive backend observations (roughly a four-to-six second settling window). Other connected peers may remain content-incomplete; their counts and aggregate need remain diagnostics rather than completion gates.
- **Post-game Quiet Window**: Only the post-game `settled` decision uses `POST_GAME_SETTLE_QUIET_WINDOW_SECONDS = 3.0`. Seven captured post-backup local-activity bursts spread 0.051 to 0.111 seconds, so three seconds leaves roughly 30x margin; values below about 6.5 seconds are equivalent in this workload because first-peer confirmation binds first. Pre-game settlement deliberately keeps its fifteen-second launch-safety window. The reported `local_change_recent`, `local_index_recent`, `sequence_change_recent`, and `scan_progress_recent` fields, along with local and remote activity pruning, also retain their fifteen-second `DEFAULT_ACTIVE_WINDOW_SECONDS` semantics.
- **Outbound Status and Privacy**: A post-game watch keeps `SYNCTHING UPLOADING` active until its first fresh content-complete peer reaches the three-observation confirmation window. A 2.5-second observation hold prevents a local-index mutation and final completion in the same event batch from vanishing between frontend polls. `RemoteDownloadProgress` remains supplemental rather than authoritative: peer completion is need-based, survives gaps between transient block requests, and records `needDeletes` even when no content is pending. COMPLETE therefore requires local settlement plus one confirmed connected peer; it does not assert that every connected peer has finished, and it does not cover disconnected or offline configured peers. Transition diagnostics continue to include counts and aggregate content need totals, plus pending-delete counts and totals, so they record the lagging peers at completion. Diagnostic observation after completion is selected from the persisted `debug_logging` setting captured when the watch starts, not logger levels: service logging pins `sdh_ludusavi` loggers to `DEBUG` while the user toggle changes only the `decky.logger` sink filter. When selected and released by the frontend, the watcher keeps publishing the identical completion sample while any connected relevant peer has pending deletes, then terminates cleanly when those deletes drain or the `POST_GAME_WATCH_HARD_CEILING_SECONDS` boundary is reached. `incomplete_peers` cannot be that exit test: it is zero by construction after the release that content completion caused, so testing it alone would stop the diagnostic branch on its first evaluation. Extended observation never changes the published status. `/rest/system/connections` remains an availability boundary only: its global and per-device byte counters never determine activity or direction.
- **Post-game Completion Stop Ownership**: Peer completion only latches the backend's
  settled state; it never stops an owned post-game watch. The backend keeps publishing
  settled samples with advancing `timestamp_unix` values so the frontend can observe
  three settled samples with distinct timestamps, publish `SYNCTHING COMPLETE`, and then
  call `stopWatch`. That manager release normally stops the watch. If debug logging was
  latched at first-peer confirmation, the backend may continue diagnostic observation
  only after that release, while connected relevant peers still have pending deletes;
  it self-terminates cleanly when those deletes drain or at the post-game hard ceiling.
  `incomplete_peers` is already zero at this released diagnostic boundary and therefore
  cannot safely decide the exit. A stopped watcher freezes `latest_sample`; while it is
  still registered, `poll_watch()` returns that frozen sample and therefore repeats its
  timestamp. A backend-side stop before the frontend's quorum would silently prevent
  completion and incorrectly let the frontend's no-evidence ceiling publish the
  incomplete outcome.
- **Post-game Boundaries and Terminal Outcome**: The backend treats 90 seconds
  without a decrease in aggregate content need as stalled. Its 900-second hard ceiling
  remains a backstop, and the frontend also has a 300-second post-game no-evidence
  ceiling for a watch awaiting fresh peer confirmation, where no content need exists to
  measure. The stall window and both ceilings remain unchanged, and the content-only
  gate was confirmed on device on 2026-08-11 (`v0.4.4-dev.g856f4cc`, three peers):
  its three peers reported content-complete at +15.3 seconds, +19.5 seconds, and
  +36.3 seconds; the previous all-peers result published at +39.4 seconds. First-peer
  confirmation therefore moves the expected boundary to roughly +15.3 seconds plus the
  four-to-six second settling window, while the third peer may still be behind. The old
  strip was visible for about 44 seconds (from `backing_up` through the terminal
  two-second hide); the expected first-peer strip is roughly 25 seconds. That capture
  approached none of these boundaries, so their suitability for the content-only
  workload remains deferred for a run that actually reaches one.
  If monitoring ends with upload work incomplete, it publishes
  `syncthing_upload_incomplete` as the amber
  `LOCAL BACKUP SAVED - SYNCTHING UPLOAD INCOMPLETE` outcome, not
  `syncthing_unavailable`; the latter remains reserved for API and initialization
  failures.
- **Pre-game Boundary**: Pre-game watches do not call the completion endpoint and do not use remote peer lag to extend the launch gate. Their existing folder-local incoming, scan, need, index, and `RemoteDownloadProgress` evidence remains the sole settlement input.
- **Pre-game Settle and Display Contract**: The frontend decides the strip's displayed
  status and the settle count independently. A delete-only tail has no content pending,
  so it displays nothing and, after three consecutive content-complete samples, publishes
  `COMPLETE`. Missing or transferring content instead resets the count and keeps the
  launch gate closed. The `!sample.settled` display-branch guard is load-bearing for that
  gate as well as for the strip: removing it would again treat a settled delete tail as
  downloading and restore the long launch hold. The reducer tests cover that boundary.
  Post-game behavior is unchanged because the reset remains phase-guarded.

## Manual Sync

`force_backup(game_name)` and `force_restore(game_name)` operate on the selected game.
They are not blocked by `auto_sync_enabled`, but they are blocked by invalid game
state and by the global operation lock.

## UI

The Decky panel includes an Automatic Sync toggle, a Ludusavi game selector, refresh,
force backup, force restore, progress state, plugin/Ludusavi/Decky versions, dependency
states, notification preferences, and a recent log panel. Notification preferences live
above the Ludusavi launcher panel and can suppress all plugin toasts or supported toast
categories. Autosync progress and successful autosync results are shown in a compact
bottom status strip; autosync failures still emit Decky toasts.

## Runtime Privilege

`plugin.json` does not request Decky's `_root` flag. The backend runs as the Decky
user so either Ludusavi runner can access that user's configuration and backup
metadata, and the fallback can access the user's Flatpak runtime state.
