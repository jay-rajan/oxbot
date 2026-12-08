// Light or dark: as the device is set (the default), or as the person
// picked in Settings → General. Kept on this device only; applied as
// <html data-theme="light|dark">, which theme/tokens.css reads.

export type Theme = "auto" | "light" | "dark";

/** Where this device keeps the choice (index.html reads it too, before the first paint). */
export const THEME_KEY = "oxbot.theme";
const CHANGED = "oxbot:theme";

function stored(): Theme {
  try {
    const t = globalThis.localStorage?.getItem(THEME_KEY);
    return t === "light" || t === "dark" ? t : "auto";
  } catch {
    return "auto";
  }
}

const dark = () => globalThis.matchMedia?.("(prefers-color-scheme: dark)");

/** "light" or "dark", as `theme` comes out on this device now. */
export function resolved(theme: Theme): "light" | "dark" {
  if (theme !== "auto") return theme;
  return dark()?.matches ? "dark" : "light";
}

function apply() {
  document.documentElement.dataset.theme = resolved(stored());
}

/** This device's choice. */
export function getTheme(): Theme {
  return stored();
}

/** Keeps and applies `theme` on this device. */
export function setTheme(theme: Theme) {
  try {
    if (theme === "auto") globalThis.localStorage?.removeItem(THEME_KEY);
    else globalThis.localStorage?.setItem(THEME_KEY, theme);
  } catch {
    // Not kept (private browsing): still applied for now.
  }
  apply();
  globalThis.dispatchEvent?.(new Event(CHANGED));
}

/** Calls `on` when this device's choice changes (another Settings, another tab). */
export function onThemeChange(on: () => void): () => void {
  const storage = (e: StorageEvent) => e.key === THEME_KEY && on();
  globalThis.addEventListener?.(CHANGED, on);
  globalThis.addEventListener?.("storage", storage);
  return () => {
    globalThis.removeEventListener?.(CHANGED, on);
    globalThis.removeEventListener?.("storage", storage);
  };
}

/** Applies the choice now, and again when the device switches light/dark or another tab changes it. */
export function initTheme() {
  apply();
  dark()?.addEventListener?.("change", apply);
  globalThis.addEventListener?.("storage", (e: StorageEvent) => e.key === THEME_KEY && apply());
}
