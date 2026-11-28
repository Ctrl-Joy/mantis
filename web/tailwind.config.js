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
      },
    },
  },
  plugins: [],
};
