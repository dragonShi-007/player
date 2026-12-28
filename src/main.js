import { createApp } from 'vue'
import { isTauri } from '@tauri-apps/api/core'
import { getCurrentWindow } from '@tauri-apps/api/window'
import './theme.css'

const view = isTauri() && getCurrentWindow().label === 'lyrics'
  ? import('./DesktopLyrics.vue')
  : import('./App.vue')
view.then(({ default: Component }) => createApp(Component).mount('#app'))
