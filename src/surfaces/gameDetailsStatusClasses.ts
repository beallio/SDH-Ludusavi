import { basicAppDetailsSectionStylerClasses, playSectionClasses } from "@decky/ui";

export type NativeGameDetailsStatusClasses = Readonly<{
  row: string;
  icon: string;
  iconSvg: string;
  label: string;
  problem: string;
  syncing: string;
  activeValue: string;
  playSection: string;
}>;

export type TranslatedGameDetailsStatusClasses = Partial<Record<
  "row"
  | "icon"
  | "iconSvg"
  | "label"
  | "problem"
  | "syncing"
  | "activeValue"
  | "playSection",
  string
>>;

const FALLBACK_CLASSES = {
  row: "sdh-ludusavi-status-row",
  icon: "sdh-ludusavi-status-icon",
  iconSvg: "sdh-ludusavi-status-icon-svg",
  label: "sdh-ludusavi-status-label",
  problem: "sdh-ludusavi-status-problem",
  syncing: "sdh-ludusavi-status-syncing",
  activeValue: "sdh-ludusavi-status-active",
  playSection: "sdh-ludusavi-play-section",
} as const;

const FALLBACK_STYLE_ID = "sdh-ludusavi-status-fallback-style";
const VALID_CSS_CLASS = /^[A-Za-z_-][A-Za-z0-9_-]*$/;

// Zero-specificity (:where) native-matching fallback so Steam CSS and CSS Loader themes always override cleanly.
const FALLBACK_STATUS_CSS = `
:where([data-sdh-ludusavi-status-row="true"]) {
  overflow: hidden;
  text-align: center;
  display: flex;
  justify-content: center;
  align-items: center;
  padding: 4px 0;
  scroll-padding-top: 28px;
}
:where([data-sdh-ludusavi-status-row="true"][data-sdh-ludusavi-tone="warning"]),
:where([data-sdh-ludusavi-status-row="true"][data-sdh-ludusavi-tone="error"]) {
  background: hsla(0, 0%, 100%, 0.16);
}
:where([data-sdh-ludusavi-status-icon="true"]) {
  height: 16px;
  display: inline-flex;
  align-items: center;
  margin-inline-end: 8px;
  color: #dcdedf;
}
:where([data-sdh-ludusavi-status-icon="true"] svg) {
  width: 16px;
  height: 16px;
  display: block;
}
@keyframes sdh-ludusavi-native-syncing {
  0%, 100% { color: #dcdedf; }
  50% { color: #3d4450; }
}
:where([data-sdh-ludusavi-status-row="true"][data-sdh-ludusavi-active="true"] [data-sdh-ludusavi-status-icon="true"]) {
  animation: sdh-ludusavi-native-syncing 1.5s infinite;
}
:where([data-sdh-ludusavi-status-label="true"]) {
  font-size: 12px;
  line-height: 12px;
  font-family: "Motiva Sans", Arial, Helvetica, sans-serif;
  letter-spacing: 0.015em;
  text-transform: uppercase;
  font-weight: 700;
  color: rgba(255, 255, 255, 0.7);
}
:where([data-sdh-ludusavi-status-row="true"][data-sdh-ludusavi-active="true"]:not([data-sdh-ludusavi-tone="warning"]):not([data-sdh-ludusavi-tone="error"]) [data-sdh-ludusavi-status-label="true"] > span) {
  color: #1a9fff;
}
`;

let cachedClasses: NativeGameDetailsStatusClasses | null = null;
let translatedClasses: TranslatedGameDetailsStatusClasses | null = null;

function validClass(value: unknown): string | undefined {
  return typeof value === "string" && VALID_CSS_CLASS.test(value) ? value : undefined;
}

function isViteRuntime(): boolean {
  return (globalThis as { __DECKY_ESM__?: unknown }).__DECKY_ESM__ instanceof Map;
}

export function setTranslatedGameDetailsStatusClasses(
  classes: Record<string, unknown> | null | undefined,
): void {
  if (!classes || typeof classes !== "object") {
    translatedClasses = null;
    cachedClasses = null;
    return;
  }
  const next: TranslatedGameDetailsStatusClasses = {};
  for (const key of [
    "row",
    "icon",
    "iconSvg",
    "label",
    "problem",
    "syncing",
    "activeValue",
    "playSection",
  ] as const) {
    const candidate = validClass(classes[key]);
    if (candidate) next[key] = candidate;
  }
  translatedClasses = Object.keys(next).length > 0 ? next : null;
  cachedClasses = null;
}

export function ensureStatusRowFallbackStyles(doc: Document | null | undefined): void {
  if (!doc?.head || doc.getElementById(FALLBACK_STYLE_ID)) return;
  const style = doc.createElement("style");
  style.id = FALLBACK_STYLE_ID;
  style.textContent = FALLBACK_STATUS_CSS;
  doc.head.appendChild(style);
}

function steamClasses(): Record<keyof NativeGameDetailsStatusClasses, string | undefined> {
  const play = playSectionClasses as Record<string, string | undefined> | undefined;
  const basic = basicAppDetailsSectionStylerClasses as Record<string, string | undefined> | undefined;
  return {
    row: validClass(play?.CloudStatusRow),
    icon: validClass(play?.CloudStatusIcon),
    iconSvg: validClass(play?.CloudIconSVG),
    label: validClass(play?.CloudStatusLabel),
    problem: validClass(play?.CloudSyncProblem),
    syncing: validClass(play?.CloudSynching),
    activeValue: validClass(play?.CloudStatusUploading),
    playSection: validClass(basic?.PlaySection),
  };
}

/** True when Steam supplies every class, so the backend's translation file is not needed. */
export function hasAllSteamStatusClasses(): boolean {
  return Object.values(steamClasses()).every(Boolean);
}

export function getNativeGameDetailsStatusClasses(): NativeGameDetailsStatusClasses | null {
  const steam = steamClasses();
  const allowFallback = isViteRuntime() || translatedClasses !== null;

  const pick = (key: keyof NativeGameDetailsStatusClasses): string | undefined =>
    steam[key] ?? translatedClasses?.[key] ?? (allowFallback ? FALLBACK_CLASSES[key] : undefined);

  const row = pick("row");
  const icon = pick("icon");
  const iconSvg = pick("iconSvg");
  const label = pick("label");
  const problem = pick("problem");
  const syncing = pick("syncing");
  const activeValue = pick("activeValue");
  const playSection = pick("playSection");

  if (!row || !icon || !iconSvg || !label || !problem || !syncing || !activeValue || !playSection) return null;
  if (cachedClasses?.row === row && cachedClasses.icon === icon && cachedClasses.iconSvg === iconSvg
    && cachedClasses.label === label && cachedClasses.problem === problem && cachedClasses.syncing === syncing
    && cachedClasses.activeValue === activeValue
    && cachedClasses.playSection === playSection) return cachedClasses;
  cachedClasses = {
    row, icon, iconSvg, label, problem, syncing, activeValue,
    playSection,
  };
  return cachedClasses;
}
