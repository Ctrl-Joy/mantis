import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { bindThemeToDocument, createThemeStore, nextPref, readThemePref, resolveTheme, selectResolved, THEME_KEY } from "./theme";

class FakeQuery {
  matches = false;
  private fns: Array<(e: MediaQueryListEvent) => void> = [];
  addEventListener(_: string, fn: (e: MediaQueryListEvent) => void) {
    this.fns.push(fn);
  }
  removeEventListener(_: string, fn: (e: MediaQueryListEvent) => void) {
    this.fns = this.fns.filter((f) => f !== fn);
  }
  fire(matches: boolean) {
    this.matches = matches;
    for (const f of this.fns) f({ matches } as MediaQueryListEvent);
  }
  get listeners() {
    return this.fns.length;
  }
}

describe("theme store", () => {
  beforeEach(() => localStorage.clear());
  afterEach(() => document.documentElement.classList.remove("dark"));

  it("reads the persisted preference, falling back to system", () => {
    expect(readThemePref()).toBe("system");
    localStorage.setItem(THEME_KEY, "dark");
    expect(createThemeStore().getState().pref).toBe("dark");
    localStorage.setItem(THEME_KEY, "bogus");
    expect(createThemeStore().getState().pref).toBe("system");
  });

  it("resolves system against the OS preference", () => {
    expect(resolveTheme("system", true)).toBe("dark");
    expect(resolveTheme("system", false)).toBe("light");
    expect(resolveTheme("light", true)).toBe("light");
    const s = createThemeStore({ pref: "system", systemDark: true });
    expect(selectResolved(s.getState())).toBe("dark");
    s.getState().setSystemDark(false);
    expect(selectResolved(s.getState())).toBe("light");
  });

  it("setPref persists the raw value index.html reads", () => {
    const s = createThemeStore({ pref: "system", systemDark: false });
    s.getState().setPref("light");
    expect(s.getState().pref).toBe("light");
    expect(localStorage.getItem(THEME_KEY)).toBe("light");
  });

  it("does not write storage until the user picks a theme", () => {
    const s = createThemeStore({ pref: "system", systemDark: false });
    s.getState().setSystemDark(true);
    expect(localStorage.getItem(THEME_KEY)).toBeNull();
  });

  it("cycles system → opposite → light/system like the toolbar toggle", () => {
    expect(nextPref("system", "light")).toBe("dark");
    expect(nextPref("system", "dark")).toBe("light");
    expect(nextPref("dark", "dark")).toBe("light");
    expect(nextPref("light", "light")).toBe("system");
    const s = createThemeStore({ pref: "system", systemDark: false });
    const seen = [s.getState().pref];
    for (let i = 0; i < 3; i++) {
      s.getState().cycle();
      seen.push(s.getState().pref);
    }
    expect(seen).toEqual(["system", "dark", "light", "system"]);
  });

  it("binds the resolved theme to <html class=dark> and follows OS changes", () => {
    const q = new FakeQuery();
    const s = createThemeStore({ pref: "system", systemDark: false });
    const root = document.documentElement;
    const unbind = bindThemeToDocument(s, root, q as unknown as MediaQueryList);
    expect(root.classList.contains("dark")).toBe(false);
    q.fire(true);
    expect(s.getState().systemDark).toBe(true);
    expect(root.classList.contains("dark")).toBe(true);
    s.getState().setPref("light");
    expect(root.classList.contains("dark")).toBe(false);
    unbind();
    expect(q.listeners).toBe(0);
    s.getState().setPref("dark");
    expect(root.classList.contains("dark")).toBe(false);
  });
});
