import react from '@vitejs/plugin-react';
import { defineConfig } from 'vite';
import manifest from './package.json' with { type: 'json' };

export default defineConfig({
  plugins: [react()],
  base: './',
  define: { 'import.meta.env.PACKAGE_VERSION': JSON.stringify(manifest.version) },
  clearScreen: false,
  server: {
    host: '127.0.0.1',
    port: 1420,
    strictPort: true,
    watch: { ignored: ['**/src-tauri/**'] },
  },
  build: {
    target: 'chrome105',
    rolldownOptions: {
      output: {
        codeSplitting: {
          groups: [{ name: 'fluent', test: /[\\/]node_modules[\\/]@(?:fluentui|griffel)[\\/]/ }],
        },
      },
    },
  },
});
