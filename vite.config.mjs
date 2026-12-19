import { defineConfig } from "vite";

// Renderer build: src/index.html -> dist/
// Static assets (mp3, skins) from ./bundled are copied to the dist root.
export default defineConfig({
  root: "src",
  base: "./",
  publicDir: "../bundled",
  build: {
    outDir: "../dist",
    emptyOutDir: false,
    target: "chrome118",
    commonjsOptions: {
      // The vendored Webamp bundle is a UMD build
      include: [/node_modules/, /src\/webamp/],
    },
  },
});
