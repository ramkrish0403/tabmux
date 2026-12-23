import { defineConfig } from "vite";

/** Builds the page for the user's phone. `tabmuxd` takes it in when it is compiled. */
export default defineConfig({
  root: "src/phone",
  clearScreen: false,
  build: {
    outDir: "../../crates/tabmuxd/dist",
    emptyOutDir: true,
    target: ["es2022", "chrome105", "safari15"],
  },
});
