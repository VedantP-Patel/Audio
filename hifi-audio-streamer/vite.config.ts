import { defineConfig } from 'vite';
import { resolve } from 'path';
import { VitePWA } from 'vite-plugin-pwa';

export default defineConfig({
  root: 'src',
  publicDir: '../public',
  plugins: [
    VitePWA({
      selfDestroying: true,
      registerType: 'autoUpdate',
      devOptions: {
        enabled: true
      },
      workbox: {
        globPatterns: ['**/*.{js,css,html,png,svg,json,wasm}'],
        // We need COOP/COEP headers for SharedArrayBuffer in the service worker too
        // but Workbox doesn't set headers. The server (Caddy/Rust/Vite) sets headers for requests.
        // It's important to increase the max size if WASM or JS are large
        maximumFileSizeToCacheInBytes: 5000000
      },
      manifest: {
        name: 'HiFi Audio Streamer',
        short_name: 'HiFi Audio',
        description: 'Audiophile-grade lossless audio streamer.',
        theme_color: '#0b0f19',
        background_color: '#0b0f19',
        display: 'standalone',
        icons: [
          // Since we don't have real icons yet, we can specify placeholders 
          // or use the favicon if it exists. 
          // (PWA typically requires at least a 192x192 and 512x512 icon).
          // We will point to a generic path so it doesn't fail, but user must provide them later.
          {
            src: '/favicon.ico',
            sizes: '192x192',
            type: 'image/x-icon'
          }
        ]
      }
    })
  ],
  build: {
    outDir: '../dist',
    emptyOutDir: true,
    rollupOptions: {
      input: {
        main: resolve(__dirname, 'src/index.html'),
        receiver: resolve(__dirname, 'src/receiver.html'),
        broadcaster: resolve(__dirname, 'src/broadcaster.html'),
      }
    }
  },
  server: {
    port: 5173,
    strictPort: true,
    headers: {
      'Cross-Origin-Opener-Policy': 'same-origin',
      'Cross-Origin-Embedder-Policy': 'require-corp',
    }
  },
  worker: {
    format: 'es'
  }
});

