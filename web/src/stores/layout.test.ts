import { beforeEach, describe, expect, it } from "vitest";
import { createLayoutStore, selectSidebarCollapsed, SIDEBAR_COLLAPSED_KEY } from "./layout";

describe("layout store", () => {
  beforeEach(() => localStorage.clear());

  it("wide screens use the persisted preference, default expanded", () => {
    expect(selectSidebarCollapsed(createLayoutStore().getState(), false)).toBe(false);
    localStorage.setItem(SIDEBAR_COLLAPSED_KEY, "1");
    expect(selectSidebarCollapsed(createLayoutStore().getState(), false)).toBe(true);
  });

  it("narrow screens start collapsed and expand for the session only", () => {
    const s = createLayoutStore();
    expect(selectSidebarCollapsed(s.getState(), true)).toBe(true);
    s.getState().setSidebarCollapsed(false, true);
    expect(selectSidebarCollapsed(s.getState(), true)).toBe(false);
    expect(localStorage.getItem(SIDEBAR_COLLAPSED_KEY)).toBeNull();
    // the wide preference is untouched
    expect(selectSidebarCollapsed(s.getState(), false)).toBe(false);
  });

  it("collapsing on a wide screen is persisted", () => {
    const s = createLayoutStore();
    s.getState().setSidebarCollapsed(true, false);
    expect(selectSidebarCollapsed(s.getState(), false)).toBe(true);
    expect(localStorage.getItem(SIDEBAR_COLLAPSED_KEY)).toBe("1");
  });
});
