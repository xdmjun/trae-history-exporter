/** @type {import('tailwindcss').Config} */
export default {
  content: ["./index.html", "./src/**/*.{js,ts,jsx,tsx}"],
  theme: {
    extend: {
      colors: {
        bg: "#0B1120",
        surface: "#151E32",
        "surface-elevated": "#1E293B",
        border: "#2A3A55",
        "border-strong": "#3B5075",
        accent: "#22D3EE",
        "accent-dim": "#0891B2",
        warning: "#F59E0B",
        success: "#34D399",
        danger: "#FB7185",
        "text-primary": "#F8FAFC",
        "text-secondary": "#94A3B8",
        "text-muted": "#64748B",
      },
      fontFamily: {
        sans: ['Inter, system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif'],
        mono: ['"JetBrains Mono", "SF Mono", Consolas, "Roboto Mono", monospace'],
      },
    },
  },
  plugins: [],
};
