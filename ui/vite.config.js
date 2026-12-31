import { defineConfig } from 'vite'
export default defineConfig({
  build: {
    assetsInlineLimit: 1000000,
    rolldownOptions: { output: { entryFileNames: 'viewer.js', assetFileNames: 'viewer.[ext]' } },
  },
})
