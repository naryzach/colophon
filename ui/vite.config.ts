import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';

// The editor backend (`colophon serve --dev`) listens on 8792; Vite proxies to it so the UI
// can use same-origin URLs in development and in production alike.
const api = { target: 'http://127.0.0.1:8792', changeOrigin: true };

export default defineConfig({
  plugins: [svelte()],
  server: {
    port: 5173,
    strictPort: true,
    proxy: { '/api': api, '/assets': api, '/preview': api, '/upload': api },
  },
  // The backend serves project files under /assets/, so the UI's own bundle must live elsewhere.
  build: { outDir: 'dist', assetsDir: 'app', chunkSizeWarningLimit: 1200 },
});
