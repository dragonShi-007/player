import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'

// Tauri 开发模式固定端口，tauri.conf.json 的 devUrl 指向这里。
// src-tauri/ 下有几百 MB 的运行时和 target 目录，不能让 Vite 去监听。
export default defineConfig({
  plugins: [vue()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: '127.0.0.1',
    watch: { ignored: ['**/src-tauri/**', '**/worker/**', '**/.runtime-cache/**'] }
  },
  build: { target: 'es2021', outDir: 'dist', emptyOutDir: true }
})
