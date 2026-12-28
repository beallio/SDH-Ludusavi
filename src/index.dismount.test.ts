import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

type PluginDefinition = {
  onDismount(): void;
};

type PluginFactory = () => PluginDefinition;

type StyleElementFake = {
  textContent: string | null;
  parentNode: HeadFake | null;
};

type HeadFake = {
  appendChild(node: StyleElementFake): StyleElementFake;
  removeChild(node: StyleElementFake): StyleElementFake;
};

type EventListener = (...args: unknown[]) => void;

const mocks = vi.hoisted(() => ({
  pluginFactory: undefined as PluginFactory | undefined,
  addEventListener: vi.fn((event: string, listener: EventListener) => {
    mocks.eventListeners.set(event, listener);
    return listener;
  }),
  removeEventListener: vi.fn(),
  eventListeners: new Map<string, EventListener>(),
  toasterToast: vi.fn(),
  refreshGamesCall: vi.fn(),
  startupHydrationDeps: undefined as
    | {
        applyTracking(result: unknown): void;
        markTrackingFailed(): void;
      }
    | undefined,
  storeState: {
    settings: null as { selected_game: string } | null,
    selectedGame: "",
    trackingRevision: 0,
  },
  store: {
    applyRefreshResult: vi.fn(() => {
      mocks.storeState.trackingRevision += 1;
    }),
    getSnapshot: vi.fn(() => ({ ...mocks.storeState })),
    hydrateDisplayedGame: vi.fn(),
    markTrackingFailed: vi.fn(),
    setDisplayedGame: vi.fn((game: string) => {
      mocks.storeState.selectedGame = game;
    }),
  },
  lifecycleController: {
    dispose: vi.fn<() => Promise<void>>(),
    start: vi.fn(),
  },
  runtime: {
    dispose: vi.fn(),
    settings: { applySettings: vi.fn() },
    statusSurface: {},
  },
  startupHydration: { dispose: vi.fn(), ready: Promise.resolve() },
  updatePoller: { dispose: vi.fn(), start: vi.fn() },
  getNativeStatusClasses: vi.fn().mockResolvedValue({}),
  playSectionClasses: {} as Record<string, string | undefined>,
  log: vi.fn(),
  logUiEvent: vi.fn(),
}));

vi.mock("@decky/api", () => ({
  addEventListener: mocks.addEventListener,
  removeEventListener: mocks.removeEventListener,
  definePlugin: (factory: PluginFactory) => {
    mocks.pluginFactory = factory;
    return {};
  },
  toaster: { toast: mocks.toasterToast },
}));

vi.mock("@decky/ui", () => ({
  showModal: vi.fn(),
  playSectionClasses: mocks.playSectionClasses,
  basicAppDetailsSectionStylerClasses: { PlaySection: "play-section" },
}));
vi.mock("react-icons/fa", () => ({ FaExclamationTriangle: () => null }));
vi.mock("react/jsx-runtime", () => ({ jsx: vi.fn(), jsxs: vi.fn(), Fragment: Symbol("Fragment") }));

vi.mock("./api/ludusaviRpc", () => ({
  backupGameOnExitCall: vi.fn(),
  checkForPluginUpdateCall: vi.fn(),
  checkGameExitCall: vi.fn(),
  checkGameStartCall: vi.fn(),
  consumeThemeRefreshNeededCall: vi.fn().mockResolvedValue(false),
  getGameHistoryCall: vi.fn(),
  getNativeStatusClassesCall: mocks.getNativeStatusClasses,
  getSettings: vi.fn(),
  getSyncthingActivityCall: vi.fn(),
  getUpdateCheckContextCall: vi.fn(),
  markUpdateNotifiedCall: vi.fn(),
  pauseGameProcessCall: vi.fn(),
  refreshGamesCall: mocks.refreshGamesCall,
  renewGameProcessPauseCall: vi.fn(),
  resolveGameStartConflictCall: vi.fn(),
  restoreGameOnStartCall: vi.fn(),
  resumeGameProcessCall: vi.fn(),
  startSyncthingActivityWatchCall: vi.fn(),
  stopSyncthingActivityWatchCall: vi.fn(),
}));
vi.mock("./components/qam/LudusaviContent", () => ({ LudusaviContent: () => null }));
vi.mock("./controllers/gameLifecycleController", () => ({
  createGameLifecycleController: () => mocks.lifecycleController,
}));
vi.mock("./runtime/pluginRuntime", () => ({ createPluginRuntime: () => mocks.runtime }));
vi.mock("./runtime/startupHydration", () => ({
  createStartupHydration: (deps: {
    applyTracking(result: unknown): void;
    markTrackingFailed(): void;
  }) => {
    mocks.startupHydrationDeps = deps;
    return mocks.startupHydration;
  },
}));
vi.mock("./runtime/updatePoller", () => ({ createUpdatePoller: () => mocks.updatePoller }));
vi.mock("./state/ludusaviState", () => ({
  LudusaviStateProvider: () => null,
  createLudusaviStateStore: () => mocks.store,
}));
vi.mock("./utils/logging", () => ({ log: mocks.log, logUiEvent: mocks.logUiEvent }));
vi.mock("./utils/rpc", () => ({ isRpcStatus: vi.fn() }));
vi.mock("./utils/steam", () => ({ getInstalledAppIdsString: vi.fn() }));

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((promiseResolve, promiseReject) => {
    resolve = promiseResolve;
    reject = promiseReject;
  });
  return { promise, resolve, reject };
}

async function loadPlugin(): Promise<PluginDefinition> {
  vi.resetModules();
  mocks.pluginFactory = undefined;
  await import("./index");
  const pluginFactory = mocks.pluginFactory as PluginFactory | undefined;
  if (!pluginFactory) {
    throw new Error("definePlugin did not receive the plugin factory");
  }
  return pluginFactory();
}

describe("native status class lookup", () => {
  beforeEach(() => {
    mocks.getNativeStatusClasses.mockClear();
    Object.assign(mocks.playSectionClasses, {
      CloudStatusRow: "row", CloudStatusIcon: "icon", CloudIconSVG: "svg", CloudStatusLabel: "label",
      CloudSyncProblem: "problem", CloudSynching: "syncing", CloudStatusUploading: "uploading",
    });
    vi.stubGlobal("document", {
      createElement: () => ({ textContent: "", parentNode: null }),
      head: { appendChild: vi.fn() },
    });
  });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("skips the backend when Steam supplies every class", async () => {
    await loadPlugin();
    expect(mocks.getNativeStatusClasses).not.toHaveBeenCalled();
  });

  it("asks the backend when one class is missing, even where semantic fallbacks exist", async () => {
    vi.stubGlobal("__DECKY_ESM__", new Map());
    mocks.playSectionClasses.CloudStatusUploading = undefined;
    await loadPlugin();
    expect(mocks.getNativeStatusClasses).toHaveBeenCalledOnce();
  });
});

describe("plugin dismount", () => {
  let head: HeadFake;
  let style: StyleElementFake;

  beforeEach(() => {
    vi.useFakeTimers();
    vi.clearAllMocks();
    mocks.lifecycleController.dispose.mockResolvedValue(undefined);
    style = { textContent: "", parentNode: null };
    head = {
      appendChild(node) {
        node.parentNode = head;
        return node;
      },
      removeChild: vi.fn((node: StyleElementFake) => {
        node.parentNode = null;
        return node;
      }),
    };
    vi.stubGlobal("document", {
      createElement: vi.fn(() => style),
      head,
    });
  });

  afterEach(() => {
    vi.unstubAllGlobals();
    vi.useRealTimers();
  });

  it("defers runtime and stylesheet cleanup while lease release is pending", async () => {
    const lifecycleDispose = deferred<void>();
    mocks.lifecycleController.dispose.mockReturnValue(lifecycleDispose.promise);
    const plugin = await loadPlugin();

    plugin.onDismount();

    expect(mocks.runtime.dispose).not.toHaveBeenCalled();
    expect(head.removeChild).not.toHaveBeenCalled();
  });

  it("cleans up once when lease release resolves before the timeout", async () => {
    const lifecycleDispose = deferred<void>();
    mocks.lifecycleController.dispose.mockReturnValue(lifecycleDispose.promise);
    const clearTimeoutSpy = vi.spyOn(globalThis, "clearTimeout");
    const plugin = await loadPlugin();

    plugin.onDismount();
    lifecycleDispose.resolve();
    await Promise.resolve();

    expect(clearTimeoutSpy).toHaveBeenCalledOnce();
    expect(mocks.runtime.dispose).toHaveBeenCalledOnce();
    expect(head.removeChild).toHaveBeenCalledOnce();
    expect(head.removeChild).toHaveBeenCalledWith(style);
  });

  it("logs and cleans up once when lease release rejects", async () => {
    const lifecycleDispose = deferred<void>();
    mocks.lifecycleController.dispose.mockReturnValue(lifecycleDispose.promise);
    const plugin = await loadPlugin();

    plugin.onDismount();
    lifecycleDispose.reject(new Error("lease release failed"));
    await Promise.resolve();

    expect(mocks.log).toHaveBeenCalledWith(
      "error",
      expect.stringContaining("lease release failed"),
    );
    expect(mocks.runtime.dispose).toHaveBeenCalledOnce();
    expect(head.removeChild).toHaveBeenCalledOnce();
    expect(head.removeChild).toHaveBeenCalledWith(style);
  });

  it("uses the 2000 ms timeout when lease release never resolves", async () => {
    const lifecycleDispose = deferred<void>();
    mocks.lifecycleController.dispose.mockReturnValue(lifecycleDispose.promise);
    const plugin = await loadPlugin();

    plugin.onDismount();
    await vi.advanceTimersByTimeAsync(2000);

    expect(mocks.log).toHaveBeenCalledWith(
      "warning",
      expect.stringContaining("2000 ms"),
    );
    expect(mocks.runtime.dispose).toHaveBeenCalledOnce();
    expect(head.removeChild).toHaveBeenCalledOnce();
    expect(head.removeChild).toHaveBeenCalledWith(style);
  });

  it("does not clean up twice when lease release resolves after the timeout", async () => {
    const lifecycleDispose = deferred<void>();
    mocks.lifecycleController.dispose.mockReturnValue(lifecycleDispose.promise);
    const plugin = await loadPlugin();

    plugin.onDismount();
    await vi.advanceTimersByTimeAsync(2000);
    lifecycleDispose.resolve();
    await Promise.resolve();

    expect(mocks.runtime.dispose).toHaveBeenCalledOnce();
    expect(head.removeChild).toHaveBeenCalledOnce();
    expect(head.removeChild).toHaveBeenCalledWith(style);
  });
});

describe("tracking_changed event listener", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mocks.eventListeners.clear();
    mocks.startupHydrationDeps = undefined;
    mocks.storeState.settings = null;
    mocks.storeState.selectedGame = "";
    mocks.storeState.trackingRevision = 0;
    mocks.lifecycleController.dispose.mockResolvedValue(undefined);
    vi.stubGlobal("document", {
      createElement: () => ({ textContent: "", parentNode: null }),
      head: { appendChild: vi.fn(), removeChild: vi.fn() },
    });
  });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("applies valid payloads silently, reconciles selection, and makes no RPC call", async () => {
    await loadPlugin();
    const listener = mocks.eventListeners.get("tracking_changed");
    expect(listener).toBeTypeOf("function");

    const firstPayload = {
      games: [
        {
          name: "Celeste",
          steam_id: "504230",
          configured: true,
          has_backup: false,
          needs_first_backup: true,
          error: null,
          status: "needs_first_backup",
        },
        {
          name: "Hades",
          steam_id: "1145360",
          configured: true,
          has_backup: true,
          needs_first_backup: false,
          error: null,
          status: "has_backup",
        },
      ],
      aliases: { "Hades Alias": "Hades" },
      history: {},
      dependency_error: null,
    };

    mocks.storeState.settings = { selected_game: "Hades" };
    listener!(firstPayload);

    expect(mocks.store.applyRefreshResult).toHaveBeenCalledWith(firstPayload);
    expect(mocks.store.setDisplayedGame).toHaveBeenCalledWith("Hades");
    expect(mocks.refreshGamesCall).not.toHaveBeenCalled();
    expect(mocks.toasterToast).not.toHaveBeenCalled();

    // Preserves valid live selection on subsequent updates.
    mocks.store.setDisplayedGame.mockClear();
    mocks.storeState.selectedGame = "Celeste";
    listener!(firstPayload);
    expect(mocks.store.setDisplayedGame).not.toHaveBeenCalled();

    // Recovers when previously selected game disappears (e.g., drive swapped).
    const swappedPayload = {
      ...firstPayload,
      games: [firstPayload.games[1]],
    };
    listener!(swappedPayload);
    expect(mocks.store.setDisplayedGame).toHaveBeenCalledWith("Hades");
  });

  it("logs and ignores malformed payloads and dependency_error payloads", async () => {
    await loadPlugin();
    const listener = mocks.eventListeners.get("tracking_changed");
    expect(listener).toBeTypeOf("function");

    listener!(null);
    listener!({ games: "not-an-array" });
    listener!({ games: [{ bad: true }], aliases: {}, history: {}, dependency_error: null });
    listener!({ games: [], aliases: [], history: {}, dependency_error: null });
    listener!({ games: [], aliases: {}, history: {}, dependency_error: "Ludusavi missing" });

    expect(mocks.store.applyRefreshResult).not.toHaveBeenCalled();
    expect(mocks.log).toHaveBeenCalledWith(
      "warning",
      expect.stringContaining("tracking_changed"),
      "refresh",
    );
  });

  it("does not let late startupHydration overwrite newer tracking_changed state", async () => {
    await loadPlugin();
    const listener = mocks.eventListeners.get("tracking_changed");
    expect(listener).toBeTypeOf("function");
    expect(mocks.startupHydrationDeps).toBeDefined();

    const mountPayload = {
      games: [
        {
          name: "Celeste",
          steam_id: "504230",
          configured: true,
          has_backup: false,
          needs_first_backup: true,
          error: null,
          status: "needs_first_backup",
        },
      ],
      aliases: {},
      history: {},
      dependency_error: null,
    };
    listener!(mountPayload);
    expect(mocks.store.applyRefreshResult).toHaveBeenCalledTimes(1);

    mocks.startupHydrationDeps!.applyTracking({
      games: [],
      aliases: {},
      history: {},
      dependency_error: null,
    });
    mocks.startupHydrationDeps!.markTrackingFailed();

    expect(mocks.store.applyRefreshResult).toHaveBeenCalledTimes(1);
    expect(mocks.store.markTrackingFailed).not.toHaveBeenCalled();
  });

  it("removes the exact tracking_changed listener synchronously on dismount", async () => {
    const lifecycleDispose = deferred<void>();
    mocks.lifecycleController.dispose.mockReturnValue(lifecycleDispose.promise);
    const plugin = await loadPlugin();
    const listener = mocks.eventListeners.get("tracking_changed");
    expect(listener).toBeTypeOf("function");

    plugin.onDismount();

    expect(mocks.removeEventListener).toHaveBeenCalledOnce();
    expect(mocks.removeEventListener).toHaveBeenCalledWith("tracking_changed", listener);
  });
});
