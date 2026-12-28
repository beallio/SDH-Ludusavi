import { SingleDropdownOption } from "@decky/ui";

import { updateSettingsCall } from "../api/ludusaviRpc";
import { defaultSettings, type LudusaviStateStore } from "../state/ludusaviState";
import type { NotificationSettings, Settings, SettingsPatch } from "../types";
import { log, logUiEvent, type LogFieldValue } from "../utils/logging";
import { isRpcStatus } from "../utils/rpc";

type NotifyFailure = (title: string, body: string) => void;

type SettingsMutationControllerOptions = {
  ludusaviStore: LudusaviStateStore;
  notifyFailure: NotifyFailure;
};

type PatchDescriptor = {
  key: string;
  setting: string;
  value: LogFieldValue;
  gameName?: string;
  optimistic: (current: Settings) => Partial<Settings>;
  reconcile: (current: Settings, source: Settings) => Partial<Settings>;
};

type QueuedTask = {
  run: () => Promise<void>;
  done: () => void;
};

export type SettingsMutationRuntime = ReturnType<typeof createSettingsMutationRuntime>;

function completeSettings(candidate: Partial<Settings>, base = defaultSettings()): Settings {
  return {
    ...base,
    ...candidate,
    sync_disabled_games: [...(candidate.sync_disabled_games ?? base.sync_disabled_games)],
    notifications: { ...base.notifications, ...candidate.notifications },
  };
}

function mergeDisabledGame(list: readonly string[], gameName: string, disabled: boolean): string[] {
  const next = new Set(list);
  if (disabled) next.add(gameName);
  else next.delete(gameName);
  return [...next].sort();
}

function defineField<T extends LogFieldValue>(spec: {
  key: string;
  setting: string;
  value: T;
  gameName?: string;
  read: (source: Settings) => T;
  project: (current: Settings, value: T) => Partial<Settings>;
}): PatchDescriptor {
  return {
    key: spec.key,
    setting: spec.setting,
    value: spec.value,
    gameName: spec.gameName,
    optimistic: (current) => spec.project(current, spec.value),
    reconcile: (current, source) => spec.project(current, spec.read(source)),
  };
}

function scalarField<K extends keyof Settings>(
  key: string,
  field: K,
  value: Settings[K] & LogFieldValue,
): PatchDescriptor {
  return defineField({
    key,
    setting: field,
    value,
    read: (source) => source[field] as Settings[K] & LogFieldValue,
    project: (_current, next) => ({ [field]: next }) as Pick<Settings, K>,
  });
}

function describePatch(patch: SettingsPatch): PatchDescriptor {
  switch (patch.kind) {
    case "auto_sync":
      return scalarField(patch.kind, "auto_sync_enabled", patch.enabled);
    case "update_channel":
      return scalarField(patch.kind, "update_channel", patch.channel);
    case "automatic_update_checks":
      return scalarField(patch.kind, "automatic_update_checks", patch.enabled);
    case "debug_logging":
      return scalarField(patch.kind, "debug_logging", patch.enabled);
    case "selected_game":
      return defineField({
        key: patch.kind,
        setting: "selected_game",
        value: patch.game_name,
        gameName: patch.game_name,
        read: (source) => source.selected_game,
        project: (_current, selected_game) => ({ selected_game }),
      });
    case "game_sync":
      return defineField({
        key: `${patch.kind}:${patch.game_name}`,
        setting: "sync_disabled_games",
        value: patch.enabled,
        gameName: patch.game_name,
        read: (source) => !source.sync_disabled_games.includes(patch.game_name),
        project: (current, enabled) => ({
          sync_disabled_games: mergeDisabledGame(current.sync_disabled_games, patch.game_name, !enabled),
        }),
      });
    case "notification":
      return defineField({
        key: `${patch.kind}:${patch.key}`,
        setting: `notifications.${String(patch.key)}`,
        value: patch.enabled,
        read: (source) => source.notifications[patch.key],
        project: (current, enabled) => ({
          notifications: { ...current.notifications, [patch.key]: enabled },
        }),
      });
  }
}

function withTimeout<T>(promise: Promise<T>, timeoutMs: number): Promise<T> {
  let timeoutID: number;
  const timeout = new Promise<never>((_, reject) => {
    timeoutID = window.setTimeout(
      () => reject(new Error("Settings update timed out")),
      timeoutMs,
    );
  });
  return Promise.race([promise, timeout]).finally(() => window.clearTimeout(timeoutID));
}

export function createSettingsMutationRuntime() {
  const queue: QueuedTask[] = [];
  const latestSequenceByKey = new Map<string, number>();
  let processing = false;
  let runtimeGeneration = 0;
  let nextSequence = 0;
  let persistedSettings: Settings | null = null;
  let lastQueuedSelectedGame: string | null = null;

  async function drainQueue(gen: number) {
    if (processing) return;
    processing = true;
    try {
      while (gen === runtimeGeneration && queue.length > 0) {
        const task = queue.shift()!;
        try {
          await task.run();
        } finally {
          task.done();
        }
      }
    } finally {
      if (gen === runtimeGeneration) processing = false;
    }
  }

  function applySettings(store: LudusaviStateStore, nextSettings: Settings) {
    const normalized = store.applySettings(completeSettings(nextSettings));
    persistedSettings = completeSettings(normalized);
    return normalized;
  }

  function createController({
    ludusaviStore,
    notifyFailure,
  }: SettingsMutationControllerOptions) {
    const storeSettings = () => ludusaviStore.getSnapshot().settings ?? defaultSettings();
    const applyReconciled = (descriptor: PatchDescriptor, source: Settings) => {
      ludusaviStore.patchSettings(descriptor.reconcile(storeSettings(), source));
    };

    const updateSetting = (patch: SettingsPatch): Promise<void> => {
      const descriptor = describePatch(patch);
      const gen = runtimeGeneration;
      const sequence = ++nextSequence;
      latestSequenceByKey.set(descriptor.key, sequence);
      logUiEvent(
        "settings_change_requested",
        { sequence, setting: descriptor.setting, value: descriptor.value },
        "info",
        "ui_settings",
        descriptor.gameName,
      );
      if (patch.kind === "selected_game") {
        lastQueuedSelectedGame = patch.game_name;
        ludusaviStore.setDisplayedGame(patch.game_name);
      } else {
        ludusaviStore.patchSettings(descriptor.optimistic(storeSettings()));
      }

      const isLatest = () =>
        gen === runtimeGeneration && latestSequenceByKey.get(descriptor.key) === sequence;

      const run = async () => {
        if (gen !== runtimeGeneration) return;
        let awaitFailed = false;
        const rpcCall = updateSettingsCall(patch);
        void rpcCall.then(
          (result) => {
            if (!awaitFailed || gen !== runtimeGeneration || isRpcStatus(result)) return;
            const base = persistedSettings ?? defaultSettings();
            persistedSettings = completeSettings(
              descriptor.reconcile(base, completeSettings(result, base)),
              base,
            );
            if (isLatest()) applyReconciled(descriptor, persistedSettings);
            logUiEvent(
              "settings_change_late_success",
              { sequence, setting: descriptor.setting },
              "info",
              "ui_settings",
            );
          },
          (error) => {
            if (awaitFailed && gen === runtimeGeneration) {
              log("error", `Late settings failure: ${error}`);
            }
          },
        );

        try {
          const result = await withTimeout(rpcCall, 10_000);
          if (gen !== runtimeGeneration) return;
          if (isRpcStatus(result)) throw new Error(result.message || result.status);
          persistedSettings = completeSettings(result, persistedSettings ?? defaultSettings());
          if (isLatest()) applyReconciled(descriptor, persistedSettings);
          logUiEvent(
            "settings_change_persisted",
            { sequence, setting: descriptor.setting },
            "info",
            "ui_settings",
          );
        } catch (error) {
          awaitFailed = true;
          if (isLatest()) {
            const fallback = persistedSettings ?? defaultSettings();
            applyReconciled(descriptor, fallback);
            if (patch.kind === "selected_game") {
              ludusaviStore.setDisplayedGame(fallback.selected_game);
              lastQueuedSelectedGame = fallback.selected_game;
            }
            const message = error instanceof Error ? error.message : String(error);
            logUiEvent(
              "settings_change_rolled_back",
              { message, sequence, setting: descriptor.setting },
              "error",
              "ui_settings",
            );
            notifyFailure("SDH-Ludusavi settings failed", message);
          }
        }
      };

      return new Promise<void>((done) => {
        queue.push({ run, done });
        logUiEvent("settings_update_queued", { queue_depth: queue.length }, "debug", "ui_settings");
        void drainQueue(gen);
      });
    };

    const onGameChange = (data: SingleDropdownOption | string | null | undefined) => {
      const value = typeof data === "object" && data !== null ? data.data : data;
      if (typeof value !== "string" || value.trim() === "") {
        logUiEvent(
          "settings_change_rejected",
          { setting: "selected_game", value: String(value) },
          "warning",
          "ui_settings",
        );
        return;
      }
      if (value === (lastQueuedSelectedGame ?? ludusaviStore.getSnapshot().selectedGame)) return;
      void updateSetting({ kind: "selected_game", game_name: value });
    };

    return {
      updateSetting,
      onGameChange,
      toggleAutoSync: (enabled: boolean) => updateSetting({ kind: "auto_sync", enabled }),
      toggleGameSync: (gameName: string, enabled: boolean) =>
        updateSetting({ kind: "game_sync", game_name: gameName, enabled }),
      toggleAutomaticUpdateChecks: (enabled: boolean) =>
        updateSetting({ kind: "automatic_update_checks", enabled }),
      toggleNotificationSetting: (key: keyof NotificationSettings, enabled: boolean) =>
        updateSetting({ kind: "notification", key, enabled }),
      toggleUpdateChannel: (enabled: boolean) =>
        updateSetting({ kind: "update_channel", channel: enabled ? "development" : "stable" }),
      toggleDebugLogging: (enabled: boolean) => updateSetting({ kind: "debug_logging", enabled }),
    };
  }

  return {
    applySettings,
    syncLastQueuedSelectedGame: (selectedGame: string) => {
      lastQueuedSelectedGame = selectedGame;
    },
    clearLastQueuedSelectedGame: () => {
      lastQueuedSelectedGame = null;
    },
    createController,
    dispose: () => {
      runtimeGeneration++;
      for (const task of queue.splice(0)) task.done();
      latestSequenceByKey.clear();
      processing = false;
      persistedSettings = null;
      lastQueuedSelectedGame = null;
    },
  };
}
