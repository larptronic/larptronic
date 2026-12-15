import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

// GitHub Pages serves the site under /<repo>/; CI sets BASE_PATH accordingly.
export default defineConfig({
  base: process.env.BASE_PATH ?? '/',
  plugins: [react()],
  worker: { format: 'es' },
  // The compiler bundle locates its .wasm files relative to itself; keep it out of dep pre-bundling.
  optimizeDeps: { exclude: ['@yowasp/clang'] },
  server: { fs: { allow: ['..'] } },
});
