import { fileURLToPath } from "node:url";
import { defineConfig } from "astro/config";

// STRATS_DIR (relative to web/): a directory of `<game>/strats.json`, e.g. with refreshed links
const strats = fileURLToPath(new URL(process.env.STRATS_DIR ?? "../data", import.meta.url));

export default defineConfig({
  site: "https://jakobhellermann.github.io",
  base: "/hk-stratlist",
  publicDir: "../data/public",
  prefetch: { prefetchAll: true, defaultStrategy: "hover" },
  vite: {
    resolve: { alias: { "@strats": strats } },
    server: { fs: { allow: [".."] } },
  },
});
