<script setup>
import { onBeforeUnmount, onMounted, reactive, ref, shallowReactive, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { listen, emitTo } from '@tauri-apps/api/event'
import { availableMonitors, currentMonitor, primaryMonitor, getCurrentWindow, PhysicalPosition, PhysicalSize } from '@tauri-apps/api/window'
import { fonts, families, lyricBounds, lyricStyle, readPreference, savePreference } from './learning/lyric-window.js'
import KaraokeDisplay from './KaraokeDisplay.vue'
import { provideLyricClock } from './useLyricClock.js'
import { lyricModes } from './learning/karaoke.js'
import Icon from './Icon.vue'

const win = getCurrentWindow()
const prefs = reactive(lyricStyle(readPreference('desktop-lyrics-style')))
const current = ref(0), playing = ref(false), locked = ref(false), settings = ref(false)
const rows = shallowReactive([]), language = ref(''), name = ref('')
const mode = ref('ktv'), delay = ref(0), lowPower = ref(false)
provideLyricClock(current, playing, delay, lowPower)
const cleanup = []
let timer, saveTimer, polling = false, version = 0
const control = action => emitTo('main', 'lyrics-control', action)
watch(prefs, value => savePreference('desktop-lyrics-style', value))
function changeSize(amount) { prefs.size = Math.max(16, Math.min(68, prefs.size + amount)) }
function drag(e) {
  if (e.button === 0 && !locked.value && !e.target.closest('button, input, select, label')) void win.startDragging()
}
async function saveBounds() {
  const [pos, size, monitor, scale] = await Promise.all([win.outerPosition(), win.innerSize(), currentMonitor(), win.scaleFactor()])
  savePreference('desktop-lyrics-bounds', {
    x: pos.x, y: pos.y, width: size.width / scale, height: size.height / scale, monitor: monitor?.name
  })
}
function moved() {
  clearTimeout(saveTimer)
  saveTimer = setTimeout(() => saveBounds().catch(() => {}), 150)
}
async function close() {
  await saveBounds().catch(() => {})
  await control('close')
}
async function sync() {
  if (polling) return
  polling = true
  const revision = version
  try {
    const status = await invoke('audio_status')
    if (revision !== version) return
    current.value = status.current
    playing.value = status.playing || status.state === 3
  } catch { playing.value = false }
  finally { polling = false }
}
function receive({ payload }) {
  if (payload.reset) {
    version = payload.version
    name.value = payload.name
    language.value = payload.language
    rows.length = 0
    void sync()
  }
  if (version !== payload.version) return
  if (payload.lowPower !== undefined) lowPower.value = payload.lowPower
  if (payload.mode) mode.value = payload.mode
  if (payload.delay !== undefined) delay.value = payload.delay
  if (payload.locked !== undefined) {
    locked.value = payload.locked
    settings.value = false
  }
  if (payload.rows) payload.rows.forEach((row, i) => { rows[payload.start + i] = row })
}
onMounted(async () => {
  cleanup.push(await listen('lyrics-data', receive))
  try {
    const bounds = lyricBounds(readPreference('desktop-lyrics-bounds'), await availableMonitors(), await primaryMonitor())
    if (bounds) {
      await win.setPosition(new PhysicalPosition(bounds.x, bounds.y))
      await win.setSize(new PhysicalSize(bounds.width, bounds.height))
    }
    cleanup.push(await win.onMoved(moved), await win.onResized(moved))
  } finally {
    await control('ready')
    await win.show()
    timer = setInterval(sync, 250)
  }
})
onBeforeUnmount(() => {
  clearInterval(timer)
  clearTimeout(saveTimer)
  cleanup.forEach(stop => stop())
})
</script>

<template>
  <main class="overlay" :class="{ locked, settings, 'low-power': lowPower }" :style="{ '--opacity': prefs.opacity / 100 }"
    @mousedown="drag" @keydown.esc="settings ? settings = false : close()">
    <nav aria-label="桌面歌词控制">
      <button title="锁定并穿透鼠标" @click="control('lock')"><Icon name="lock" /></button>
      <button title="上一首" @click="control('previous')"><Icon name="previousSong" /></button>
      <button :title="playing ? '暂停' : '播放'" @click="control('toggle')"><Icon :name="playing ? 'pause' : 'play'" /></button>
      <button title="下一首" @click="control('next')"><Icon name="nextSong" /></button>
      <button title="减小字号" @click="changeSize(-2)">A−</button>
      <button title="增大字号" @click="changeSize(2)">A+</button>
      <button title="歌词样式" :aria-pressed="settings" @click="settings = !settings"><Icon name="sliders" /></button>
      <button title="关闭桌面歌词" @click="close"><Icon name="close" /></button>
    </nav>
    <div v-if="settings" class="preferences">
      <select aria-label="歌词模式" :value="mode" @change="control({ mode: $event.target.value })">
        <option v-for="(label,id) in lyricModes" :key="id" :value="id">{{ label }}</option>
      </select>
      <select aria-label="歌词字体" v-model="prefs.font"><option v-for="(label, id) in fonts" :key="id" :value="id">{{ label }}</option></select>
      <label>颜色<input type="color" v-model="prefs.color" /></label>
      <label>背景<input type="range" min="0" max="95" v-model.number="prefs.opacity" />{{ prefs.opacity }}%</label>
      <label><input type="checkbox" v-model="prefs.outline" />描边</label>
      <label><input type="checkbox" v-model="prefs.shadow" />阴影</label>
      <button @click="Object.assign(prefs, lyricStyle())">重置</button>
    </div>
    <div v-else class="words" :style="{ color: prefs.color, fontFamily: families[prefs.font], fontSize: prefs.size + 'px',
      filter: prefs.shadow ? 'drop-shadow(0 2px 3px #000) drop-shadow(0 0 6px #0009)' : 'none', WebkitTextStroke: prefs.outline ? '0.75px #000b' : '0px' }">
      <KaraokeDisplay :rows="rows" :mode="mode" :language="language" :placeholder="name || '桌面歌词'" />
    </div>
    <button v-if="!locked" class="resize" title="拖动调整歌词窗口大小" @mousedown.left.stop="win.startResizeDragging('SouthEast')">◢</button>
  </main>
</template>

<style>
html, body, #app { background: transparent !important; height: 100%; overflow: hidden; color-scheme: dark; }
</style>
<style scoped>
.overlay { --opacity: 0; width:100%; height:100%; color:white; background:rgba(14,16,24,var(--opacity)); border-radius:16px; padding:40px 15px 8px; position:relative; user-select:none; cursor:move; }
.overlay:not(.locked):hover, .overlay.settings { box-shadow:inset 0 0 0 1px #ffffff42; background:rgba(14,16,24,max(.32,var(--opacity))); }
nav { position:absolute; top:4px; left:50%; transform:translateX(-50%); display:flex; align-items:center; gap:3px; padding:2px 7px; background:#171921ef; border:1px solid #ffffff25; border-radius:30px; }
nav, .resize { opacity:0; transition:opacity .16s; }
.overlay:not(.locked):is(:hover, .settings) :is(nav,.resize) { opacity:1; }
nav:focus-within:has(:focus-visible) { opacity:1; }
.locked nav { display:none; }
button { width:34px; height:30px; padding:5px; color:white; font-weight:600; }
button[aria-pressed=true], button:hover { color:#f7db98; background:#ffffff20; }
.resize { position:absolute; right:0; bottom:0; cursor:nwse-resize; }
.words { text-align:center; display:flex; flex-direction:column; justify-content:safe center; height:100%; font-weight:750; line-height:1.3; white-space:pre-line; overflow-wrap:anywhere; overflow-y:auto; scrollbar-width:none; }
.words { --unsung:#eeeef8dc; --spark:#fff; }
.words :is(.alternate,.immersive) { font-size:.86em; }
.preferences { height:100%; display:flex; flex-wrap:wrap; gap:8px 14px; justify-content:center; align-content:safe center; align-items:center; background:#191c24f5; cursor:default; border-radius:12px; padding:6px; overflow:auto; }
.preferences label { display:flex; gap:6px; align-items:center; font-size:13px; }
.preferences input[type=range] { width:86px; }
.preferences input[type=color] { width:32px; }
.preferences select, .preferences button { background:#ffffff14; width:auto; }
</style>
