use std::{
    collections::{BTreeSet, VecDeque},
    io,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, LazyLock, Mutex,
        atomic::{AtomicBool, AtomicI64, Ordering},
    },
    time::{Duration, Instant},
};

use decky_plugin::Env;
use serde_json::{Map, Value, json};
use time::{OffsetDateTime, format_description, format_description::well_known::Rfc3339};
use tokio::sync::Notify;

use crate::{
    history::valid_history_entry,
    lifecycle::{TimestampDirection, timestamp_direction},
    mount_watcher::MountWatcher,
    operations::{LudusaviOperations, LudusaviPaths, OperationError},
    persistence::{
        StateLock, ensure_private_directory, existing_mode, read_object, write_json_atomic,
    },
    syncthing::SyncthingWatchManager,
    updater::PluginUpdater,
    watchdog::ProcessWatchdog,
};

const LOG_LIMIT: usize = 100;
const DRAIN_BUDGET: Duration = Duration::from_secs(4);
const DEFAULT_NOTIFICATIONS: [&str; 7] = [
    "enabled",
    "auto_sync_progress",
    "auto_sync_results",
    "manual_operations",
    "refresh_status",
    "failures_errors",
    "update_available",
];

pub struct BackendService {
    decky_home: PathBuf,
    settings_path: PathBuf,
    cache_path: PathBuf,
    state_lock: Arc<StateLock>,
    settings: Mutex<Map<String, Value>>,
    shortcut_id: AtomicI64,
    operations: Arc<LudusaviOperations>,
    updater: PluginUpdater,
    syncthing: Arc<SyncthingWatchManager>,
    mount_refresh: Arc<MountRefreshCoordinator>,
    watchdog: ProcessWatchdog,
    debug_logging: AtomicBool,
    logs: Mutex<VecDeque<Value>>,
    calls: Arc<CallTracker>,
    theme_state: Mutex<ThemeState>,
    theme_ready: Condvar,
}

#[derive(Default)]
struct ThemeState {
    ready: bool,
    refresh_needed: bool,
}

impl BackendService {
    pub fn new(env: &Env) -> io::Result<Self> {
        let settings_dir = required_path(&env.plugin_settings_dir, "DECKY_PLUGIN_SETTINGS_DIR")?;
        let runtime_dir = required_path(&env.plugin_runtime_dir, "DECKY_PLUGIN_RUNTIME_DIR")?;
        ensure_private_directory(&settings_dir)?;
        ensure_private_directory(&runtime_dir)?;

        let settings_path = settings_dir.join("settings.json");
        let cache_path = runtime_dir.join("cache.json");
        let state_lock = Arc::new(StateLock::new(&cache_path)?);
        let loaded = state_lock.with_lock(|| {
            let settings = read_object(&settings_path)
                .unwrap_or_else(|error| {
                    log::warn!(
                        "Could not read settings at {}: {error}",
                        settings_path.display()
                    );
                    None
                })
                .unwrap_or_default();
            let cache = read_object(&cache_path)
                .unwrap_or_else(|error| {
                    log::warn!("Could not read cache at {}: {error}", cache_path.display());
                    None
                })
                .unwrap_or_default();
            Ok((settings, cache))
        });
        let (settings, cache) = match loaded {
            Ok(state) => state,
            Err(error) => {
                log::warn!("Failed to acquire state lock during startup: {error}");
                (Map::new(), Map::new())
            }
        };
        let debug_logging = setting_bool(&settings, "debug_logging", true);
        let history = normalize_history(cache.get("game_history"));
        let operations = Arc::new(LudusaviOperations::new(
            cache_path.clone(),
            Arc::clone(&state_lock),
            &cache,
            history,
            LudusaviPaths::new(
                &env.plugin_dir,
                &env.home,
                std::env::var_os("XDG_CONFIG_HOME").as_deref(),
            ),
        ));
        let updater = PluginUpdater::new(
            Arc::clone(&state_lock),
            cache_path.clone(),
            &cache,
            env.plugin_version.clone(),
        )
        .map_err(io::Error::other)?;
        let shortcut_id = cache
            .get("ludusaviLauncherShortcutAppId")
            .and_then(python_integer)
            .unwrap_or(-1);

        let debug_logging = apply_debug_logging(debug_logging);

        let service = Self {
            decky_home: env.decky_home.clone(),
            settings_path,
            cache_path,
            state_lock,
            settings: Mutex::new(settings),
            shortcut_id: AtomicI64::new(shortcut_id),
            operations,
            updater,
            syncthing: Arc::new(SyncthingWatchManager::default()),
            mount_refresh: Arc::new(MountRefreshCoordinator::default()),
            watchdog: ProcessWatchdog::default(),
            debug_logging: AtomicBool::new(debug_logging),
            logs: Mutex::new(VecDeque::with_capacity(LOG_LIMIT)),
            calls: Arc::new(CallTracker::default()),
            theme_state: Mutex::new(ThemeState::default()),
            theme_ready: Condvar::new(),
        };
        service.log(
            "info",
            "SDH-ludusavi service initialized",
            Some("init"),
            None,
        );
        Ok(service)
    }

    pub fn startup(
        self: &Arc<Self>,
        env: &Env,
        emit_tracking_changed: Arc<dyn Fn(Value) + Send + Sync>,
    ) {
        let result = crate::status_theme::install_status_theme(
            &env.plugin_dir.join("theme"),
            &env.decky_home,
            &env.plugin_runtime_dir,
        );
        let refresh_needed = match result {
            Ok(changed) => changed,
            Err(error) => {
                self.log(
                    "warning",
                    &format!("CSS Loader theme could not be installed: {error}"),
                    None,
                    None,
                );
                false
            }
        };
        let mut state = lock(&self.theme_state);
        state.refresh_needed = refresh_needed;
        state.ready = true;
        self.theme_ready.notify_all();
        drop(state);
        if let Err(error) = self.updater.reconcile_pending_install(&env.plugin_version) {
            self.log(
                "warning",
                &format!("Could not reconcile pending plugin update: {error}"),
                None,
                None,
            );
        }
        let weak = Arc::downgrade(self);
        self.mount_refresh.start(
            Path::new("/proc/self/mounts"),
            Arc::clone(&self.operations),
            Duration::from_secs(2),
            Duration::from_secs(2),
            emit_tracking_changed,
            Arc::new(move |level, message| {
                if let Some(service) = weak.upgrade() {
                    service.log(level, message, Some("refresh"), None);
                }
            }),
        );
    }

    fn consume_theme_refresh_needed(&self) -> bool {
        let mut state = lock(&self.theme_state);
        while !state.ready {
            state = self
                .theme_ready
                .wait(state)
                .unwrap_or_else(|error| error.into_inner());
        }
        std::mem::take(&mut state.refresh_needed)
    }

    pub async fn dispatch(self: &Arc<Self>, method: &'static str, args: Vec<Value>) -> Value {
        let Some(call) = self.calls.enter() else {
            return unloading_reply(method);
        };
        let service = Arc::clone(self);
        let game_name = args.first().and_then(Value::as_str).map(str::to_owned);
        let reply = match tokio::task::spawn_blocking(move || {
            let _call = call;
            service.invoke(method, &args)
        })
        .await
        {
            Ok(Ok(result)) => result,
            Ok(Err(message)) => failed_dispatch_reply(method, message),
            Err(error) => failed_dispatch_reply(method, format!("{method} failed: {error}")),
        };
        // The UI shortens these messages, so View Logs must keep the full text.
        if matches!(
            method,
            "force_backup"
                | "force_restore"
                | "restore_backup_version"
                | "backup_game_on_exit"
                | "restore_game_on_start"
        ) && reply["status"] == "failed"
            && let Some(message) = reply["message"].as_str()
        {
            self.log("error", message, Some(method), game_name.as_deref());
        }
        reply
    }

    pub async fn shutdown(&self) -> bool {
        self.shutdown_until(Instant::now() + DRAIN_BUDGET).await
    }

    async fn shutdown_until(&self, deadline: Instant) -> bool {
        self.calls.stop_admission();
        self.mount_refresh.signal_stop();
        self.operations.cancel_processes();
        let tokio_deadline = tokio::time::Instant::from_std(deadline);
        let calls_stopped = self.calls.wait_for_drain_until(tokio_deadline).await;
        let mount_refresh = Arc::clone(&self.mount_refresh);
        let mount_stopped = matches!(
            tokio::time::timeout_at(
                tokio_deadline,
                tokio::task::spawn_blocking(move || mount_refresh.join_until(deadline))
            )
            .await,
            Ok(Ok(true))
        );
        if !mount_stopped {
            self.log(
                "warning",
                "Removable-drive refresh did not stop before the unload deadline",
                None,
                None,
            );
        }
        let processes_exited = calls_stopped && mount_stopped && self.operations.processes_exited();
        let watchdog_stopped = if calls_stopped && mount_stopped && processes_exited {
            let watchdog = self.watchdog.clone();
            matches!(
                tokio::time::timeout_at(
                    tokio_deadline,
                    tokio::task::spawn_blocking(move || watchdog.stop_until(deadline))
                )
                .await,
                Ok(Ok(true))
            )
        } else {
            self.log(
                "error",
                "Managed Ludusavi shutdown could not confirm process exit; retaining launch gates (reason=cancellation_unconfirmed retained_gate=true)",
                Some("launch_gate"),
                None,
            );
            false
        };
        if calls_stopped && mount_stopped && processes_exited && !watchdog_stopped {
            self.log(
                "error",
                "Launch-gate shutdown could not confirm guarded callbacks; retaining launch gates (reason=cancellation_unconfirmed retained_gate=true)",
                Some("launch_gate"),
                None,
            );
        }
        let syncthing = Arc::clone(&self.syncthing);
        let watches_stopped = matches!(
            tokio::time::timeout_at(
                tokio_deadline,
                tokio::task::spawn_blocking(move || syncthing.stop_all_until(deadline))
            )
            .await,
            Ok(Ok(true))
        );
        if !watches_stopped {
            self.log(
                "warning",
                "Syncthing watches did not stop before the unload deadline",
                None,
                None,
            );
        }
        calls_stopped && mount_stopped && processes_exited && watchdog_stopped && watches_stopped
    }
    pub fn unavailable_reply(method: &str) -> Value {
        getter_fallback(method)
            .unwrap_or_else(|| failed_reply("Backend has not completed startup".to_owned()))
    }

    fn invoke(&self, method: &str, args: &[Value]) -> Result<Value, String> {
        match method {
            "consume_theme_refresh_needed" => {
                expect_args(method, args, 0)?;
                Ok(Value::Bool(self.consume_theme_refresh_needed()))
            }
            "get_native_status_classes" => {
                expect_args(method, args, 0)?;
                let classes =
                    crate::status_theme::resolve_translated_status_classes(&self.decky_home);
                serde_json::to_value(classes).map_err(|error| error.to_string())
            }
            "start_syncthing_activity_watch" => {
                expect_args(method, args, 3)?;
                let phase = args[0]
                    .as_str()
                    .ok_or_else(|| "phase must be a string".to_owned())?;
                let optional_string = |index: usize, field: &str| match &args[index] {
                    Value::Null => Ok(None),
                    Value::String(value) => Ok(Some(value.as_str())),
                    _ => Err(format!("{field} must be a string or null")),
                };
                let game_name = optional_string(1, "game_name")?;
                let app_id = optional_string(2, "app_id")?;
                Ok(self.syncthing.start_watch(phase, game_name, app_id, || {
                    self.operations.get_backup_path().ok().flatten()
                }))
            }
            "get_syncthing_activity" => {
                expect_args(method, args, 1)?;
                let watch_id = args[0]
                    .as_str()
                    .ok_or_else(|| "watch_id must be a string".to_owned())?;
                Ok(self.syncthing.get_activity(watch_id))
            }
            "stop_syncthing_activity_watch" => {
                expect_args(method, args, 1)?;
                let watch_id = args[0]
                    .as_str()
                    .ok_or_else(|| "watch_id must be a string".to_owned())?;
                Ok(self.syncthing.stop_watch(watch_id))
            }
            "get_update_check_context" => {
                expect_args(method, args, 0)?;
                Ok(self.updater.context(&lock(&self.settings)))
            }
            "check_for_plugin_update" => {
                expect_range(method, args, 1, 2)?;
                let current_version = args[0]
                    .as_str()
                    .ok_or_else(|| "current version must be a string".to_owned())?;
                let settings = lock(&self.settings).clone();
                self.updater.check_for_update(
                    &settings,
                    current_version,
                    args.get(1).is_some_and(python_truthy),
                )
            }
            "revalidate_plugin_update" => {
                expect_args(method, args, 1)?;
                self.updater.revalidate(&args[0])
            }
            "record_update_install_requested" => {
                expect_args(method, args, 1)?;
                if !args[0].is_object() {
                    return Err("candidate must be an object".to_owned());
                }
                let settings = lock(&self.settings).clone();
                self.updater.record_install_requested(&args[0], &settings)
            }
            "confirm_update_install_handoff" => {
                expect_args(method, args, 1)?;
                let version = args[0]
                    .as_str()
                    .ok_or_else(|| "version must be a string".to_owned())?;
                let settings = lock(&self.settings).clone();
                self.updater.confirm_install_handoff(version, &settings)
            }
            "mark_update_notified" => {
                expect_args(method, args, 1)?;
                let tag = args[0]
                    .as_str()
                    .ok_or_else(|| "tag must be a string".to_owned())?;
                let settings = lock(&self.settings).clone();
                self.updater.mark_notified(tag, &settings)
            }
            "clear_pending_update_install" => {
                expect_range(method, args, 0, 1)?;
                let version = match args.first() {
                    None | Some(Value::Null) => None,
                    Some(Value::String(version)) => Some(version.as_str()),
                    Some(_) => return Err("version must be a string or null".to_owned()),
                };
                let settings = lock(&self.settings).clone();
                self.updater.clear_pending_install(version, &settings)
            }
            "get_settings" => {
                expect_args(method, args, 0)?;
                Ok(self.get_settings())
            }
            "update_settings" => {
                expect_args(method, args, 1)?;
                let patch = args[0]
                    .as_object()
                    .ok_or_else(|| "Settings patch requires a JSON object".to_owned())?;
                self.update_settings(patch)
            }
            "get_ludusavi_launcher_shortcut_id" => {
                expect_args(method, args, 0)?;
                Ok(json!(self.shortcut_id.load(Ordering::Relaxed)))
            }
            "set_ludusavi_launcher_shortcut_id" => {
                expect_args(method, args, 1)?;
                let app_id = python_integer(&args[0])
                    .ok_or_else(|| "Ludusavi launcher shortcut ID must be an integer".to_owned())?;
                self.set_shortcut_id(app_id)?;
                Ok(Value::Bool(true))
            }
            "log" => {
                if !(2..=4).contains(&args.len()) {
                    return Err(format!(
                        "Plugin.log() expected between 2 and 4 arguments, got {}",
                        args.len()
                    ));
                }
                let level = args[0]
                    .as_str()
                    .ok_or_else(|| "log level must be a string".to_owned())?;
                let message = args[1]
                    .as_str()
                    .ok_or_else(|| "log message must be a string".to_owned())?;
                let operation = args
                    .get(2)
                    .and_then(Value::as_str)
                    .filter(|operation| !operation.is_empty())
                    .unwrap_or("frontend");
                let game_name = args.get(3).and_then(Value::as_str);
                self.log(level, message, Some(operation), game_name);
                Ok(Value::Null)
            }
            "get_recent_logs" => {
                expect_args(method, args, 0)?;
                Ok(self.get_recent_logs())
            }
            "get_operation_status" => {
                expect_args(method, args, 0)?;
                Ok(self.operations.get_operation_status())
            }
            "get_game_history" => {
                expect_args(method, args, 0)?;
                Ok(self.operations.get_game_history())
            }
            "check_game_start" => {
                expect_range(method, args, 1, 2)?;
                self.check_game_start(required_game_name(method, args)?, optional_app_id(args, 1))
            }
            "restore_game_on_start" => {
                expect_range(method, args, 1, 4)?;
                Ok(self.restore_game_on_start(
                    required_game_name(method, args)?,
                    optional_app_id(args, 1),
                    args.get(2).and_then(strict_pid),
                    args.get(3).and_then(Value::as_str),
                ))
            }
            "resolve_game_start_conflict" => {
                expect_range(method, args, 3, 5)?;
                let resolution = args[2]
                    .as_str()
                    .ok_or_else(|| "resolution must be a string".to_owned())?;
                Ok(self.resolve_game_start_conflict(
                    required_game_name(method, args)?,
                    optional_app_id(args, 1),
                    resolution,
                    args.get(3).and_then(strict_pid),
                    args.get(4).and_then(Value::as_str),
                ))
            }
            "check_game_exit" => {
                expect_range(method, args, 1, 2)?;
                self.check_game_exit(required_game_name(method, args)?, optional_app_id(args, 1))
            }
            "backup_game_on_exit" => {
                expect_range(method, args, 1, 2)?;
                Ok(self.backup_game_on_exit(
                    required_game_name(method, args)?,
                    optional_app_id(args, 1),
                ))
            }
            "pause_game_process" => {
                expect_args(method, args, 1)?;
                let pid = args[0]
                    .as_i64()
                    .and_then(|pid| i32::try_from(pid).ok())
                    .ok_or_else(|| "PID must be an integer".to_owned())?;
                let result = self.watchdog.pause(pid);
                if result["status"] == "failed" {
                    let reason = result["message"].as_str().unwrap_or_default();
                    self.log(
                        "warning",
                        &format!("Launch gate unavailable for PID {pid}: {reason}"),
                        Some("launch_gate"),
                        None,
                    );
                }
                Ok(result)
            }
            "renew_game_process_pause" => {
                expect_args(method, args, 2)?;
                let pid = args[0]
                    .as_i64()
                    .and_then(|pid| i32::try_from(pid).ok())
                    .ok_or_else(|| "PID must be an integer".to_owned())?;
                let lease_id = args[1]
                    .as_str()
                    .ok_or_else(|| "lease ID must be a string".to_owned())?;
                Ok(self.watchdog.renew(pid, lease_id))
            }
            "resume_game_process" => {
                expect_range(method, args, 1, 2)?;
                let pid = args[0]
                    .as_i64()
                    .and_then(|pid| i32::try_from(pid).ok())
                    .ok_or_else(|| "PID must be an integer".to_owned())?;
                let lease_id = match args.get(1) {
                    None | Some(Value::Null) => None,
                    Some(Value::String(lease_id)) => Some(lease_id.as_str()),
                    Some(_) => return Err("lease ID must be a string or null".to_owned()),
                };
                Ok(self.watchdog.resume(pid, lease_id))
            }
            "refresh_games" => {
                if args.len() > 2 {
                    return Err(format!(
                        "Plugin.{method}() expected at most 2 arguments, got {}",
                        args.len()
                    ));
                }
                let force = args.first().is_some_and(python_truthy);
                let installed_ids = args.get(1).and_then(Value::as_str);
                Ok(self.operations.refresh_games(force, installed_ids))
            }
            "is_game_cache_current" => {
                if args.len() > 1 {
                    return Err(format!(
                        "Plugin.{method}() expected at most 1 argument, got {}",
                        args.len()
                    ));
                }
                Ok(Value::Bool(self.operations.is_game_cache_current(
                    args.first().and_then(Value::as_str),
                )))
            }
            "force_backup" | "force_restore" | "list_backups" => {
                expect_args(method, args, 1)?;
                let name = args[0]
                    .as_str()
                    .ok_or_else(|| format!("{method} requires a game name string"))?;
                match method {
                    "force_backup" => self.operations.force_backup(name),
                    "force_restore" => self.operations.force_restore(name),
                    _ => self.operations.list_backups(name),
                }
            }
            "restore_backup_version" => {
                expect_args(method, args, 2)?;
                let name = args[0].as_str().ok_or_else(|| {
                    "restore_backup_version requires a game name string".to_owned()
                })?;
                let backup_id = args[1].as_str().ok_or_else(|| {
                    "restore_backup_version requires a backup ID string".to_owned()
                })?;
                self.operations.restore_backup_version(name, backup_id)
            }
            "get_versions" => {
                expect_args(method, args, 0)?;
                self.operations.get_versions()
            }
            "get_ludusavi_logs" => {
                expect_args(method, args, 0)?;
                self.operations.get_ludusavi_logs()
            }
            "get_ludusavi_command" => {
                expect_args(method, args, 0)?;
                Ok(self.operations.get_ludusavi_command())
            }
            _ => Err(format!("Plugin has no method {method}")),
        }
    }
    fn check_game_start(&self, name: &str, app_id: Option<&str>) -> Result<Value, String> {
        let game_name = sanitize_game_name(name);
        self.log(
            "info",
            &format!("check_game_start triggered for game='{game_name}', app_id='{app_id:?}'"),
            Some("start"),
            Some(&game_name),
        );
        if !self.auto_sync_enabled() {
            return Ok(self.skip_lifecycle("start", &game_name, "auto_sync_disabled"));
        }
        let game = match self.operations.matching_lifecycle_game(&game_name, app_id) {
            Ok(Some(game)) => game,
            Ok(None) => return Ok(self.skip_lifecycle("start", &game_name, "unmatched_game")),
            Err(OperationError::Locked(_)) => {
                return Ok(self.skip_lifecycle("start", &game_name, "operation_running"));
            }
            Err(OperationError::Cancelled) => {
                return Ok(self.skip_lifecycle("start", &game_name, "cancelled"));
            }
            Err(OperationError::Failed(message)) => return Err(message),
        };
        let game_name = game["name"].as_str().unwrap_or(&game_name);
        if !self.game_sync_enabled(game_name) {
            return Ok(self.skip_lifecycle("start", game_name, "game_sync_disabled"));
        }
        if !game["has_backup"].as_bool().unwrap_or(false) {
            return Ok(self.skip_lifecycle("start", game_name, "no_backup"));
        }
        if game["error"]
            .as_str()
            .is_some_and(|error| !error.is_empty())
        {
            return Ok(self.skip_lifecycle("start", game_name, "game_error"));
        }

        let recency = match self.operations.start_recency(game_name) {
            Ok(result) => result,
            Err(OperationError::Locked(_)) => {
                return Ok(self.skip_lifecycle("start", game_name, "operation_running"));
            }
            Err(OperationError::Cancelled) => {
                return Ok(self.skip_lifecycle("start", game_name, "cancelled"));
            }
            Err(OperationError::Failed(message)) => return Err(message),
        };
        let direction = recency
            .get("recency")
            .and_then(Value::as_str)
            .unwrap_or("ambiguous");
        let metadata = recency
            .get("metadata")
            .cloned()
            .unwrap_or_else(|| json!({}));
        if direction == "backup_newer" {
            self.log(
                "info",
                &format!("Restore needed for {game_name}: backup is newer than the local save"),
                Some("start"),
                Some(game_name),
            );
            return Ok(json!({"status":"needed","operation":"restore","game":game_name}));
        }
        if direction == "local_current" {
            return Ok(self.skip_lifecycle("start", game_name, "local_current"));
        }

        let local_modified_at = metadata.get("localModifiedAt").and_then(Value::as_str);
        let backup_modified_at = metadata.get("backupModifiedAt").and_then(Value::as_str);
        if direction == "backup_differs" {
            match timestamp_direction(local_modified_at, backup_modified_at) {
                TimestampDirection::BackupNewer => {
                    self.log(
                        "info",
                        &format!(
                            "Backup for {game_name} differs and is newer by timestamp; proceeding with restore (local={local_modified_at:?}, backup={backup_modified_at:?})"
                        ),
                        Some("start"),
                        Some(game_name),
                    );
                    return Ok(json!({"status":"needed","operation":"restore","game":game_name}));
                }
                direction => self.log(
                    "info",
                    &format!(
                        "Backup for {game_name} differs but direction is {direction:?}; deferring to conflict resolution (local={local_modified_at:?}, backup={backup_modified_at:?})"
                    ),
                    Some("start"),
                    Some(game_name),
                ),
            }
        }

        self.log(
            "info",
            &format!(
                "Recency for {game_name} is {direction}; prompting user to resolve conflict (local={local_modified_at:?}, backup={backup_modified_at:?})"
            ),
            Some("start"),
            Some(game_name),
        );
        self.record_lifecycle_history(
            game_name,
            "start",
            "auto_start",
            "skipped",
            Some("ambiguous_recency"),
            None,
        );
        let mut result = json!({
            "status":"conflict",
            "operation":"restore",
            "game":game_name,
            "reason":"ambiguous_recency",
            "localLabel":"Keep Local Save",
            "backupLabel":"Restore Backup Save",
        });
        if let (Some(output), Some(input)) = (result.as_object_mut(), metadata.as_object()) {
            output.extend(
                input
                    .iter()
                    .map(|(key, value)| (key.clone(), value.clone())),
            );
        }
        Ok(result)
    }

    fn check_game_exit(&self, name: &str, app_id: Option<&str>) -> Result<Value, String> {
        let game_name = sanitize_game_name(name);
        self.log(
            "info",
            &format!("check_game_exit triggered for game='{game_name}', app_id='{app_id:?}'"),
            Some("exit"),
            Some(&game_name),
        );
        if !self.auto_sync_enabled() {
            return Ok(self.skip_lifecycle("exit", &game_name, "auto_sync_disabled"));
        }
        let game = match self.operations.matching_lifecycle_game(&game_name, app_id) {
            Ok(Some(game)) => game,
            Ok(None) => return Ok(self.skip_lifecycle("exit", &game_name, "unmatched_game")),
            Err(OperationError::Locked(_)) => {
                return Ok(self.skip_lifecycle("exit", &game_name, "operation_running"));
            }
            Err(error) => return Ok(self.skip_failed_exit_check(&game_name, error)),
        };
        let game_name = game["name"].as_str().unwrap_or(&game_name);
        if !self.game_sync_enabled(game_name) {
            return Ok(self.skip_lifecycle("exit", game_name, "game_sync_disabled"));
        }
        if game["error"]
            .as_str()
            .is_some_and(|error| !error.is_empty())
        {
            return Ok(self.skip_lifecycle("exit", game_name, "game_error"));
        }
        let preview = match self.operations.exit_preview(game_name) {
            Ok(preview) => preview,
            Err(OperationError::Locked(_)) => {
                return Ok(self.skip_lifecycle("exit", game_name, "operation_running"));
            }
            Err(error) => return Ok(self.skip_failed_exit_check(game_name, error)),
        };
        let games = preview.get("games").and_then(Value::as_object);
        let Some(output) = games.and_then(|games| games.get(game_name)) else {
            return Ok(self.skip_lifecycle("exit", game_name, "not_in_preview"));
        };
        let decision = output.get("decision").and_then(Value::as_str);
        let files = output.get("files");
        let registry = output.get("registry");
        let change = output.get("change").and_then(Value::as_str);
        let file_count = files.and_then(Value::as_object).map_or(0, Map::len);
        let registry_count = registry.and_then(Value::as_object).map_or(0, Map::len);
        self.log(
            "info",
            &format!(
                "Exit preview for {game_name}: decision={decision:?} change={change:?} files={file_count} registry={registry_count}"
            ),
            Some("exit"),
            Some(game_name),
        );
        if matches!(decision, Some("Ignored" | "Cancelled")) {
            return Ok(self.skip_lifecycle("exit", game_name, "not_processed"));
        }
        if !python_truthy(files.unwrap_or(&Value::Null))
            && !python_truthy(registry.unwrap_or(&Value::Null))
        {
            return Ok(self.skip_lifecycle("exit", game_name, "no_files_found"));
        }
        if change == Some("Same") {
            return Ok(self.skip_lifecycle("exit", game_name, "local_current"));
        }
        Ok(json!({"status":"needed","operation":"backup","game":game_name}))
    }

    fn restore_game_on_start(
        &self,
        name: &str,
        app_id: Option<&str>,
        gate_pid: Option<i32>,
        gate_lease_id: Option<&str>,
    ) -> Value {
        let game_name = sanitize_game_name(name);
        self.log(
            "info",
            &format!("restore_game_on_start triggered for game='{game_name}', app_id='{app_id:?}'"),
            Some("restore"),
            Some(&game_name),
        );
        if !self.auto_sync_enabled() {
            return self.skip_lifecycle("start", &game_name, "auto_sync_disabled");
        }
        let game = match self.operations.matching_lifecycle_game(&game_name, app_id) {
            Ok(Some(game)) => game,
            Ok(None) => return self.skip_lifecycle("start", &game_name, "unmatched_game"),
            Err(OperationError::Locked(_)) => {
                return self.skip_lifecycle("start", &game_name, "operation_running");
            }
            Err(OperationError::Cancelled) => {
                return self.skip_lifecycle("start", &game_name, "cancelled");
            }
            Err(OperationError::Failed(message)) => {
                return json!({"status":"failed","game":game_name,"message":message});
            }
        };
        let game_name = game["name"].as_str().unwrap_or(&game_name);
        if !self.game_sync_enabled(game_name) {
            return self.skip_lifecycle("start", game_name, "game_sync_disabled");
        }
        if !game["has_backup"].as_bool().unwrap_or(false) {
            return self.skip_lifecycle("start", game_name, "no_backup");
        }
        if game["error"]
            .as_str()
            .is_some_and(|error| !error.is_empty())
        {
            return self.skip_lifecycle("start", game_name, "game_error");
        }
        let (Some(pid), Some(lease_id)) = (gate_pid, gate_lease_id.filter(|id| !id.is_empty()))
        else {
            return self.skip_lifecycle("start", game_name, "gate_lost");
        };
        if !self.watchdog.verify_gate(pid, lease_id) {
            return self.skip_lifecycle("start", game_name, "gate_lost");
        }
        self.execute_start_mutation(
            game_name,
            "restore",
            pid,
            lease_id,
            false,
            "Restored {game_name} before launch",
        )
    }

    fn resolve_game_start_conflict(
        &self,
        name: &str,
        app_id: Option<&str>,
        resolution: &str,
        gate_pid: Option<i32>,
        gate_lease_id: Option<&str>,
    ) -> Value {
        let game_name = sanitize_game_name(name);
        if !matches!(resolution, "keep_local" | "restore_backup") {
            return self.skip_lifecycle("start", &game_name, "invalid_resolution");
        }
        if !self.auto_sync_enabled() {
            return self.skip_lifecycle("start", &game_name, "auto_sync_disabled");
        }
        let game = match self.operations.matching_lifecycle_game(&game_name, app_id) {
            Ok(Some(game)) => game,
            Ok(None) => return self.skip_lifecycle("start", &game_name, "unmatched_game"),
            Err(OperationError::Locked(_)) => {
                return self.skip_lifecycle("start", &game_name, "operation_running");
            }
            Err(OperationError::Cancelled) => {
                return self.skip_lifecycle("start", &game_name, "cancelled");
            }
            Err(OperationError::Failed(message)) => {
                return json!({"status":"failed","game":game_name,"message":message});
            }
        };
        let game_name = game["name"].as_str().unwrap_or(&game_name);
        if !self.game_sync_enabled(game_name) {
            return self.skip_lifecycle("start", game_name, "game_sync_disabled");
        }
        if game["error"]
            .as_str()
            .is_some_and(|error| !error.is_empty())
        {
            return self.skip_lifecycle("start", game_name, "game_error");
        }
        let (Some(pid), Some(lease_id)) = (gate_pid, gate_lease_id.filter(|id| !id.is_empty()))
        else {
            return self.skip_lifecycle("start", game_name, "gate_lost");
        };
        if !self.watchdog.verify_gate(pid, lease_id) {
            return self.skip_lifecycle("start", game_name, "gate_lost");
        }
        let restore = resolution == "restore_backup";
        if restore && !game["has_backup"].as_bool().unwrap_or(false) {
            return self.skip_lifecycle("start", game_name, "no_backup");
        }
        self.execute_start_mutation(
            game_name,
            if restore { "restore" } else { "backup" },
            pid,
            lease_id,
            true,
            if restore {
                "Restored backup save for {game_name}"
            } else {
                "Kept local save for {game_name}"
            },
        )
    }

    fn execute_start_mutation(
        &self,
        game_name: &str,
        operation: &str,
        pid: i32,
        lease_id: &str,
        record_before_log: bool,
        success_message: &str,
    ) -> Value {
        let watchdog = self.watchdog.clone();
        let guarded_lease = lease_id.to_owned();
        let result =
            self.operations
                .start_mutation(
                    game_name,
                    operation == "restore",
                    move |command| match watchdog.run_guarded(pid, &guarded_lease, command) {
                        Some(result) => result,
                        None => Err("launch_gate_lost".to_owned()),
                    },
                );
        let (status, trigger) = if operation == "restore" {
            ("restored", "auto_start")
        } else {
            ("backed_up", "auto_start")
        };
        match result {
            Ok(value) => {
                if record_before_log {
                    self.record_lifecycle_history(
                        game_name, operation, trigger, status, None, None,
                    );
                }
                let message = success_message.replace("{game_name}", game_name);
                self.log("info", &message, Some(operation), Some(game_name));
                if !record_before_log {
                    self.record_lifecycle_history(
                        game_name, operation, trigger, status, None, None,
                    );
                }
                json!({"status":status,"game":game_name,"result":value})
            }
            Err(OperationError::Locked(_)) => {
                self.skip_lifecycle("start", game_name, "operation_running")
            }
            Err(OperationError::Cancelled) => {
                self.record_lifecycle_history(
                    game_name,
                    operation,
                    trigger,
                    "skipped",
                    Some("cancelled"),
                    None,
                );
                self.log(
                    "info",
                    &format!("{operation} cancelled for {game_name}"),
                    Some(operation),
                    Some(game_name),
                );
                json!({"status":"skipped","reason":"cancelled","game":game_name})
            }
            Err(OperationError::Failed(message)) if message == "launch_gate_lost" => {
                self.skip_lifecycle("start", game_name, "gate_lost")
            }
            Err(OperationError::Failed(message)) => {
                self.record_lifecycle_history(
                    game_name,
                    operation,
                    trigger,
                    "failed",
                    None,
                    Some(&message),
                );
                json!({"status":"failed","game":game_name,"message":message})
            }
        }
    }

    fn backup_game_on_exit(&self, name: &str, app_id: Option<&str>) -> Value {
        let game_name = sanitize_game_name(name);
        self.log(
            "info",
            &format!("backup_game_on_exit triggered for game='{game_name}', app_id='{app_id:?}'"),
            Some("backup"),
            Some(&game_name),
        );
        if !self.auto_sync_enabled() {
            return self.skip_lifecycle("exit", &game_name, "auto_sync_disabled");
        }
        let game = match self.operations.matching_lifecycle_game(&game_name, app_id) {
            Ok(Some(game)) => game,
            Ok(None) => return self.skip_lifecycle("exit", &game_name, "unmatched_game"),
            Err(OperationError::Locked(_)) => {
                return self.skip_lifecycle("exit", &game_name, "operation_running");
            }
            Err(OperationError::Cancelled) => {
                return self.skip_lifecycle("exit", &game_name, "cancelled");
            }
            Err(OperationError::Failed(message)) => {
                return json!({"status":"failed","game":game_name,"message":message});
            }
        };
        let game_name = game["name"].as_str().unwrap_or(&game_name);
        if !self.game_sync_enabled(game_name) {
            return self.skip_lifecycle("exit", game_name, "game_sync_disabled");
        }
        if game["error"]
            .as_str()
            .is_some_and(|error| !error.is_empty())
        {
            return self.skip_lifecycle("exit", game_name, "game_error");
        }
        match self.operations.backup_on_exit(game_name) {
            Ok((result, pre_mutation_marker)) => {
                self.record_lifecycle_history(
                    game_name,
                    "backup",
                    "auto_exit",
                    "backed_up",
                    None,
                    None,
                );
                self.operations
                    .refresh_after_lifecycle(game_name, pre_mutation_marker);
                self.log(
                    "info",
                    &format!("Backed up {game_name} after exit"),
                    Some("backup"),
                    Some(game_name),
                );
                json!({"status":"backed_up","game":game_name,"result":result})
            }
            Err(OperationError::Locked(_)) => {
                self.skip_lifecycle("exit", game_name, "operation_running")
            }
            Err(OperationError::Cancelled) => {
                self.record_lifecycle_history(
                    game_name,
                    "backup",
                    "auto_exit",
                    "skipped",
                    Some("cancelled"),
                    None,
                );
                self.log(
                    "info",
                    &format!("backup cancelled for {game_name}"),
                    Some("backup"),
                    Some(game_name),
                );
                json!({"status":"skipped","reason":"cancelled","game":game_name})
            }
            Err(OperationError::Failed(message)) => {
                self.record_lifecycle_history(
                    game_name,
                    "backup",
                    "auto_exit",
                    "failed",
                    None,
                    Some(&message),
                );
                json!({"status":"failed","game":game_name,"message":message})
            }
        }
    }

    fn auto_sync_enabled(&self) -> bool {
        setting_bool(&lock(&self.settings), "auto_sync_enabled", false)
    }

    fn game_sync_enabled(&self, game_name: &str) -> bool {
        !lock(&self.settings)
            .get("sync_disabled_games")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(sanitize_game_name)
            .any(|disabled| disabled == game_name)
    }

    fn skip_failed_exit_check(&self, game_name: &str, error: OperationError) -> Value {
        if let OperationError::Failed(message) = error {
            self.log("error", &message, Some("exit"), Some(game_name));
        }
        self.skip_lifecycle("exit", game_name, "preview_failed")
    }

    fn skip_lifecycle(&self, operation: &str, game_name: &str, reason: &str) -> Value {
        self.log(
            "info",
            &format!("Skipped {operation} for {game_name}: {reason}"),
            Some(operation),
            Some(game_name),
        );
        if !matches!(
            reason,
            "auto_sync_disabled" | "game_sync_disabled" | "operation_running" | "unmatched_game"
        ) {
            let (history_operation, trigger) = match operation {
                "start" => ("start", "auto_start"),
                "exit" => ("exit", "auto_exit"),
                _ => (operation, "unknown"),
            };
            self.record_lifecycle_history(
                game_name,
                history_operation,
                trigger,
                "skipped",
                Some(reason),
                None,
            );
        }
        json!({"status":"skipped","game":game_name,"reason":reason})
    }

    fn record_lifecycle_history(
        &self,
        game_name: &str,
        operation: &str,
        trigger: &str,
        status: &str,
        reason: Option<&str>,
        message: Option<&str>,
    ) {
        if let Err(error) = self
            .operations
            .record_lifecycle_history(game_name, operation, trigger, status, reason, message)
        {
            log::error!("Could not record lifecycle history for {game_name}: {error}");
        }
    }

    fn get_settings(&self) -> Value {
        settings_view(&lock(&self.settings))
    }

    fn update_settings(&self, patch: &Map<String, Value>) -> Result<Value, String> {
        let kind = patch
            .get("kind")
            .and_then(Value::as_str)
            .ok_or_else(|| "Settings patch requires a string kind".to_owned())?;
        if kind == "game_sync" && patch_game_name(patch)?.is_empty() {
            return Ok(self.get_settings());
        }
        self.state_lock
            .with_lock(|| {
                let mut settings = match read_object(&self.settings_path) {
                    Ok(Some(settings)) => settings,
                    Ok(None) => lock(&self.settings).clone(),
                    Err(error) => {
                        log::warn!(
                            "Could not reload settings at {}: {error}; retaining last good state",
                            self.settings_path.display()
                        );
                        lock(&self.settings).clone()
                    }
                };
                apply_settings_patch(&mut settings, patch)
                    .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
                let mode = existing_mode(&self.settings_path, 0o644)?;
                write_json_atomic(&self.settings_path, &settings, mode, b"    ")?;
                let debug_logging = setting_bool(&settings, "debug_logging", true);
                *lock(&self.settings) = settings;
                self.debug_logging
                    .store(apply_debug_logging(debug_logging), Ordering::Relaxed);
                Ok(())
            })
            .map_err(|error| error.to_string())?;
        self.log(
            "info",
            &format!("Settings patch applied: {kind}"),
            None,
            None,
        );
        Ok(self.get_settings())
    }

    fn set_shortcut_id(&self, app_id: i64) -> Result<(), String> {
        self.state_lock
            .with_lock(|| {
                let mut cache = read_object(&self.cache_path)?.unwrap_or_default();
                cache.insert("ludusaviLauncherShortcutAppId".to_owned(), json!(app_id));
                write_json_atomic(&self.cache_path, &cache, 0o600, b"  ")?;
                self.shortcut_id.store(app_id, Ordering::Relaxed);
                Ok(())
            })
            .map_err(|error| error.to_string())?;
        self.log(
            "info",
            &format!("Saved Ludusavi launcher shortcut ID: {app_id}"),
            None,
            None,
        );
        Ok(())
    }

    fn log(&self, level: &str, message: &str, operation: Option<&str>, game_name: Option<&str>) {
        let entry = json!({
            "level": level,
            "message": message,
            "timestamp": log_timestamp(),
            "operation": operation,
            "game_name": game_name,
        });
        {
            let mut logs = lock(&self.logs);
            if logs.len() == LOG_LIMIT {
                logs.pop_front();
            }
            logs.push_back(entry);
        }
        if level == "debug" && !self.debug_logging.load(Ordering::Relaxed) {
            return;
        }

        let context = operation.unwrap_or("backend");
        let formatted = match game_name.filter(|name| !name.is_empty()) {
            Some(name) => format!("[{name}] {context}: {message}"),
            None => format!("{context}: {message}"),
        };
        match level {
            "debug" => log::debug!("{formatted}"),
            "info" => log::info!("{formatted}"),
            "warning" => log::warn!("{formatted}"),
            "error" | "critical" => log::error!("{formatted}"),
            _ => log::info!("{formatted}"),
        }
    }

    fn get_recent_logs(&self) -> Value {
        Value::Array(lock(&self.logs).iter().cloned().collect())
    }
}

fn required_path(path: &Path, name: &str) -> io::Result<PathBuf> {
    if path.as_os_str().is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("{name} is required for SDH-ludusavi storage"),
        ));
    }
    Ok(path.to_owned())
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|error| error.into_inner())
}

fn expect_range(
    method: &str,
    args: &[Value],
    minimum: usize,
    maximum: usize,
) -> Result<(), String> {
    if (minimum..=maximum).contains(&args.len()) {
        Ok(())
    } else {
        Err(format!(
            "Plugin.{method}() expected between {minimum} and {maximum} arguments, got {}",
            args.len()
        ))
    }
}

fn required_game_name<'a>(method: &str, args: &'a [Value]) -> Result<&'a str, String> {
    args.first()
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{method} requires a game name string"))
}

fn optional_app_id(args: &[Value], index: usize) -> Option<&str> {
    args.get(index).and_then(Value::as_str)
}

fn strict_pid(value: &Value) -> Option<i32> {
    value.as_i64().and_then(|pid| i32::try_from(pid).ok())
}

fn expect_args(method: &str, args: &[Value], expected: usize) -> Result<(), String> {
    if args.len() == expected {
        Ok(())
    } else {
        Err(format!(
            "Plugin.{method}() expected {expected} arguments, got {}",
            args.len()
        ))
    }
}

fn failed_reply(message: String) -> Value {
    json!({"status": "failed", "message": message})
}

fn failed_dispatch_reply(method: &str, message: String) -> Value {
    getter_fallback(method).unwrap_or_else(|| failed_reply(message))
}

fn getter_fallback(method: &str) -> Option<Value> {
    match method {
        "get_recent_logs" => Some(json!([])),
        "get_native_status_classes" => Some(json!({})),
        "get_operation_status" => Some(idle_operation_status()),
        "get_ludusavi_launcher_shortcut_id" => Some(json!(-1)),
        "is_game_cache_current" => Some(Value::Bool(false)),
        "log" => Some(Value::Null),
        _ => None,
    }
}

fn idle_operation_status() -> Value {
    json!({
        "is_running": false,
        "name": null,
        "game_name": null,
        "last_result": null,
        "last_error": null,
    })
}

fn unloading_reply(method: &str) -> Value {
    getter_fallback(method).unwrap_or_else(|| {
        json!({
            "status": "skipped",
            "reason": "unloading",
            "message": "Plugin unload is in progress.",
        })
    })
}

fn python_integer(value: &Value) -> Option<i64> {
    match value {
        Value::Number(number) => number
            .as_i64()
            .or_else(|| number.as_u64().and_then(|value| i64::try_from(value).ok()))
            .or_else(|| number.as_f64().map(|value| value as i64)),
        Value::String(value) => value.trim().parse().ok(),
        Value::Bool(value) => Some(i64::from(*value)),
        _ => None,
    }
}

fn setting_bool(settings: &Map<String, Value>, key: &str, default: bool) -> bool {
    settings.get(key).map_or(default, python_truthy)
}

/// The loader asks for DEBUG through `DECKY_PLUGIN_LOG_LEVEL` (the `plugin.json` `debug` flag); the
/// setting can add DEBUG but must never lower the level below that request.
fn effective_debug_logging(setting: bool, loader_level: Option<&str>) -> bool {
    setting || loader_level.is_some_and(|level| level.trim().eq_ignore_ascii_case("debug"))
}

/// Sets the log filter from the setting and the loader's level; returns the effective state.
fn apply_debug_logging(setting: bool) -> bool {
    static LOADER_LEVEL: std::sync::LazyLock<Option<String>> =
        std::sync::LazyLock::new(|| std::env::var("DECKY_PLUGIN_LOG_LEVEL").ok());
    let enabled = effective_debug_logging(setting, LOADER_LEVEL.as_deref());
    log::set_max_level(if enabled {
        log::LevelFilter::Debug
    } else {
        log::LevelFilter::Info
    });
    enabled
}

fn python_truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(value) => value.as_f64().is_some_and(|value| value != 0.0),
        Value::String(value) => !value.is_empty(),
        Value::Array(value) => !value.is_empty(),
        Value::Object(value) => !value.is_empty(),
    }
}

fn python_string(value: &Value) -> String {
    match value {
        Value::Null => "None".to_owned(),
        Value::Bool(true) => "True".to_owned(),
        Value::Bool(false) => "False".to_owned(),
        Value::String(value) => value.clone(),
        Value::Number(value) => value.to_string(),
        Value::Array(_) | Value::Object(_) => value.to_string(),
    }
}

fn sanitize_game_name(value: &str) -> String {
    let mut normalized = String::new();
    for word in value.split_whitespace() {
        if !normalized.is_empty() {
            normalized.push(' ');
        }
        normalized.push_str(word);
    }
    normalized
}

fn settings_view(settings: &Map<String, Value>) -> Value {
    let disabled_games = settings
        .get("sync_disabled_games")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(sanitize_game_name)
        .filter(|name| !name.is_empty())
        .collect::<BTreeSet<_>>();
    let notifications = notification_settings(settings.get("notifications"));
    let update_channel = match settings.get("update_channel").and_then(Value::as_str) {
        Some("development") => "development",
        Some("stable") => "stable",
        _ => "stable",
    };

    json!({
        "auto_sync_enabled": setting_bool(settings, "auto_sync_enabled", false),
        "sync_disabled_games": disabled_games,
        "selected_game": settings
            .get("selected_game")
            .map(python_string)
            .unwrap_or_default(),
        "debug_logging": setting_bool(settings, "debug_logging", true),
        "notifications": notifications,
        "update_channel": update_channel,
        "automatic_update_checks": settings
            .get("automatic_update_checks")
            .and_then(Value::as_bool)
            .unwrap_or(true),
    })
}

fn notification_settings(value: Option<&Value>) -> Map<String, Value> {
    let mut notifications = Map::new();
    for key in DEFAULT_NOTIFICATIONS {
        let value = value
            .and_then(Value::as_object)
            .and_then(|settings| settings.get(key))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        notifications.insert(key.to_owned(), Value::Bool(value));
    }
    notifications
}

fn apply_settings_patch(
    settings: &mut Map<String, Value>,
    patch: &Map<String, Value>,
) -> Result<(), String> {
    let kind = patch
        .get("kind")
        .and_then(Value::as_str)
        .ok_or_else(|| "Settings patch requires a string kind".to_owned())?;

    match kind {
        "auto_sync" => {
            settings.insert(
                "auto_sync_enabled".to_owned(),
                Value::Bool(patch_bool(patch, "enabled")?),
            );
        }
        "game_sync" => {
            let game_name = patch_game_name(patch)?;
            let mut disabled_games = settings
                .get("sync_disabled_games")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(sanitize_game_name)
                .filter(|name| !name.is_empty())
                .collect::<BTreeSet<_>>();
            if patch_bool(patch, "enabled")? {
                disabled_games.remove(&game_name);
            } else {
                disabled_games.insert(game_name);
            }
            settings.insert(
                "sync_disabled_games".to_owned(),
                serde_json::to_value(disabled_games).map_err(|error| error.to_string())?,
            );
        }
        "selected_game" => {
            settings.insert(
                "selected_game".to_owned(),
                Value::String(patch_game_name(patch)?),
            );
        }
        "notification" => {
            let key = patch
                .get("key")
                .and_then(Value::as_str)
                .filter(|key| DEFAULT_NOTIFICATIONS.contains(key))
                .ok_or_else(|| "Settings notification patch has an invalid key".to_owned())?;
            let mut notifications = notification_settings(settings.get("notifications"));
            notifications.insert(key.to_owned(), Value::Bool(patch_bool(patch, "enabled")?));
            settings.insert("notifications".to_owned(), Value::Object(notifications));
        }
        "update_channel" => {
            let channel = patch
                .get("channel")
                .and_then(Value::as_str)
                .filter(|channel| matches!(*channel, "stable" | "development"))
                .ok_or_else(|| "Settings update channel is invalid".to_owned())?;
            settings.insert(
                "update_channel".to_owned(),
                Value::String(channel.to_owned()),
            );
        }
        "automatic_update_checks" => {
            settings.insert(
                "automatic_update_checks".to_owned(),
                Value::Bool(patch_bool(patch, "enabled")?),
            );
        }
        "debug_logging" => {
            settings.insert(
                "debug_logging".to_owned(),
                Value::Bool(patch_bool(patch, "enabled")?),
            );
        }
        _ => return Err(format!("Unknown settings patch kind: {kind}")),
    }
    Ok(())
}

fn patch_bool(patch: &Map<String, Value>, key: &str) -> Result<bool, String> {
    patch
        .get(key)
        .and_then(Value::as_bool)
        .ok_or_else(|| format!("Settings patch requires boolean {key}"))
}

fn patch_game_name(patch: &Map<String, Value>) -> Result<String, String> {
    patch
        .get("game_name")
        .and_then(Value::as_str)
        .map(sanitize_game_name)
        .ok_or_else(|| "Settings patch requires string game_name".to_owned())
}

fn normalize_history(value: Option<&Value>) -> Value {
    let Some(history) = value.and_then(Value::as_object) else {
        return Value::Object(Map::new());
    };
    let mut normalized = Map::new();
    for (game, records) in history {
        let Some(records) = records.as_object() else {
            continue;
        };
        let mut result = Map::new();
        let mut newest: Option<(i128, &str)> = None;
        for field in ["last_backup", "last_restore", "last_skip", "last_failure"] {
            let entry = records.get(field).and_then(valid_history_entry);
            if let Some(timestamp) = entry
                .as_ref()
                .and_then(|entry| entry.get("timestamp"))
                .and_then(Value::as_str)
                .filter(|timestamp| !timestamp.is_empty())
            {
                let order = parse_iso_timestamp(timestamp).unwrap_or(i128::MIN);
                if newest
                    .as_ref()
                    .is_none_or(|(previous, _)| order > *previous)
                {
                    newest = Some((order, field));
                }
            }
            result.insert(field.to_owned(), entry.unwrap_or(Value::Null));
        }
        let last_operation = newest
            .and_then(|(_, field)| result.get(field).cloned())
            .unwrap_or(Value::Null);
        result.insert("last_operation".to_owned(), last_operation);
        normalized.insert(game.clone(), Value::Object(result));
    }
    Value::Object(normalized)
}

fn parse_iso_timestamp(value: &str) -> Option<i128> {
    let normalized = if value.contains(' ') && !value.contains('T') {
        value.replacen(' ', "T", 1)
    } else if let Some(timestamp) = value.strip_suffix('z') {
        format!("{timestamp}Z")
    } else {
        value.to_owned()
    };
    let candidate = if normalized.contains('T') {
        let time = normalized.split_once('T')?.1;
        if time.ends_with('Z') || time.contains('+') || time.contains('-') {
            normalized
        } else {
            format!("{normalized}Z")
        }
    } else {
        format!("{normalized}T00:00:00Z")
    };
    OffsetDateTime::parse(&candidate, &Rfc3339)
        .ok()
        .map(|timestamp| timestamp.unix_timestamp_nanos())
}

fn log_timestamp() -> String {
    static FORMAT: LazyLock<Vec<time::format_description::FormatItem<'static>>> =
        LazyLock::new(|| {
            format_description::parse_borrowed::<1>("[year]-[month]-[day] [hour]:[minute]:[second]")
                .expect("valid static log timestamp format")
        });
    OffsetDateTime::now_local()
        .unwrap_or_else(|_| OffsetDateTime::now_utc())
        .format(&FORMAT)
        .unwrap_or_else(|_| "1970-01-01 00:00:00".to_owned())
}

#[derive(Default)]
struct TrackerState {
    stopping: bool,
    active: usize,
}

#[derive(Default)]
struct CallTracker {
    state: Mutex<TrackerState>,
    changed: Notify,
}

impl CallTracker {
    fn enter(self: &Arc<Self>) -> Option<ActiveCall> {
        let mut state = lock(&self.state);
        if state.stopping {
            return None;
        }
        state.active += 1;
        Some(ActiveCall(Arc::clone(self)))
    }

    fn stop_admission(&self) {
        lock(&self.state).stopping = true;
    }

    async fn wait_for_drain_until(&self, deadline: tokio::time::Instant) -> bool {
        loop {
            let notified = self.changed.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if lock(&self.state).active == 0 {
                return true;
            }
            if tokio::time::timeout_at(deadline, notified).await.is_err() {
                return lock(&self.state).active == 0;
            }
        }
    }
}

struct ActiveCall(Arc<CallTracker>);

impl Drop for ActiveCall {
    fn drop(&mut self) {
        let mut state = lock(&self.0.state);
        state.active -= 1;
        drop(state);
        self.0.changed.notify_waiters();
    }
}

type TrackingEmitter = Arc<dyn Fn(Value) + Send + Sync>;
type RefreshLogger = Arc<dyn Fn(&str, &str) + Send + Sync>;

#[derive(Default)]
struct MountRefreshState {
    stopping: bool,
    watcher: Option<MountWatcher>,
    worker: Option<std::thread::JoinHandle<()>>,
}

#[derive(Default)]
struct MountRefreshCoordinator {
    state: Mutex<MountRefreshState>,
    wake: Condvar,
}

impl MountRefreshCoordinator {
    fn notify(&self) {
        self.wake.notify_all();
    }

    fn is_stopping(&self) -> bool {
        lock(&self.state).stopping
    }

    fn signal_stop(&self) {
        let mut state = lock(&self.state);
        state.stopping = true;
        if let Some(watcher) = &state.watcher {
            watcher.signal_stop();
        }
        drop(state);
        self.wake.notify_all();
    }

    fn wait_for(&self, duration: Duration) -> bool {
        let state = lock(&self.state);
        if state.stopping {
            return true;
        }
        let (state, _) = self
            .wake
            .wait_timeout_while(state, duration, |state| !state.stopping)
            .unwrap_or_else(|error| error.into_inner());
        state.stopping
    }

    fn join_until(&self, deadline: Instant) -> bool {
        self.signal_stop();
        let (watcher, worker) = {
            let mut state = lock(&self.state);
            (state.watcher.take(), state.worker.take())
        };
        let watcher_stopped = watcher.is_none_or(|watcher| {
            let stopped = watcher.stop_until(deadline);
            if !stopped {
                lock(&self.state).watcher = Some(watcher);
            }
            stopped
        });
        let worker_stopped = worker.is_none_or(|join| {
            while !join.is_finished() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            if join.is_finished() {
                join.join().is_ok()
            } else {
                lock(&self.state).worker = Some(join);
                false
            }
        });
        watcher_stopped && worker_stopped
    }

    fn start(
        self: &Arc<Self>,
        mounts_path: &Path,
        operations: Arc<LudusaviOperations>,
        debounce: Duration,
        retry_interval: Duration,
        on_emit: TrackingEmitter,
        on_log: RefreshLogger,
    ) {
        {
            let state = lock(&self.state);
            if state.stopping || state.worker.is_some() {
                return;
            }
        }
        let coordinator = Arc::clone(self);
        let worker_ops = Arc::clone(&operations);
        let worker_log = Arc::clone(&on_log);
        let worker_handle = match std::thread::Builder::new()
            .name("sdh-ludusavi-mount-refresh".to_owned())
            .spawn(move || {
                let mut handled_add_generation = worker_ops.seen_mount_generation();
                loop {
                    {
                        let mut state = lock(&coordinator.state);
                        while !state.stopping
                            && handled_add_generation >= worker_ops.mount_generation().target_add()
                        {
                            state = coordinator
                                .wake
                                .wait(state)
                                .unwrap_or_else(|error| error.into_inner());
                        }
                        if state.stopping {
                            break;
                        }
                    }
                    if coordinator.wait_for(debounce) {
                        break;
                    }
                    while !coordinator.is_stopping() {
                        let target = worker_ops.mount_generation().target_add();
                        if handled_add_generation >= target {
                            break;
                        }
                        if worker_ops.seen_mount_generation() >= target {
                            if !coordinator.is_stopping() {
                                on_emit(worker_ops.current_refresh_result());
                            }
                            handled_add_generation = worker_ops.seen_mount_generation();
                            break;
                        }
                        match worker_ops.refresh_for_mount() {
                            Ok(result) => {
                                if !coordinator.is_stopping() {
                                    on_emit(result);
                                }
                                handled_add_generation = worker_ops.seen_mount_generation();
                                break;
                            }
                            Err(OperationError::Locked(_)) => {
                                if coordinator.wait_for(retry_interval) {
                                    return;
                                }
                            }
                            Err(OperationError::Failed(error)) => {
                                worker_log(
                                    "warning",
                                    &format!("Removable-drive refresh failed: {error}"),
                                );
                                handled_add_generation = target;
                                break;
                            }
                            Err(OperationError::Cancelled) => {
                                handled_add_generation = target;
                                break;
                            }
                        }
                    }
                }
            }) {
            Ok(handle) => handle,
            Err(error) => {
                on_log(
                    "warning",
                    &format!("Could not start removable-drive refresh worker: {error}"),
                );
                return;
            }
        };
        {
            let mut state = lock(&self.state);
            if state.stopping {
                drop(state);
                self.wake.notify_all();
                let _ = worker_handle.join();
                return;
            }
            state.worker = Some(worker_handle);
        }

        let notify_target = Arc::clone(self);
        match MountWatcher::start(
            mounts_path,
            Arc::clone(operations.mount_generation()),
            move || notify_target.notify(),
        ) {
            Ok(watcher) => {
                let mut state = lock(&self.state);
                if state.stopping {
                    drop(state);
                    watcher.signal_stop();
                    let _ = watcher.stop_until(Instant::now() + Duration::from_secs(1));
                } else {
                    state.watcher = Some(watcher);
                }
            }
            Err(error) => {
                on_log(
                    "warning",
                    &format!("Could not watch /proc/self/mounts for removable drives: {error}"),
                );
            }
        }
    }
}

impl Drop for MountRefreshCoordinator {
    fn drop(&mut self) {
        self.signal_stop();
    }
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        os::unix::fs::PermissionsExt,
        sync::{Arc, Barrier},
        thread,
        time::{Duration, Instant},
    };

    use decky_plugin::Env;
    use serde_json::{Value, json};
    use tempfile::tempdir_in;

    use super::{BackendService, LOG_LIMIT, effective_debug_logging};

    #[test]
    fn loader_debug_request_survives_a_disabled_setting() {
        assert!(effective_debug_logging(false, Some("DEBUG")));
        assert!(effective_debug_logging(false, Some(" debug ")));
        assert!(effective_debug_logging(true, None));
        assert!(effective_debug_logging(true, Some("INFO")));
        assert!(!effective_debug_logging(false, Some("INFO")));
        assert!(!effective_debug_logging(false, None));
    }

    fn test_service() -> (tempfile::TempDir, Arc<BackendService>) {
        let directory = tempdir_in("/var/tmp/sdh_ludusavi").unwrap();
        let env = Env {
            plugin_settings_dir: directory.path().join("settings"),
            plugin_runtime_dir: directory.path().join("runtime"),
            ..Env::default()
        };
        let service = Arc::new(BackendService::new(&env).unwrap());
        (directory, service)
    }

    #[test]
    fn concurrent_service_instances_merge_settings_patches() {
        let directory = tempdir_in("/var/tmp/sdh_ludusavi").unwrap();
        let env = Env {
            plugin_settings_dir: directory.path().join("settings"),
            plugin_runtime_dir: directory.path().join("runtime"),
            ..Env::default()
        };
        let first = Arc::new(BackendService::new(&env).unwrap());
        let second = Arc::new(BackendService::new(&env).unwrap());
        let barrier = Arc::new(Barrier::new(3));
        let mut workers = Vec::new();
        for (service, name) in [(first, "First"), (second, "Second")] {
            let barrier = Arc::clone(&barrier);
            workers.push(thread::spawn(move || {
                barrier.wait();
                service
                    .update_settings(
                        json!({"kind":"game_sync","game_name":name,"enabled":false})
                            .as_object()
                            .unwrap(),
                    )
                    .unwrap();
            }));
        }
        barrier.wait();
        for worker in workers {
            worker.join().unwrap();
        }
        let saved: Value = serde_json::from_slice(
            &fs::read(env.plugin_settings_dir.join("settings.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(saved["sync_disabled_games"], json!(["First", "Second"]));
    }

    #[test]
    fn update_check_does_not_hold_settings_during_client_request() {
        let (_directory, mut service) = test_service();
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let release_rx = std::sync::Mutex::new(release_rx);
        Arc::get_mut(&mut service)
            .unwrap()
            .updater
            .set_test_list_releases(Arc::new(move || {
                entered_tx.send(()).unwrap();
                release_rx
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(3))
                    .unwrap();
            }));
        let checking = Arc::clone(&service);
        let (check_tx, check_rx) = std::sync::mpsc::channel();
        thread::spawn(move || {
            let _ = check_tx
                .send(checking.invoke("check_for_plugin_update", &[json!("0.5.0"), json!(true)]));
        });
        entered_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("update check did not reach client");
        let updating = Arc::clone(&service);
        let (update_tx, update_rx) = std::sync::mpsc::channel();
        thread::spawn(move || {
            let _ = update_tx.send(updating.invoke(
                "update_settings",
                &[json!({"kind":"selected_game","game_name":"Changed"})],
            ));
        });
        let updated = update_rx.recv_timeout(Duration::from_secs(1));
        release_tx.send(()).unwrap();
        assert_eq!(
            updated
                .expect("settings update blocked behind update check")
                .unwrap()["selected_game"],
            "Changed"
        );
        assert_eq!(
            check_rx
                .recv_timeout(Duration::from_secs(2))
                .expect("update check did not complete")
                .unwrap()["status"],
            "current"
        );
    }
    #[tokio::test]
    async fn list_backups_cancellation_returns_skipped_through_dispatch() {
        for include_game in [true, false] {
            let (_directory, service) = test_service();
            service
                .operations
                .prepare_cancelled_list_backups_test(include_game);
            assert_eq!(
                service.dispatch("list_backups", vec![json!("Hades")]).await,
                json!({"status":"skipped","reason":"cancelled"})
            );
            // A cancelled run leaves Ludusavi verified; it must not force rediscovery.
            assert_ne!(
                service.operations.get_ludusavi_command(),
                Value::Null,
                "cancellation discarded the verified Ludusavi client"
            );
        }
    }

    #[test]
    fn lifecycle_match_lazily_refreshes_an_empty_registry() {
        let (directory, service) = test_service();
        let config_path = directory.path().join("config.yaml");
        fs::write(&config_path, "fixture").unwrap();
        let flatpak = directory.path().join("flatpak");
        let script = r#"#!/bin/sh
case "$5" in
    backup) printf '%s\n' '{"games":{"Hades":{"files":{"save":{}},"decision":"Same","steamId":"300"}}}' ;;
    backups) printf '%s\n' '{"games":{"Hades":{"backups":[{"name":"latest"}]}}}' ;;
    restore) printf '%s\n' '{"games":{"Hades":{"change":"Same"}}}' ;;
    config)
        if [ "$6" = path ]; then
            printf '%s\n' '@CONFIG_PATH@'
        else
            printf '%s\n' '{"customGames":[]}'
        fi
        ;;
esac
"#
        .replace("@CONFIG_PATH@", &config_path.display().to_string());
        fs::write(&flatpak, script).unwrap();
        fs::set_permissions(&flatpak, fs::Permissions::from_mode(0o755)).unwrap();
        service.operations.use_ludusavi_test_command(flatpak);
        service
            .update_settings(
                json!({"kind":"auto_sync","enabled":true})
                    .as_object()
                    .unwrap(),
            )
            .unwrap();

        let result = service.check_game_start("Hades", Some("300")).unwrap();

        assert_eq!(
            result,
            json!({"status":"skipped","game":"Hades","reason":"local_current"})
        );
    }

    #[test]
    fn lifecycle_registry_refresh_failure_is_not_unmatched() {
        let (directory, service) = test_service();
        let flatpak = directory.path().join("flatpak");
        fs::write(&flatpak, "#!/bin/sh\nexit 7\n").unwrap();
        fs::set_permissions(&flatpak, fs::Permissions::from_mode(0o755)).unwrap();
        service.operations.use_ludusavi_test_command(flatpak);
        service
            .update_settings(
                json!({"kind":"auto_sync","enabled":true})
                    .as_object()
                    .unwrap(),
            )
            .unwrap();

        let error = service.check_game_start("Hades", None).unwrap_err();

        assert!(!error.is_empty());
    }

    #[test]
    fn lifecycle_registry_lock_failure_is_operation_running() {
        let (directory, service) = test_service();
        let flatpak = directory.path().join("flatpak");
        fs::write(&flatpak, "#!/bin/sh\nexit 7\n").unwrap();
        fs::set_permissions(&flatpak, fs::Permissions::from_mode(0o755)).unwrap();
        service.operations.use_ludusavi_test_command(flatpak);
        service
            .update_settings(
                json!({"kind":"auto_sync","enabled":true})
                    .as_object()
                    .unwrap(),
            )
            .unwrap();
        let _operation = service.operations.hold_operation_lock_for_test();

        assert_eq!(
            service.check_game_start("Hades", None).unwrap(),
            json!({"status":"skipped","game":"Hades","reason":"operation_running"})
        );
    }

    #[test]
    fn history_validation_drops_invalid_entries_and_derives_latest() {
        let valid = json!({"operation":"backup","trigger":"manual_backup","status":"backed_up","timestamp":"2026-01-01T00:00:00Z","reason":4});
        assert_eq!(
            super::valid_history_entry(&valid).unwrap()["reason"],
            Value::Null
        );
        for invalid in [
            json!(null),
            json!({"operation":"unknown","trigger":"manual_backup","status":"backed_up","timestamp":"x"}),
            json!({"operation":"backup","trigger":"unknown","status":"backed_up","timestamp":"x"}),
            json!({"operation":"backup","trigger":"manual_backup","status":"unknown","timestamp":"x"}),
            json!({"operation":"backup","trigger":"manual_backup","status":"backed_up","timestamp":1}),
        ] {
            assert!(super::valid_history_entry(&invalid).is_none(), "{invalid}");
        }
        let history = super::normalize_history(Some(&json!({
            "Hades": {
                "last_backup": {"operation":"backup","trigger":"manual_backup","status":"backed_up","timestamp":"2026-01-01T00:00:00Z"},
                "last_failure": {"operation":"restore","trigger":"manual_restore","status":"failed","timestamp":"2026-01-02T00:00:00Z"}
            },
            "Broken": "not a map"
        })));
        assert_eq!(history["Hades"]["last_operation"]["status"], "failed");
        assert!(history.get("Broken").is_none());
    }

    #[test]
    fn recent_logs_keep_the_newest_hundred_entries() {
        let (_directory, service) = test_service();
        for index in 0..105 {
            service.log("info", &format!("ring-{index}"), Some("frontend"), None);
        }
        let Value::Array(logs) = service.get_recent_logs() else {
            panic!("recent logs must be an array");
        };
        assert_eq!(logs.len(), LOG_LIMIT);
        assert_eq!(logs[0]["message"], "ring-5");
        assert_eq!(logs[99]["message"], "ring-104");
    }
    #[test]
    fn empty_game_sync_patch_does_not_write_or_log() {
        let (_directory, service) = test_service();
        let logs_before = service.get_recent_logs();
        let patch = json!({
            "kind": "game_sync",
            "game_name": "",
            "enabled": "invalid",
        });
        let settings = service.update_settings(patch.as_object().unwrap()).unwrap();

        assert_eq!(settings["sync_disabled_games"], json!([]));
        assert!(!service.settings_path.exists());
        assert_eq!(service.get_recent_logs(), logs_before);
    }

    #[test]
    fn update_settings_keeps_last_good_snapshot_after_read_failure() {
        let (_directory, service) = test_service();
        service
            .update_settings(
                json!({"kind": "selected_game", "game_name": "Keep this setting"})
                    .as_object()
                    .unwrap(),
            )
            .unwrap();

        fs::write(&service.settings_path, b"{ invalid json").unwrap();
        let updated = service
            .update_settings(
                json!({"kind": "auto_sync", "enabled": true})
                    .as_object()
                    .unwrap(),
            )
            .unwrap();

        assert_eq!(updated["selected_game"], "Keep this setting");
        let persisted: Value =
            serde_json::from_slice(&fs::read(&service.settings_path).unwrap()).unwrap();
        assert_eq!(persisted["selected_game"], "Keep this setting");
    }

    #[test]
    fn set_shortcut_id_does_not_replace_unreadable_cache() {
        let (_directory, service) = test_service();
        service.set_shortcut_id(123).unwrap();
        fs::write(&service.cache_path, b"{ invalid json").unwrap();

        let unreadable_cache = fs::read(&service.cache_path).unwrap();
        assert!(service.set_shortcut_id(456).is_err());
        assert_eq!(fs::read(&service.cache_path).unwrap(), unreadable_cache);
    }

    #[tokio::test]
    async fn failed_launch_gate_reason_reaches_view_logs() {
        let (_directory, service) = test_service();
        let result = service.dispatch("pause_game_process", vec![json!(1)]).await;
        assert_eq!(result["status"], "failed");
        let Value::Array(logs) = service.get_recent_logs() else {
            panic!("recent logs must be an array");
        };
        let entry = logs
            .iter()
            .find(|entry| entry["operation"] == "launch_gate")
            .expect("gate failure must be in the in-app log");
        assert_eq!(entry["level"], "warning");
        assert_eq!(
            entry["message"],
            "Launch gate unavailable for PID 1: PID is outside the safe process range"
        );
    }

    #[tokio::test]
    async fn dispatcher_errors_use_getter_fallbacks() {
        let (_directory, service) = test_service();
        assert_eq!(
            service.dispatch("get_recent_logs", vec![Value::Null]).await,
            json!([])
        );
        assert_eq!(
            service
                .dispatch("get_operation_status", vec![Value::Null])
                .await,
            json!({
                "is_running": false,
                "name": null,
                "game_name": null,
                "last_result": null,
                "last_error": null,
            })
        );
        assert_eq!(
            service
                .dispatch("get_ludusavi_launcher_shortcut_id", vec![Value::Null])
                .await,
            json!(-1)
        );
        assert_eq!(service.dispatch("log", Vec::new()).await, Value::Null);
        assert_eq!(
            BackendService::unavailable_reply("get_recent_logs"),
            json!([])
        );
        assert_eq!(
            BackendService::unavailable_reply("get_operation_status"),
            json!({
                "is_running": false,
                "name": null,
                "game_name": null,
                "last_result": null,
                "last_error": null,
            })
        );
        assert_eq!(
            BackendService::unavailable_reply("get_ludusavi_launcher_shortcut_id"),
            json!(-1)
        );
        assert_eq!(BackendService::unavailable_reply("log"), Value::Null);
    }

    #[tokio::test]
    async fn unloading_uses_getter_fallbacks() {
        let (_directory, service) = test_service();
        assert!(service.shutdown().await);
        assert_eq!(
            service.dispatch("get_recent_logs", Vec::new()).await,
            json!([])
        );
        assert_eq!(
            service.dispatch("get_operation_status", Vec::new()).await,
            super::idle_operation_status()
        );
        assert_eq!(
            service
                .dispatch("get_ludusavi_launcher_shortcut_id", Vec::new())
                .await,
            json!(-1)
        );
        assert_eq!(service.dispatch("log", Vec::new()).await, Value::Null);
    }

    #[tokio::test]
    async fn admission_rejects_calls_after_shutdown_begins() {
        let (_directory, service) = test_service();
        assert!(service.shutdown().await);
        assert_eq!(
            service.dispatch("get_settings", Vec::new()).await,
            json!({
                "status": "skipped",
                "reason": "unloading",
                "message": "Plugin unload is in progress.",
            })
        );
    }

    #[tokio::test]
    async fn shutdown_waits_for_tracked_calls() {
        let tracker = Arc::new(super::CallTracker::default());
        let call = tracker.enter().unwrap();
        tracker.stop_admission();
        assert!(tracker.enter().is_none());
        let waiting = tokio::spawn({
            let tracker = Arc::clone(&tracker);
            async move {
                tracker
                    .wait_for_drain_until(tokio::time::Instant::now() + Duration::from_secs(1))
                    .await
            }
        });
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert!(!waiting.is_finished());
        drop(call);
        assert!(waiting.await.unwrap());
    }
    #[tokio::test]
    async fn shutdown_keeps_the_tokio_runtime_responsive_during_watchdog_cleanup() {
        let (_directory, service) = test_service();
        let barrier = Arc::new(Barrier::new(2));
        let hook_barrier = Arc::clone(&barrier);
        service.watchdog.set_stop_hook(Arc::new(move || {
            hook_barrier.wait();
        }));
        let release_barrier = Arc::clone(&barrier);
        let releaser = thread::spawn(move || {
            thread::sleep(Duration::from_millis(150));
            release_barrier.wait();
        });
        let started = Instant::now();
        let (shutdown_ok, heartbeat_elapsed) = tokio::join!(service.shutdown(), async {
            tokio::time::sleep(Duration::from_millis(10)).await;
            started.elapsed()
        });
        releaser.join().unwrap();
        assert!(shutdown_ok);
        assert!(
            heartbeat_elapsed < Duration::from_millis(100),
            "watchdog cleanup blocked the async runtime for {heartbeat_elapsed:?}"
        );
    }
    #[tokio::test]
    async fn shutdown_deadline_reports_retained_gates_without_blocking_runtime() {
        let (_directory, service) = test_service();
        let barrier = Arc::new(Barrier::new(2));
        let hook_barrier = Arc::clone(&barrier);
        service.watchdog.set_stop_hook(Arc::new(move || {
            hook_barrier.wait();
        }));
        let release_barrier = Arc::clone(&barrier);
        let releaser = thread::spawn(move || {
            thread::sleep(Duration::from_millis(150));
            release_barrier.wait();
        });
        let started = Instant::now();
        let deadline = started + Duration::from_millis(30);
        let (shutdown_ok, heartbeat_elapsed) =
            tokio::join!(service.shutdown_until(deadline), async {
                tokio::time::sleep(Duration::from_millis(10)).await;
                started.elapsed()
            });
        releaser.join().unwrap();
        assert!(!shutdown_ok);
        assert!(
            heartbeat_elapsed < Duration::from_millis(100),
            "shutdown deadline blocked the async runtime for {heartbeat_elapsed:?}"
        );
        assert!(
            service
                .get_recent_logs()
                .to_string()
                .contains("retained_gate=true"),
            "shutdown deadline was not reported as retaining launch gates"
        );
    }

    fn write_mount_test_ludusavi(
        directory: &std::path::Path,
        preview_body: &str,
    ) -> (std::path::PathBuf, std::path::PathBuf) {
        let config_path = directory.join("config.yaml");
        fs::write(&config_path, "backup: {}\n").unwrap();
        let call_log = directory.join("calls.log");
        let flatpak = directory.join("flatpak");
        let script = format!(
            r#"#!/bin/sh
printf '%s\n' "$*" >> "{log}"
case "$5" in
  --version) echo "ludusavi 0.31.0" ;;
  config)
    if [ "$6" = path ]; then
      printf '%s\n' "{config}"
    else
      printf '%s\n' '{{"customGames":[]}}'
    fi
    ;;
  backup)
    {preview_body}
    ;;
  backups)
    printf '%s\n' '{{"games":{{"Hades":{{"backups":[{{"name":"b1"}}]}}}}}}'
    ;;
  *) exit 2 ;;
esac
"#,
            log = call_log.display(),
            config = config_path.display(),
        );
        fs::write(&flatpak, script).unwrap();
        fs::set_permissions(&flatpak, fs::Permissions::from_mode(0o755)).unwrap();
        (flatpak, call_log)
    }

    fn count_preview_invocations(call_log: &std::path::Path) -> usize {
        fs::read_to_string(call_log)
            .unwrap_or_default()
            .lines()
            .filter(|line| line.contains("backup --preview"))
            .count()
    }

    fn start_test_mount_worker(
        service: &Arc<BackendService>,
        mounts_path: &std::path::Path,
        debounce: Duration,
        retry_interval: Duration,
    ) -> Arc<std::sync::Mutex<Vec<Value>>> {
        let emitted = Arc::new(std::sync::Mutex::new(Vec::new()));
        let emit_sink = Arc::clone(&emitted);
        let weak = Arc::downgrade(service);
        service.mount_refresh.start(
            mounts_path,
            Arc::clone(&service.operations),
            debounce,
            retry_interval,
            Arc::new(move |payload| {
                emit_sink.lock().unwrap().push(payload);
            }),
            Arc::new(move |level, message| {
                if let Some(service) = weak.upgrade() {
                    service.log(level, message, Some("refresh"), None);
                }
            }),
        );
        emitted
    }

    #[test]
    fn mount_worker_retries_after_lock_contention_and_emits_tracking_changed() {
        let (directory, service) = test_service();
        let (flatpak, call_log) = write_mount_test_ludusavi(
            directory.path(),
            r#"printf '%s\n' '{"games":{"Hades":{"files":{"save":{}},"decision":"Same","steamId":"300"}}}'"#,
        );
        service.operations.use_ludusavi_test_command(flatpak);
        let emitted = start_test_mount_worker(
            &service,
            std::path::Path::new("/proc/self/mounts"),
            Duration::from_millis(20),
            Duration::from_millis(20),
        );

        let guard = service.operations.hold_operation_lock_for_test();
        service.operations.mount_generation().record_change(true);
        service.mount_refresh.notify();
        thread::sleep(Duration::from_millis(80));
        assert_eq!(count_preview_invocations(&call_log), 0);
        assert!(emitted.lock().unwrap().is_empty());

        drop(guard);
        let deadline = Instant::now() + Duration::from_secs(2);
        while emitted.lock().unwrap().is_empty() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(count_preview_invocations(&call_log), 1);
        let events = emitted.lock().unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["games"][0]["name"], "Hades");
        assert_eq!(events[0]["dependency_error"], json!(null));
        assert_eq!(service.operations.seen_mount_generation(), 1);
        assert!(
            service
                .mount_refresh
                .join_until(Instant::now() + Duration::from_secs(1))
        );
    }

    #[test]
    fn mount_worker_stops_retrying_on_non_contention_failure_and_leaves_cache_stale() {
        let (directory, service) = test_service();
        let (flatpak, call_log) = write_mount_test_ludusavi(directory.path(), "exit 1");
        service.operations.use_ludusavi_test_command(flatpak);
        let emitted = start_test_mount_worker(
            &service,
            std::path::Path::new("/proc/self/mounts"),
            Duration::from_millis(20),
            Duration::from_millis(20),
        );

        service.operations.mount_generation().record_change(true);
        service.mount_refresh.notify();
        let deadline = Instant::now() + Duration::from_secs(2);
        while count_preview_invocations(&call_log) == 0 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        thread::sleep(Duration::from_millis(120));
        assert_eq!(
            count_preview_invocations(&call_log),
            1,
            "non-contention failure must not retry"
        );
        assert!(emitted.lock().unwrap().is_empty());
        assert_eq!(service.operations.seen_mount_generation(), 0);
        assert!(
            service
                .get_recent_logs()
                .to_string()
                .contains("Removable-drive refresh failed")
        );
        assert!(
            service
                .mount_refresh
                .join_until(Instant::now() + Duration::from_secs(1))
        );
    }

    #[test]
    fn mount_worker_runs_single_scan_for_zero_detected_games() {
        let (directory, service) = test_service();
        let (flatpak, call_log) =
            write_mount_test_ludusavi(directory.path(), r#"printf '%s\n' '{"games":{}}'"#);
        service.operations.use_ludusavi_test_command(flatpak);
        let emitted = start_test_mount_worker(
            &service,
            std::path::Path::new("/proc/self/mounts"),
            Duration::from_millis(20),
            Duration::from_millis(20),
        );

        service.operations.mount_generation().record_change(true);
        service.mount_refresh.notify();
        let deadline = Instant::now() + Duration::from_secs(2);
        while emitted.lock().unwrap().is_empty() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        thread::sleep(Duration::from_millis(100));
        assert_eq!(count_preview_invocations(&call_log), 1);
        assert_eq!(emitted.lock().unwrap().len(), 1);
        assert_eq!(emitted.lock().unwrap()[0]["games"], json!([]));
        assert_eq!(service.operations.seen_mount_generation(), 1);
        assert!(
            service
                .mount_refresh
                .join_until(Instant::now() + Duration::from_secs(1))
        );
    }

    #[test]
    fn mount_removal_does_not_wake_worker_and_leaves_cache_stale() {
        let (directory, service) = test_service();
        let (flatpak, call_log) = write_mount_test_ludusavi(
            directory.path(),
            r#"printf '%s\n' '{"games":{"Hades":{"files":{"save":{}},"decision":"Same","steamId":"300"}}}'"#,
        );
        service.operations.use_ludusavi_test_command(flatpak);
        service.operations.refresh_games(false, Some("300"));
        assert_eq!(count_preview_invocations(&call_log), 1);
        let emitted = start_test_mount_worker(
            &service,
            std::path::Path::new("/proc/self/mounts"),
            Duration::from_millis(20),
            Duration::from_millis(20),
        );

        service.operations.mount_generation().record_change(false);
        service.mount_refresh.notify();
        thread::sleep(Duration::from_millis(100));
        assert_eq!(count_preview_invocations(&call_log), 1);
        assert!(emitted.lock().unwrap().is_empty());
        assert!(!service.operations.is_game_cache_current(Some("300")));
        assert!(
            service
                .mount_refresh
                .join_until(Instant::now() + Duration::from_secs(1))
        );
    }

    #[test]
    fn mount_worker_rescans_on_mid_scan_add_but_not_mid_scan_removal() {
        let (directory, service) = test_service();
        let scan1_entered = directory.path().join("scan1.entered");
        let scan1_release = directory.path().join("scan1.release");
        let scan2_entered = directory.path().join("scan2.entered");
        let scan2_release = directory.path().join("scan2.release");
        let preview_body = format!(
            r#"
if [ ! -f "{s1e}" ]; then
  : > "{s1e}"
  i=0
  while [ ! -f "{s1r}" ] && [ "$i" -lt 300 ]; do sleep 0.01; i=$((i + 1)); done
elif [ ! -f "{s2e}" ]; then
  : > "{s2e}"
  i=0
  while [ ! -f "{s2r}" ] && [ "$i" -lt 300 ]; do sleep 0.01; i=$((i + 1)); done
fi
printf '%s\n' '{{"games":{{"Hades":{{"files":{{"save":{{}}}},"decision":"Same","steamId":"300"}}}}}}'
"#,
            s1e = scan1_entered.display(),
            s1r = scan1_release.display(),
            s2e = scan2_entered.display(),
            s2r = scan2_release.display(),
        );
        let (flatpak, call_log) = write_mount_test_ludusavi(directory.path(), &preview_body);
        service.operations.use_ludusavi_test_command(flatpak);
        let emitted = start_test_mount_worker(
            &service,
            std::path::Path::new("/proc/self/mounts"),
            Duration::from_millis(20),
            Duration::from_millis(20),
        );

        // First mount add starts scan 1.
        service.operations.mount_generation().record_change(true);
        service.mount_refresh.notify();
        let deadline = Instant::now() + Duration::from_secs(2);
        while !scan1_entered.exists() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(scan1_entered.exists());

        // Mid-scan ADD must trigger a follow-up scan 2.
        service.operations.mount_generation().record_change(true);
        service.mount_refresh.notify();
        fs::write(&scan1_release, b"go").unwrap();

        let deadline = Instant::now() + Duration::from_secs(2);
        while !scan2_entered.exists() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(
            scan2_entered.exists(),
            "mid-scan add did not trigger scan 2"
        );

        // Mid-scan REMOVAL must NOT trigger a scan 3, while leaving cache stale.
        service.operations.mount_generation().record_change(false);
        fs::write(&scan2_release, b"go").unwrap();

        let deadline = Instant::now() + Duration::from_secs(2);
        while emitted.lock().unwrap().len() < 2 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        thread::sleep(Duration::from_millis(100));
        assert_eq!(count_preview_invocations(&call_log), 2);
        assert_eq!(emitted.lock().unwrap().len(), 2);
        assert_eq!(service.operations.seen_mount_generation(), 2);
        assert_eq!(service.operations.mount_generation().current(), 3);
        assert!(!service.operations.is_game_cache_current(Some("300")));
        assert!(
            service
                .mount_refresh
                .join_until(Instant::now() + Duration::from_secs(1))
        );
    }

    #[tokio::test]
    async fn shutdown_wakes_mount_worker_blocked_in_retry_wait() {
        let (directory, service) = test_service();
        let (flatpak, _) =
            write_mount_test_ludusavi(directory.path(), r#"printf '%s\n' '{"games":{}}'"#);
        service.operations.use_ludusavi_test_command(flatpak);
        let _emitted = start_test_mount_worker(
            &service,
            std::path::Path::new("/proc/self/mounts"),
            Duration::from_millis(10),
            Duration::from_secs(10),
        );
        assert!(super::lock(&service.mount_refresh.state).worker.is_some());
        let (locked_tx, locked_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let lock_ops = Arc::clone(&service.operations);
        let holder = thread::spawn(move || {
            let _guard = lock_ops.hold_operation_lock_for_test();
            locked_tx.send(()).unwrap();
            let _ = release_rx.recv_timeout(Duration::from_secs(5));
        });
        locked_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        service.operations.mount_generation().record_change(true);
        service.mount_refresh.notify();
        tokio::time::sleep(Duration::from_millis(50)).await;

        let started = Instant::now();
        assert!(service.shutdown().await);
        let _ = release_tx.send(());
        holder.join().unwrap();
        assert!(super::lock(&service.mount_refresh.state).worker.is_none());
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "shutdown waited on retry backoff: {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn missing_mounts_file_logs_warning_without_failing_startup() {
        let (_directory, service) = test_service();
        let _emitted = start_test_mount_worker(
            &service,
            std::path::Path::new("/nonexistent/sdh-ludusavi-mounts"),
            Duration::from_millis(20),
            Duration::from_millis(20),
        );
        assert!(
            service
                .get_recent_logs()
                .to_string()
                .contains("Could not watch /proc/self/mounts")
        );
        assert!(
            service
                .mount_refresh
                .join_until(Instant::now() + Duration::from_secs(1))
        );
    }
}
