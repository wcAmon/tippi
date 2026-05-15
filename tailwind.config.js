import typography from "@tailwindcss/typography";

/** @type {import('tailwindcss').Config} */
export default {
  content: ["./index.html", "./src/**/*.{ts,tsx}"],
  theme: {
    extend: {
      colors: {
        bg: {
          DEFAULT: "var(--bg)",
          panel: "var(--bg-panel)",
          elevated: "var(--bg-elevated)",
        },
        line: "var(--line)",
        ink: {
          DEFAULT: "var(--ink)",
          muted: "var(--ink-muted)",
          dim: "var(--ink-dim)",
        },
        tippi: {
          pink: "var(--tippi-pink)",
          rose: "var(--tippi-rose)",
          mint: "var(--tippi-mint)",
          peach: "var(--tippi-peach)",
        },
      },
      fontFamily: {
        mono: ['"JetBrains Mono"', '"SF Mono"', "Menlo", "monospace"],
        sans: ['"Inter"', '"-apple-system"', "BlinkMacSystemFont", "sans-serif"],
      },
      fontSize: {
        xs: ["13px", "1.4"],
        sm: ["14px", "1.5"],
        base: ["16px", "1.55"],
        lg: ["18px", "1.5"],
        xl: ["20px", "1.4"],
        "2xl": ["24px", "1.3"],
      },
    },
  },
  plugins: [typography],
};
