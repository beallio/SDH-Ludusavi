import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import type { Root } from "react-dom/client";
import { parseHTML } from "linkedom";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

vi.mock("@decky/ui", () => ({ Router: {} }));
vi.mock("../../utils/logging", () => ({ log: vi.fn(), logUiEvent: vi.fn() }));

import { useSteamContext } from "./useSteamContext";

const scrollIntoView = vi.fn();
const container = {
  parentElement: null,
  getBoundingClientRect: () => ({ top: 0 }),
  scrollIntoView,
} as unknown as HTMLDivElement;
const qamContentRef = { current: container };
let root: Root;

function Panel({ open, selectedGame }: { open: boolean; selectedGame: string }): null {
  useSteamContext({
    isQuickAccessVisible: open,
    games: [],
    gameAliases: {},
    selectedGame,
    settingsLoaded: true,
    operationInProgress: false,
    qamContentRef,
    setDisplayedGame: () => {},
    resolveQamOpenSelection: () => "wait",
    isExplicitSelectionPending: () => false,
    onExplicitSelectionConsumed: () => {},
  });
  return null;
}

const render = (open: boolean, selectedGame = "First") =>
  act(() => root.render(createElement(Panel, { open, selectedGame })));

beforeEach(() => {
  vi.useFakeTimers();
  scrollIntoView.mockClear();
  const { document, window } = parseHTML("<html><body><main></main></body></html>");
  Object.assign(window, {
    requestAnimationFrame: (callback: () => void) => setTimeout(callback, 16),
    cancelAnimationFrame: (id: number) => clearTimeout(id),
  });
  vi.stubGlobal("window", window);
  vi.stubGlobal("document", document);
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  root = createRoot(document.querySelector("main") as unknown as HTMLElement);
});

afterEach(() => {
  act(() => root.unmount());
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

it("keeps every scroll reset when the selected game changes right after opening", () => {
  render(true, "First");
  render(true, "Second");
  vi.advanceTimersByTime(1_000);
  expect(scrollIntoView).toHaveBeenCalledTimes(4);
});

it.each([
  { name: "before the first frame", wait: 0, resets: 0 },
  { name: "with a retry frame pending", wait: 55, resets: 1 },
])("cancels pending scroll resets when the menu closes $name", ({ wait, resets }) => {
  render(true);
  vi.advanceTimersByTime(wait);
  render(false);
  vi.advanceTimersByTime(1_000);
  expect(scrollIntoView).toHaveBeenCalledTimes(resets);
});
