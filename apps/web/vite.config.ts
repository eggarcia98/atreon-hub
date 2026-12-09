import { defineConfig, type Plugin } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';

// During UI development, `pnpm dev` proxies API and terminal requests to a
// running `atreon serve` (default: the development instance port).
const api = process.env.ATREON_API ?? 'http://127.0.0.1:7401';

// Every build gets its own ID, compiled into the UI and written to
// `version.json`. An open page compares the two to notice an upgrade of the
// server it runs on and reload itself (see `src/lib/update.svelte.ts`).
const build = `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`;

function versionFile(): Plugin {
  return {
    name: 'atreon-version-file',
    apply: 'build',
    generateBundle() {
      this.emitFile({
        type: 'asset',
        fileName: 'version.json',
        source: `${JSON.stringify({ build })}\n`,
      });
    },
  };
}

export default defineConfig({
  plugins: [svelte(), versionFile()],
  define: {
    __ATREON_BUILD__: JSON.stringify(build),
  },
  server: {
    host: '127.0.0.1',
    proxy: {
      '/api': { target: api, ws: true },
    },
  },
  build: {
    outDir: 'dist',
    emptyOutDir: true,
  },
});
