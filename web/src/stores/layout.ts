import { useStore } from "zustand";
import { createStore } from "zustand/vanilla";
import { readStorage, writeStorage } from "./storage";

export const SIDEBAR_COLLAPSED_KEY = "mantis.sidebar.collapsed";

/**
 * App-shell layout. Wide screens use the persisted preference (default expanded);
 * below the breakpoint the sidebar is collapsed unless expanded this session.
 */
export interface LayoutState {
  sidebarCollapsedWide: boolean;
  sidebarExpandedNarrow: boolean;
  setSidebarCollapsed: (collapsed: boolean, narrow: boolean) => void;
}

export const selectSidebarCollapsed = (s: LayoutState, narrow: boolean) => (narrow ? !s.sidebarExpandedNarrow : s.sidebarCollapsedWide);

export function createLayoutStore(init: Partial<Pick<LayoutState, "sidebarCollapsedWide">> = {}) {
  return createStore<LayoutState>()((set) => ({
    sidebarCollapsedWide: init.sidebarCollapsedWide ?? readStorage(SIDEBAR_COLLAPSED_KEY) === "1",
    sidebarExpandedNarrow: false,
    setSidebarCollapsed: (collapsed, narrow) => {
      if (narrow) {
        set({ sidebarExpandedNarrow: !collapsed });
        return;
      }
      set({ sidebarCollapsedWide: collapsed });
      writeStorage(SIDEBAR_COLLAPSED_KEY, collapsed ? "1" : "0");
    },
  }));
}

export const layoutStore = createLayoutStore();

export function useLayoutStore<T>(selector: (s: LayoutState) => T): T {
  return useStore(layoutStore, selector);
}
