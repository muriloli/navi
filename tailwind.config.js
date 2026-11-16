/** @type {import('tailwindcss').Config} */
export default {
  content: ["./index.html", "./src/**/*.{ts,tsx}"],
  theme: {
    extend: {
      // Variables so the island can flip to a white pill with black content.
      colors: { white: "rgb(var(--fg) / <alpha-value>)", black: "rgb(var(--bg) / <alpha-value>)" },
    },
  },
  plugins: [],
};
