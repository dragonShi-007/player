<script setup>
import { computed, onBeforeUnmount, onMounted, reactive, ref, shallowReactive, shallowRef, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { listen, emitTo } from '@tauri-apps/api/event'
import { availableMonitors, currentMonitor, primaryMonitor, getCurrentWindow, PhysicalPosition, PhysicalSize } from '@tauri-apps/api/window'
import { fontOptions, fonts, lyricFamily, weights, lyricBounds, lyricStyle, readPreference, savePreference } from './learning/lyric-window.js'
import { miniBounds } from './learning/mini-window.js'
import MiniPlayer from './MiniPlayer.vue'
import KaraokeDisplay from './KaraokeDisplay.vue'
import { provideLyricClock } from './useLyricClock.js'
import { lyricModes } from './learning/karaoke.js'
import Icon from './Icon.vue'

const win = getCurrentWindow()
const mini = ref(false), pinned = ref(true), song = shallowRef({}), duration = ref(0)
const boundsKey = () => mini.value ? 'mini-player-bounds' : 'desktop-lyrics-bounds'
async function togglePin() {
  await win.setAlwaysOnTop(!pinned.value)
  pinned.value = !pinned.value
}
const prefs = reactive(lyricStyle(readPreference('desktop-lyrics-style')))
const current = ref(0), playing = ref(false), locked = ref(false), settings = ref(false)
const rows = shallowReactive([]), language = ref('')
const mode = ref('ktv'), delay = ref(0), lowPower = ref(false)
provideLyricClock(current, playing, delay, lowPower)
const cleanup = []
let timer, saveTimer, polling = false, version = 0
const control = action => emitTo('main', 'lyrics-control', action)
const installed = shallowRef([]), query = ref(''), loadingFonts = ref(false)
const textStyle = computed(() => ({
  color: prefs.color, fontFamily: lyricFamily(prefs.font), fontWeight: prefs.weight,
  letterSpacing: prefs.spacing + 'px',
  filter: prefs.shadow ? 'drop-shadow(0 2px 2px #000b) drop-shadow(0 0 5px #0009)' : 'none',
  WebkitTextStroke: prefs.outline ? '0.55px #101320c0' : '0px'
}))
const selectedFont = computed(() => installed.value.find(item => item.id === prefs.font))
const matching = computed(() => {
  const term = query.value.trim().toLowerCase()
  if (!term) return installed.value
  return installed.value.filter(({ family, label }) => (family + ' ' + label).toLowerCase().includes(term))
})
watch(settings, async open => {
  query.value = ''
  if (!open || loadingFonts.value) return
  loadingFonts.value = true
  try { installed.value = fontOptions(await invoke('lyric_fonts')) }
  catch { /* Preset stacks are still usable without the system list. */ }
  finally { loadingFonts.value = false }
})
function pickMatch(event) {
  if (event.isComposing || !query.value.trim() || !matching.value.length) return
  prefs.font = matching.value[0].id
  query.value = ''
}
function resetStyle() {
  query.value = ''
  Object.assign(prefs, lyricStyle())
}
watch(prefs, value => savePreference('desktop-lyrics-style', value))
function changeSize(amount) { prefs.size = Math.max(16, Math.min(68, prefs.size + amount)) }
function drag(e) {
  if (e.button === 0 && !locked.value && !e.target.closest('button, input, .preferences')) void win.startDragging()
}
async function saveBounds() {
  const key = boundsKey()
  const [pos, size, monitor, scale] = await Promise.all([win.outerPosition(), win.innerSize(), currentMonitor(), win.scaleFactor()])
  savePreference(key, {
    x: pos.x, y: pos.y, width: size.width / scale, height: size.height / scale, monitor: monitor?.name
  })
}
function moved() {
  if (resizing) return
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
    duration.value = status.duration || 0
    current.value = status.current
    playing.value = status.playing || status.state === 3
  } catch { playing.value = false }
  finally { polling = false }
}
function receive({ payload }) {
  if (payload.reset) {
    version = payload.version
    language.value = payload.language
    rows.length = 0
    void sync()
  }
  if (version !== payload.version) return
  if ('song' in payload) song.value = payload.song || {}
  if (typeof payload.mini === 'boolean' && (firstLayout || mini.value !== payload.mini)) {
    firstLayout = false
    clearTimeout(saveTimer)
    mini.value = payload.mini
    settings.value = false
    layout = layout.then(() => restoreWindow(payload.mini)).catch(() => control('layout-error'))
  }
  if (payload.lowPower !== undefined) lowPower.value = payload.lowPower
  if (payload.mode) mode.value = payload.mode
  if (payload.delay !== undefined) delay.value = payload.delay
  if (payload.locked !== undefined) {
    locked.value = payload.locked
    if (payload.locked) settings.value = false
  }
  if (payload.rows) payload.rows.forEach((row, i) => { rows[payload.start + i] = row })
}
let firstLayout = true, layout = Promise.resolve(), resizing = false
async function restoreWindow(wantMini) {
  if (mini.value !== wantMini) return
  resizing = true
  try {
    if (!mini.value && !pinned.value) await togglePin()
    const saved = readPreference(boundsKey())
    const [monitors, primary] = await Promise.all([availableMonitors(), primaryMonitor()])
    const bounds = (wantMini ? miniBounds : lyricBounds)(saved, monitors, primary)
    if (!bounds) throw Error('无法读取显示器信息')
    if (!wantMini) await win.setResizable(true)
    await win.setSize(new PhysicalSize(bounds.width, bounds.height))
    await win.setPosition(new PhysicalPosition(bounds.x, bounds.y))
    await win.setMaximizable(!wantMini)
    if (wantMini) await win.setResizable(false)
    if (wantMini !== mini.value) return
    await win.show()
    if (wantMini && mini.value) await control('mini-visible')
  } finally {
    resizing = false
  }
}
function keydown(event) {
  if (mini.value && event.key === 'Escape') void close()
}
onMounted(async () => {
  window.addEventListener('keydown', keydown)
  cleanup.push(await listen('lyrics-data', receive))
  try { cleanup.push(await win.onMoved(moved), await win.onResized(moved)) }
  finally {
    await control('ready')
    timer = setInterval(sync, 250)
  }
})
onBeforeUnmount(() => {
  window.removeEventListener('keydown', keydown)
  clearInterval(timer)
  clearTimeout(saveTimer)
  cleanup.forEach(stop => stop())
})
</script>

<template>
  <MiniPlayer v-if="mini" :song="song" :rows="rows" :language="language" :playing="playing" :current="current" :duration="duration" :pinned="pinned"
    @control="control" @pin="togglePin" @close="close" @drag="drag" />
  <main v-else class="overlay" :class="{ locked, settings, 'low-power': lowPower }" :style="{ '--opacity': prefs.opacity / 100 }"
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
      <div class="sample" :style="{ '--shade': prefs.opacity / 100 }">
        <div class="sample-text" :style="textStyle">你好，世界<br /><span>Hello, World</span></div>
        <small>{{ fonts[prefs.font]?.[0] || selectedFont?.label || prefs.font.slice(6) }} · {{ prefs.size }} px</small>
      </div>
      <div class="style-fields">
        <div class="font-fields">
          <select aria-label="歌词字体" v-model="prefs.font">
            <optgroup label="字体搭配">
              <option v-for="([label], id) in fonts" :key="id" :value="id">{{ label }}</option>
            </optgroup>
            <option v-if="prefs.font.startsWith('local:') && !matching.includes(selectedFont)" :value="prefs.font">
              {{ selectedFont?.label || prefs.font.slice(6) }}
            </option>
            <optgroup v-if="matching.length" :label="'本机字体 · ' + matching.length">
              <option v-for="item in matching" :key="item.id" :value="item.id">{{ item.label }}</option>
            </optgroup>
          </select>
          <input v-model="query" type="search" aria-label="搜索本机字体" :disabled="!installed.length"
            @keydown.enter="pickMatch" @keydown.esc.stop="query = ''"
            :placeholder="loadingFonts ? '读取本机字体…' : installed.length ? '搜索本机字体 (' + installed.length + ')' : '使用字体搭配'" />
          <select aria-label="字重" v-model.number="prefs.weight">
            <option v-for="(label, value) in weights" :key="value" :value="value">{{ label }}</option>
          </select>
          <select aria-label="歌词模式" :value="mode" @change="control({ mode: $event.target.value })">
            <option v-for="(label,id) in lyricModes" :key="id" :value="id">{{ label }}</option>
          </select>
        </div>
        <div class="sliders">
          <label>字号<input type="range" min="16" max="68" v-model.number="prefs.size" /><output>{{ prefs.size }}</output></label>
          <label>字距<input type="range" min="0" max="5" step=".5" v-model.number="prefs.spacing" /><output>{{ prefs.spacing }}</output></label>
          <label>背景<input type="range" min="0" max="95" v-model.number="prefs.opacity" /><output>{{ prefs.opacity }}%</output></label>
        </div>
        <div class="style-actions">
          <label>颜色<input type="color" v-model="prefs.color" /></label>
          <label><input type="checkbox" v-model="prefs.outline" />描边</label>
          <label><input type="checkbox" v-model="prefs.shadow" />阴影</label>
          <small v-if="query.trim()" role="status">{{ matching.length ? '回车选用 ' + matching[0].label : '没有匹配字体' }}</small>
          <button @click="resetStyle">重置</button>
        </div>
      </div>
    </div>
    <div v-else class="words" :style="[textStyle, { fontSize: prefs.size + 'px' }]">
      <KaraokeDisplay :rows="rows" :mode="mode" :language="language" desktop />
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
.words { text-align:center; display:flex; flex-direction:column; justify-content:safe center; height:100%; line-height:1.3; white-space:pre-line; overflow-wrap:anywhere; overflow-y:auto; scrollbar-width:none; }
.words { --unsung:#eeeef8dc; --spark:#fff; }
.words :is(.alternate,.immersive) { font-size:.86em; }
.words :deep(.neighbor) { color:#f4f5fb; font-weight:500; }
.words, .sample-text { font-synthesis:weight; font-kerning:normal; paint-order:stroke fill; }
.preferences {
  height:100%; display:grid; grid-template-columns: minmax(155px, 24%) minmax(0,1fr); gap:14px;
  background:#171921fa; cursor:default; border:1px solid #ffffff1f; border-radius:14px;
  padding:10px 14px 10px 10px; overflow:auto; font-size:13px; accent-color:#ffda92;
}
.sample {
  display:flex; flex-direction:column; gap:7px; justify-content:center; align-items:center; padding:6px;
  border-radius:9px; text-align:center; overflow:hidden;
  background:linear-gradient(rgba(14,16,24,var(--shade)),rgba(14,16,24,var(--shade))),
    radial-gradient(ellipse at top left,#73576b,transparent 78%),linear-gradient(145deg,#403248,#1d3148);
}
.sample-text { font-size:clamp(17px,2.35vw,23px); line-height:1.32; white-space:nowrap; }
.preferences small { color:#d6d4dd; font-size:11px; max-width:100%; white-space:nowrap; overflow:hidden; text-overflow:ellipsis; }
.style-fields { display:grid; gap:5px; align-content:space-evenly; }
.font-fields, .sliders { display:grid; gap:8px; grid-template-columns:minmax(0,1.2fr) minmax(0,1.3fr) 78px 114px; }
.sliders { grid-template-columns:repeat(3,minmax(0,1fr)); }
.style-actions, .preferences label { display:flex; gap:6px; align-items:center; white-space:nowrap; }
.style-actions { gap:16px; flex-wrap:wrap; }
.preferences :is(select,input[type=search],button) {
  background:#ffffff10; color:#f4f4f8; min-width:0; width:100%; border-radius:7px; height:29px;
  padding:3px 7px; border:1px solid #ffffff19; font-size:12px;
}
.preferences :is(select,button):hover { background:#ffffff20; color:#ffda92; }
.preferences option, .preferences optgroup { background:#21232c; color:white; }
.style-actions small { flex:1; min-width:0; }
.preferences input[type=search]::placeholder { color:#c1c0ca; }
.preferences .style-actions button { width:auto; margin-left:auto; padding-inline:12px; }
.preferences input[type=range] { width:0; min-width:36px; flex:1; background:#ffffff36; height:4px; border-radius:2px; }
.preferences input[type=range]::-webkit-slider-thumb { background:#ffda92; }
.preferences input[type=color] { padding:0; width:30px; height:24px; background:none; border:0; cursor:pointer; }
.preferences input[type=checkbox] { margin:0; accent-color:#ffda92; }
.preferences output { min-width:28px; font-size:12px; font-variant-numeric:tabular-nums; color:#ffe0a8; }
@media(max-width:740px) {
  .preferences { grid-template-columns:minmax(0,1fr); gap:8px; }
  .sample { flex-direction:row; }
  .sample br { display:none; }
  .sample-text span { margin-left:6px; }
  .sample-text { font-size:16px; }
  .style-fields { gap:9px; }
}
@media(max-width:530px) {
  .font-fields { grid-template-columns:repeat(2,minmax(0,1fr)); }
  .sliders { grid-template-columns:1fr; gap:13px; }
  .style-actions { gap:10px; }
}
</style>
