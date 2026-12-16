import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'
import { resolve } from 'node:path'

export default defineConfig({
  root: resolve(__dirname, 'app/frontend/renderer'),
  base: './',
  plugins: [react()],
  build: {
    outDir: resolve(__dirname, 'app/frontend/dist'),
    emptyOutDir: true,
    target: 'safari16'
  },
  server: {
    port: 5188,
    strictPort: true
  }
})
