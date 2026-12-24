import { defineConfig } from "vite";

export default defineConfig({
  clearScreen: false,
  server: { port: 5179, strictPort: true },
  build: {
    target: "es2022",
    outDir: "dist",
    rollupOptions: { input: { main: "index.html", quick: "quick.html" } },
  },
});
