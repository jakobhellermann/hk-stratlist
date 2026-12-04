import { fileURLToPath } from "node:url";
import { defineConfig } from "astro/config";
import games from "../games.json" with { type: "json" };

// STRATS_DIR (relative to web/): a directory of `<game>/strats.json`, e.g. with refreshed links
const strats = fileURLToPath(new URL(process.env.STRATS_DIR ?? "../data", import.meta.url));

const base = "/hk-stratlist";

export default defineConfig({
  site: "https://jakobhellermann.github.io",
  base,
  publicDir: "../data/public",
  // astro prepends `base` to redirect sources but not to destinations
  redirects: { "/": `${base}/${games.default}/` },
  prefetch: { prefetchAll: true, defaultStrategy: "hover" },
  vite: {
    resolve: { alias: { "@strats": strats } },
    server: { fs: { allow: [".."] } },
  },
});
