import { useEffect, type ReactNode } from "react";
import { bindThemeToDocument, selectResolved, useThemeStore, type ThemePref } from "@/stores/theme";

export type { ThemePref };

/** Theme state lives in the Zustand store (src/stores/theme.ts); this hook keeps the old shape. */
export function useTheme(): { pref: ThemePref; resolved: "light" | "dark"; setPref: (p: ThemePref) => void; cycle: () => void } {
  const pref = useThemeStore((s) => s.pref);
  const resolved = useThemeStore(selectResolved);
  const setPref = useThemeStore((s) => s.setPref);
  const cycle = useThemeStore((s) => s.cycle);
  return { pref, resolved, setPref, cycle };
}

/** Applies the theme to <html> and follows OS changes while mounted. Holds no state itself. */
export function ThemeProvider({ children }: { children: ReactNode }) {
  useEffect(() => bindThemeToDocument(), []);
  return <>{children}</>;
}
