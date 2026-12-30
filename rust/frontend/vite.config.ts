import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'
import tailwindcss from '@tailwindcss/vite'

export default defineConfig({
  plugins: [vue(), tailwindcss()],
  clearScreen: false,
  build: {
    target: 'es2022',
    rollupOptions: {
      output: {
        manualChunks(id) {
          if (id.includes('/zrender/')) return 'canvas'
          if (id.includes('/echarts/')) return 'plot'
        },
      },
    },
  },
  server: { strictPort: true, host: '127.0.0.1', port: 5173 },
})
