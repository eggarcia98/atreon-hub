import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';

// During UI development, `pnpm dev` proxies API and terminal requests to a
// running `ai-manager serve` (default: the development instance port).
const api = process.env.AIM_API ?? 'http://127.0.0.1:7401';

export default defineConfig({
  plugins: [svelte()],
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
