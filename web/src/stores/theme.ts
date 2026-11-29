import { useStore } from "zustand";
import { createStore } from "zustand/vanilla";
import { readStorage, writeStorage } from "./storage";

export type ThemePref = "light" | "dark" | "system";
export type ResolvedTheme = "light" | "dark";

/** Also read by the inline script in index.html (raw value, not JSON) to avoid a flash. */
export const THEME_KEY = "mantis.theme";

export interface ThemeState {
  pref: ThemePref;
  /** Last known `prefers-color-scheme: dark` match. */
  systemDark: boolean;
  setPref: (p: ThemePref) => void;
  setSystemDark: (dark: boolean) => void;
  /** Toolbar toggle: system → opposite of current → … → system. */
  cycle: () => void;
}

const darkQuery = (): MediaQueryList | undefined => (typeof window !== "undefined" ? window.matchMedia?.("(prefers-color-scheme: dark)") : undefined);

export function readThemePref(): ThemePref {
  const v = readStorage(THEME_KEY);
  return v === "light" || v === "dark" ? v : "system";
}

export const resolveTheme = (pref: ThemePref, systemDark: boolean): ResolvedTheme => (pref === "system" ? (systemDark ? "dark" : "light") : pref);
export const selectResolved = (s: ThemeState): ResolvedTheme => resolveTheme(s.pref, s.systemDark);

export function nextPref(pref: ThemePref, resolved: ResolvedTheme): ThemePref {
  if (pref === "system") return resolved === "dark" ? "light" : "dark";
  return pref === "dark" ? "light" : "system";
}

export function createThemeStore(init: Partial<Pick<ThemeState, "pref" | "systemDark">> = {}) {
  return createStore<ThemeState>()((set, get) => ({
    pref: init.pref ?? readThemePref(),
    systemDark: init.systemDark ?? !!darkQuery()?.matches,
    setPref: (pref) => {
      set({ pref });
      writeStorage(THEME_KEY, pref);
    },
    setSystemDark: (systemDark) => set({ systemDark }),
    cycle: () => {
      const s = get();
      s.setPref(nextPref(s.pref, selectResolved(s)));
    },
  }));
}

export type ThemeStore = ReturnType<typeof createThemeStore>;

export const themeStore = createThemeStore();

export function useThemeStore<T>(selector: (s: ThemeState) => T): T {
  return useStore(themeStore, selector);
}

/**
 * Keeps <html class="dark"> in sync with the store and follows OS theme changes.
 * Returns an unsubscribe function.
 */
export function bindThemeToDocument(store: ThemeStore = themeStore, root: HTMLElement = document.documentElement, query: MediaQueryList | undefined = darkQuery()): () => void {
  const apply = (s: ThemeState) => root.classList.toggle("dark", selectResolved(s) === "dark");
  apply(store.getState());
  const unsubscribe = store.subscribe(apply);
  const onChange = (e: MediaQueryListEvent) => store.getState().setSystemDark(e.matches);
  query?.addEventListener("change", onChange);
  return () => {
    unsubscribe();
    query?.removeEventListener("change", onChange);
  };
}
