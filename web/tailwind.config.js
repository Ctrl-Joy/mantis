import animate from "tailwindcss-animate";

/** @type {import('tailwindcss').Config} */
const v = (name) => `rgb(var(--${name}) / <alpha-value>)`;
export default {
  content: ["./index.html", "./src/**/*.{ts,tsx}"],
  darkMode: "class",
  theme: {
    extend: {
      fontFamily: {
        sans: ["Inter", "ui-sans-serif", "system-ui", "sans-serif"],
        mono: ["JetBrains Mono", "ui-monospace", "SFMono-Regular", "Menlo", "monospace"],
      },
      fontSize: {
        "2xs": ["11px", "16px"],
        xs: ["12px", "16px"],
        sm: ["13px", "20px"],
        base: ["14px", "22px"],
      },
      borderRadius: { DEFAULT: "4px", md: "6px", lg: "6px" },
      colors: {
        bg: v("bg"),
        panel: v("panel"),
        subtle: v("subtle"),
        muted: v("muted"),
        border: v("border"),
        "border-strong": v("border-strong"),
        fg: v("fg"),
        "fg-muted": v("fg-muted"),
        "fg-subtle": v("fg-subtle"),
        accent: v("accent"),
        "accent-fg": v("accent-fg"),
        "accent-subtle": v("accent-subtle"),
        sev: {
          critical: v("sev-critical"),
          high: v("sev-high"),
          medium: v("sev-medium"),
          low: v("sev-low"),
          info: v("sev-info"),
        },
        add: v("diff-add"),
        "add-strong": v("diff-add-strong"),
        del: v("diff-del"),
        "del-strong": v("diff-del-strong"),
        hunk: v("diff-hunk"),
        // shadcn/ui semantic names, aliased onto the MANTIS tokens (see --background … in
        // src/index.css) so components added with the shadcn CLI pick up the same palette.
        // Note: `accent` and `muted` keep their MANTIS meaning (brand green / muted surface).
        background: v("background"),
        foreground: v("foreground"),
        card: { DEFAULT: v("card"), foreground: v("card-foreground") },
        popover: { DEFAULT: v("popover"), foreground: v("popover-foreground") },
        primary: { DEFAULT: v("primary"), foreground: v("primary-foreground") },
        secondary: { DEFAULT: v("secondary"), foreground: v("secondary-foreground") },
        destructive: { DEFAULT: v("destructive"), foreground: v("destructive-foreground") },
        "muted-foreground": v("muted-foreground"),
        input: v("input"),
        ring: v("ring"),
      },
    },
  },
  plugins: [animate],
};
