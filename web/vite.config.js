import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';

const apiProxy = {
  "/api": {
    target: process.env.ARA_API_PROXY || "http://127.0.0.1:8766",
    changeOrigin: true,
  },
};

export default defineConfig({
  plugins: [svelte()],
  // Local dev/preview proxies the Rust API so it never silently falls back to
  // the static demo snapshot (`web/public/data/mvp_hourly.json`).
  server: { proxy: apiProxy },
  preview: { proxy: apiProxy },
  build: {
    outDir: 'dist',
    emptyOutDir: true,
    rollupOptions: {
      output: {
        manualChunks: {
          maplibre: ['maplibre-gl'],
        },
      },
    },
  },
});
