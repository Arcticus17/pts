import { emit, listen, type UnlistenFn } from "@tauri-apps/api/event";

export type ThemePreference = "light" | "dark" | "system";
export type ResolvedTheme = "light" | "dark";

const STORAGE_KEY = "pts.theme.pref";
const EVENT_NAME = "pts-theme-changed";

function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export function getStoredTheme(): ThemePreference {
  if (typeof window === "undefined") return "light";
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    if (raw === "light" || raw === "dark" || raw === "system") {
      return raw;
    }
  } catch {
    // Ignore storage access errors in restricted webviews.
  }
  return "light";
}

export function resolveTheme(pref: ThemePreference): ResolvedTheme {
  if (pref === "light" || pref === "dark") return pref;
  if (typeof window !== "undefined" && window.matchMedia?.("(prefers-color-scheme: dark)").matches) {
    return "dark";
  }
  return "light";
}

export function applyThemeToDom(pref: ThemePreference): ResolvedTheme {
  const resolved = resolveTheme(pref);
  if (typeof document !== "undefined") {
    document.documentElement.setAttribute("data-theme", resolved);
    document.documentElement.style.colorScheme = resolved;
  }
  return resolved;
}

export async function setThemePreference(pref: ThemePreference, broadcast = true): Promise<ResolvedTheme> {
  if (typeof window !== "undefined") {
    try {
      window.localStorage.setItem(STORAGE_KEY, pref);
    } catch {
      // Ignore storage errors.
    }
  }
  const resolved = applyThemeToDom(pref);
  if (broadcast && isTauriRuntime()) {
    try {
      await emit(EVENT_NAME, pref);
    } catch {
      // Non-fatal if event bus is unavailable.
    }
  }
  return resolved;
}

export function cycleThemePreference(current: ThemePreference): ThemePreference {
  if (current === "light") return "dark";
  if (current === "dark") return "system";
  return "light";
}

export function themeLabel(pref: ThemePreference): string {
  if (pref === "light") return "浅色";
  if (pref === "dark") return "深色";
  return "跟随系统";
}

export function mountThemeSync(onUpdate?: (pref: ThemePreference, resolved: ResolvedTheme) => void): () => void {
  let currentPref = getStoredTheme();
  let currentResolved = applyThemeToDom(currentPref);
  onUpdate?.(currentPref, currentResolved);

  const mql = typeof window !== "undefined" ? window.matchMedia?.("(prefers-color-scheme: dark)") : null;
  const handleMedia = () => {
    if (currentPref === "system") {
      currentResolved = applyThemeToDom("system");
      onUpdate?.(currentPref, currentResolved);
    }
  };
  mql?.addEventListener?.("change", handleMedia);

  let unlistenTauri: UnlistenFn | null = null;
  if (isTauriRuntime()) {
    void listen<ThemePreference>(EVENT_NAME, (evt) => {
      const next = evt.payload;
      if (next === "light" || next === "dark" || next === "system") {
        currentPref = next;
        try {
          window.localStorage.setItem(STORAGE_KEY, next);
        } catch {
          // Ignore
        }
        currentResolved = applyThemeToDom(next);
        onUpdate?.(currentPref, currentResolved);
      }
    }).then((fn) => {
      unlistenTauri = fn;
    });
  }

  return () => {
    mql?.removeEventListener?.("change", handleMedia);
    unlistenTauri?.();
  };
}
