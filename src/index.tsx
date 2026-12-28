import { showModal } from "@decky/ui";
import { addEventListener, definePlugin, removeEventListener, toaster } from "@decky/api";
import { FaExclamationTriangle } from "react-icons/fa";
import type { ReactNode } from "react";

import {
  backupGameOnExitCall,
  checkGameExitCall,
  checkGameStartCall,
  consumeThemeRefreshNeededCall,
  getNativeStatusClassesCall,
  checkForPluginUpdateCall,
  getGameHistoryCall,
  getSettings,
  getUpdateCheckContextCall,
  markUpdateNotifiedCall,
  pauseGameProcessCall,
  resolveGameStartConflictCall,
  restoreGameOnStartCall,
  resumeGameProcessCall,
  renewGameProcessPauseCall,
  startSyncthingActivityWatchCall,
  getSyncthingActivityCall,
  stopSyncthingActivityWatchCall,
  refreshGamesCall
} from "./api/ludusaviRpc";

import {
  NotificationCategory,
  ConflictResolution,
  LifecycleCheckResult,
  RefreshResult,
  RpcStatus,
} from "./types";
import { ConflictResolutionModal } from "./components/modals/ConflictResolutionModal";
import {
  LudusaviContent
} from "./components/qam/LudusaviContent";
import { resolveAppliedSelection } from "./components/qam/refreshSelection";
import { createGameLifecycleController } from "./controllers/gameLifecycleController";
import { isRpcStatus } from "./utils/rpc";
import { getInstalledAppIdsString } from "./utils/steam";
import { log, logUiEvent } from "./utils/logging";
import {
  LudusaviStateProvider,
  LudusaviStateStore,
  createLudusaviStateStore
} from "./state/ludusaviState";

import { createPluginRuntime } from "./runtime/pluginRuntime";
import { resetCssLoaderThemes, startCssLoaderThemeRefresh } from "./runtime/cssLoaderThemeRefresh";
import { createStartupHydration } from "./runtime/startupHydration";
import { createUpdatePoller } from "./runtime/updatePoller";
import { hasAllSteamStatusClasses, setTranslatedGameDetailsStatusClasses } from "./surfaces/gameDetailsStatusClasses";


async function syncGlobalHistory(store: LudusaviStateStore) {
  try {
    const historyRes = await getGameHistoryCall();
    if (!isRpcStatus(historyRes)) {
      store.setGameHistory(historyRes);
    }
  } catch (err) {
    log("error", `Failed to sync global history: ${err}`);
  }
}

function PluginIcon() {
  return (
    <svg
      viewBox="0 0 1536 1536"
      role="img"
      aria-label="SDH-Ludusavi"
      fill="currentColor"
      width="1em"
      height="1em"
      style={{ display: "block" }}
    >
      <circle cx="191" cy="192" r="71" />
      <circle cx="192" cy="478" r="71" />
      <rect x="120" y="708" width="144" height="707" rx="72" ry="72" />
      <rect x="120" y="1265" width="1332" height="150" rx="75" ry="75" />
      <path
        fillRule="evenodd"
        clipRule="evenodd"
        d="M496 216H1256C1304.6 216 1344 255.4 1344 304V1064C1344 1112.6 1304.6 1152 1256 1152H496C447.4 1152 408 1112.6 408 1064V304C408 255.4 447.4 216 496 216ZM552 360V1008H1200V360H552Z"
      />
      <circle cx="719" cy="527" r="71" />
      <circle cx="1031" cy="528" r="71" />
      <circle cx="719" cy="840" r="71" />
      <circle cx="1031" cy="840" r="71" />
    </svg>
  );
}

function showConflictResolutionModal(
  conflict: LifecycleCheckResult
): Promise<ConflictResolution | null> {
  return new Promise((resolve) => {
    let settled = false;
    const settle = (resolution: ConflictResolution | null) => {
      if (settled) {
        return;
      }
      settled = true;
      resolve(resolution);
    };
    showModal(
      <ConflictResolutionModal
        conflict={conflict}
        onChoose={(resolution) => settle(resolution)}
        onDismiss={() => settle(null)}
      />
    );
  });
}

function notify(
  store: LudusaviStateStore,
  category: NotificationCategory,
  title: string,
  body: string,
  logo?: ReactNode
) {
  log("debug", `notify call: category=${category}, title=${title}, body=${body}`, "autosync_status");
  if (!store.shouldShowNotification(category)) {
    log("debug", "notify skipped: disabled by settings", "autosync_status");
    return;
  }
  try {
    const toastObj = {
      title,
      body,
      duration: 3000,
      ...(logo ? { logo } : {})
    };
    toaster.toast(toastObj);
    log("debug", "notify successful: toast dispatched", "autosync_status");
  } catch (err) {
    log("error", `notify failed: ${err}`, "autosync_status");
  }
}


function logRpcStatus(result: RpcStatus, operation: string) {
  const level = result.status === "failed" ? "error" : "warning";
  const reason = result.reason ? ` (${result.reason})` : "";
  const message = result.message ?? `${operation} ${result.status}${reason}`;
  log(level, message, operation);
}

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isValidRefreshResult(payload: unknown): payload is RefreshResult {
  if (!isPlainRecord(payload)) {
    return false;
  }
  if (!Array.isArray(payload.games)) {
    return false;
  }
  for (const game of payload.games) {
    if (!isPlainRecord(game) || typeof game.name !== "string") {
      return false;
    }
  }
  if (payload.aliases !== undefined && !isPlainRecord(payload.aliases)) {
    return false;
  }
  if (payload.history !== undefined && !isPlainRecord(payload.history)) {
    return false;
  }
  return (
    payload.dependency_error === null
    || payload.dependency_error === undefined
    || typeof payload.dependency_error === "string"
  );
}

const dropdownStyleEl = document.createElement("style");
dropdownStyleEl.textContent = `
  /*
   * Temporary SteamOS workaround for the QAM dropdown long-name regression.
   * Scoped to prevent broad wildcard descendant side effects on Decky icons.
   * This workaround should be removed via git revert 9b3f9022319c8f628c2a78927f464bbb8d7bfb56 when SteamOS no longer requires it.
   */
  .sdh-ludusavi-game-dropdown {
    width: 100%;
    max-width: 100% !important;
    min-width: 0 !important;
  }
  .sdh-ludusavi-game-dropdown button {
    max-width: 100% !important;
    width: 100% !important;
    min-width: 0 !important;
  }
  .sdh-ludusavi-game-dropdown [class*="DropdownField" i],
  .sdh-ludusavi-game-dropdown [class*="DropdownControl" i],
  .sdh-ludusavi-game-dropdown [class*="DropdownButton" i],
  .sdh-ludusavi-game-dropdown [class*="DropdownMenu" i],
  .sdh-ludusavi-game-dropdown [class*="dropdown" i],
  .sdh-ludusavi-game-dropdown [class*="button" i],
  .sdh-ludusavi-game-dropdown [focusable="true"],
  .sdh-ludusavi-game-dropdown [role="button"],
  .sdh-ludusavi-game-dropdown div {
    max-width: 100% !important;
    min-width: 0 !important;
  }
  .sdh-ludusavi-game-dropdown [class*="DropdownField" i],
  .sdh-ludusavi-game-dropdown [class*="DropdownControl" i],
  .sdh-ludusavi-game-dropdown [class*="DropdownButton" i],
  .sdh-ludusavi-game-dropdown [class*="DropdownMenu" i],
  .sdh-ludusavi-game-dropdown [class*="dropdown" i],
  .sdh-ludusavi-game-dropdown [class*="button" i],
  .sdh-ludusavi-game-dropdown [focusable="true"],
  .sdh-ludusavi-game-dropdown [role="button"] {
    width: 100% !important;
  }
  .sdh-ludusavi-game-dropdown-value {
    overflow: hidden !important;
    text-overflow: ellipsis !important;
    white-space: nowrap !important;
    display: inline-block !important;
  }
  .sdh-ludusavi-game-dropdown svg,
  .sdh-ludusavi-game-dropdown [class*="icon" i],
  .sdh-ludusavi-game-dropdown [class*="chevron" i],
  .sdh-ludusavi-game-dropdown [class*="arrow" i] {
    flex-shrink: 0 !important;
    min-width: fit-content !important;
    max-width: none !important;
  }
`;




export default definePlugin(() => {
  logUiEvent("plugin_initializing", {}, "info");

  if (!dropdownStyleEl.parentNode) {
    document.head.appendChild(dropdownStyleEl);
    logUiEvent("qam_styles_attached");
  }
  if (!hasAllSteamStatusClasses()) {
    void getNativeStatusClassesCall()
      .then((classes) => setTranslatedGameDetailsStatusClasses(classes))
      .catch(() => undefined);
  }

  const ludusaviStore = createLudusaviStateStore();
  const runtime = createPluginRuntime(ludusaviStore);
  const startupHydration = createStartupHydration({
    fetchSettings: getSettings,
    fetchTracking: async () => {
      const installedAppIds = await getInstalledAppIdsString();
      return refreshGamesCall(false, installedAppIds);
    },
    getStoredSettings: () => ludusaviStore.getSnapshot().settings,
    isRpcStatus,
    applySettings: (settings) => runtime.settings.applySettings(ludusaviStore, settings),
    hydrateDisplayedGame: (gameName) => ludusaviStore.hydrateDisplayedGame(gameName),
    applyTracking: (result) => {
      if (ludusaviStore.getSnapshot().trackingRevision > 0) {
        return;
      }
      ludusaviStore.applyRefreshResult(result);
      const snapshot = ludusaviStore.getSnapshot();
      if (snapshot.selectedGame === "") {
        const selection = resolveAppliedSelection({
          games: result.games,
          preferredGame: snapshot.settings?.selected_game,
          liveSelection: snapshot.selectedGame,
        });
        if (selection.game !== "") {
          ludusaviStore.setDisplayedGame(selection.game);
        }
      }
    },
    markTrackingFailed: () => {
      if (ludusaviStore.getSnapshot().trackingRevision > 0) {
        return;
      }
      ludusaviStore.markTrackingFailed();
    },
    logRpcStatus,
    logUiEvent,
    logError: (message) => log("error", message),
  });
  const trackingChangedListener = addEventListener<[unknown]>(
    "tracking_changed",
    (payload) => {
      if (!isValidRefreshResult(payload)) {
        log("warning", "Ignored malformed tracking_changed event payload", "refresh");
        return;
      }
      if (typeof payload.dependency_error === "string" && payload.dependency_error.length > 0) {
        log(
          "warning",
          `Ignored tracking_changed payload with dependency_error: ${payload.dependency_error}`,
          "refresh",
        );
        return;
      }
      ludusaviStore.applyRefreshResult(payload);
      const snapshot = ludusaviStore.getSnapshot();
      const selection = resolveAppliedSelection({
        games: payload.games,
        preferredGame: snapshot.settings?.selected_game,
        liveSelection: snapshot.selectedGame,
      });
      if (selection.game !== snapshot.selectedGame) {
        ludusaviStore.setDisplayedGame(selection.game);
      }
    },
  );
  const cssLoaderThemeRefresh = startCssLoaderThemeRefresh({
    consumeChange: consumeThemeRefreshNeededCall,
    resetThemes: resetCssLoaderThemes,
    warn: (message) => log("warning", message, "theme"),
  });
  const lifecycleStateReady = startupHydration.ready;
  const lifecycleController = createGameLifecycleController({
    store: ludusaviStore,
    rpc: {
      checkGameStart: checkGameStartCall,
      restoreGameOnStart: restoreGameOnStartCall,
      resolveGameStartConflict: resolveGameStartConflictCall,
      checkGameExit: checkGameExitCall,
      backupGameOnExit: backupGameOnExitCall,
      pauseGameProcess: pauseGameProcessCall,
      resumeGameProcess: resumeGameProcessCall,
      renewGameProcessPause: renewGameProcessPauseCall,
      startSyncthingActivityWatch: startSyncthingActivityWatchCall,
      getSyncthingActivity: getSyncthingActivityCall,
      stopSyncthingActivityWatch: stopSyncthingActivityWatchCall
    },
    statusSurface: runtime.statusSurface,
    resolveConflict: showConflictResolutionModal,
    notifyFailure: (title, body) => {
      notify(ludusaviStore, "failures_errors", title, body, <FaExclamationTriangle />);
    },
    syncGlobalHistory: () => syncGlobalHistory(ludusaviStore),
    ensureStateReady: () => lifecycleStateReady
  });
  const updatePoller = createUpdatePoller({
    getUpdateCheckContext: getUpdateCheckContextCall,
    checkForUpdate: checkForPluginUpdateCall,
    markUpdateNotified: markUpdateNotifiedCall,
    notify: (title, body) => notify(
      ludusaviStore,
      "update_available",
      title,
      body
    ),
    log,
  });
  lifecycleController.start();
  updatePoller.start();

  return {
    name: "SDH-Ludusavi",
    titleView: <div className="sdh-ludusavi-title">SDH-Ludusavi</div>,
    content: (
      <LudusaviStateProvider store={ludusaviStore}>
        <LudusaviContent
          runtime={runtime}
          dropdownCssText={dropdownStyleEl.textContent}
          notify={notify}
          isRpcStatus={isRpcStatus}
          logRpcStatus={logRpcStatus}
        />
      </LudusaviStateProvider>
    ),
    icon: <PluginIcon />,
    alwaysRender: true,
    onDismount() {
      logUiEvent("plugin_dismounting", {}, "info");
      removeEventListener("tracking_changed", trackingChangedListener);
      startupHydration.dispose();
      cssLoaderThemeRefresh.dispose();
      updatePoller.dispose();

      let cleanupComplete = false;
      const finishCleanup = () => {
        if (cleanupComplete) {
          return;
        }
        cleanupComplete = true;

        if (dropdownStyleEl.parentNode) {
          dropdownStyleEl.parentNode.removeChild(dropdownStyleEl);
        }

        runtime.dispose();
        logUiEvent("plugin_dismounted", {}, "info");
      };
      const timeout = globalThis.setTimeout(() => {
        log("warning", "Timed out waiting 2000 ms for lifecycle lease release during plugin dismount.");
        finishCleanup();
      }, 2000);

      void lifecycleController.dispose().then(
        () => {
          globalThis.clearTimeout(timeout);
          finishCleanup();
        },
        (error) => {
          globalThis.clearTimeout(timeout);
          log("error", `Lifecycle lease release failed during plugin dismount: ${error}`);
          finishCleanup();
        },
      );
    },
  };
});
