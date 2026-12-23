import { defineConfig } from 'vite';

export default defineConfig({
  build: { target: 'safari17', chunkSizeWarningLimit: 4000 },
  worker: { format: 'es' },
});
