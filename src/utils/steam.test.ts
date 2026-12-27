import { afterEach, beforeEach, describe, it, expect, vi } from "vitest";
import { getPreferredSteamGameSession, logCurrentGameNoMatch } from "./steam";

vi.mock("@decky/api", () => ({
  callable: () => () => Promise.resolve(),
}));

vi.mock("@decky/ui", () => ({
  Router: {}
}));

vi.mock("./logging", () => ({
  log: vi.fn(),
}));

const steamUi = vi.hoisted(() => ({ mainWindow: null as unknown, runningApp: null as unknown }));
vi.mock("./steamRuntime", async (importActual) => {
  const actual = await importActual<typeof SteamRuntime>();
  return {
    ...actual,
    getGamepadMainWindow: () => steamUi.mainWindow,
    getRouterMainRunningApp: () => steamUi.runningApp,
  };
});

import { log } from "./logging";
import { RunningSession } from "../types";
import type * as SteamRuntime from "./steamRuntime";

describe("logCurrentGameNoMatch", () => {
  it("logs at debug severity when session is present", () => {
    const session: RunningSession = { appID: "123", name: "Test Game", source: "focused" };
    logCurrentGameNoMatch(session, [], {});
    expect(log).toHaveBeenCalledWith(
      "debug",
      expect.stringContaining("QAM current game not selected: context="),
      "qam_context",
      "Test Game"
    );
  });

  it("logs at debug severity when session is null", () => {
    logCurrentGameNoMatch(null, [], {});
    expect(log).toHaveBeenCalledWith(
      "debug",
      expect.stringContaining("QAM current game not selected: context=none"),
      "qam_context",
      undefined
    );
  });
});

describe("getPreferredSteamGameSession", () => {
  const show = (path: string, highlighted: string | null) => {
    vi.stubGlobal("window", { location: { pathname: path, hash: "" } });
    const card = {
      tagName: "DIV",
      closest: () => null,
      querySelector: () => null,
      __reactProps$test: highlighted ? { app: { appid: 100, display_name: highlighted } } : {},
    };
    steamUi.mainWindow = {
      location: { pathname: "/index.html", hash: "" },
      document: { activeElement: card, querySelector: () => null, querySelectorAll: () => [] },
    };
  };

  beforeEach(() => {
    steamUi.runningApp = { appid: 300, display_name: "Running" };
  });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("prefers the open game page, then the highlighted game, then the running game", () => {
    show("/routes/library/app/200", "Highlighted");
    expect(getPreferredSteamGameSession()).toMatchObject({ appID: "200", source: "route" });
    show("/routes/library/home", "Highlighted");
    expect(getPreferredSteamGameSession()).toMatchObject({ appID: "100", source: "focused" });
    show("/routes/library/home", null);
    expect(getPreferredSteamGameSession()).toMatchObject({ appID: "300", source: "running" });
  });

  it("does not select a game that is no longer highlighted", () => {
    steamUi.runningApp = null;
    show("/routes/library/home", "Highlighted");
    expect(getPreferredSteamGameSession()).toMatchObject({ appID: "100" });
    show("/routes/settings", null);
    expect(getPreferredSteamGameSession()).toBeNull();
  });
});
