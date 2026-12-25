<script setup>
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { isTauri } from '@tauri-apps/api/core'
import Icon from './Icon.vue'
import { timedIndex } from './learning/video-transcript.js'
import { captionLines } from './learning/subtitle-file.js'

const props = defineProps({ src: String, transcript: Object })
const emit = defineEmits(['message', 'import'])
const frame = ref(null), video = ref(null)
const current = ref(0), duration = ref(0), playing = ref(false), failed = ref(false)
const volume = ref(1), muted = ref(false), speed = ref(1), mode = ref('bilingual'), fullscreen = ref(false)
const modes = [['bilingual', '双语'], ['en', '英文'], ['zh', '中文'], ['off', '关闭']]
const lines = computed(() => {
  const rows = props.transcript?.segments || []
  return captionLines(rows[timedIndex(rows, current.value)], mode.value)
})
let animation
function sync() {
  if (video.value) current.value = video.value.currentTime
}
function tick() {
  sync()
  if (playing.value) animation = requestAnimationFrame(tick)
}
function playback(active) {
  playing.value = active
  cancelAnimationFrame(animation)
  tick()
}
function clock(time) {
  const seconds = Math.floor(time)
  const pad = number => String(number).padStart(2, '0')
  const hours = Math.floor(seconds / 3600)
  return `${hours ? `${hours}:` : ''}${pad(Math.floor(seconds / 60) % 60)}:${pad(seconds % 60)}`
}
function seek(time) {
  video.value.currentTime = Math.max(0, Math.min(time, duration.value))
  sync()
}
function skip(offset) { seek(video.value.currentTime + offset) }
function toggle() {
  if (video.value.paused) video.value.play().catch(error => {
    if (error.name !== 'AbortError') emit('message', '播放失败，请检查视频格式和编码。')
  })
  else video.value.pause()
}
function changeVolume(value) {
  volume.value = Math.min(1, Math.max(0, value))
  muted.value = volume.value === 0
  video.value.volume = volume.value
}
function toggleMute() {
  if (!volume.value) changeVolume(0.5)
  else muted.value = !muted.value
}
async function toggleScreen() {
  try {
    if (isTauri()) {
      await getCurrentWindow().setFullscreen(!fullscreen.value)
      fullscreen.value = !fullscreen.value
    } else if (document.fullscreenElement) await document.exitFullscreen()
    else await frame.value.requestFullscreen()
  } catch { emit('message', '当前环境不支持全屏播放') }
}
function screenChanged() { fullscreen.value = document.fullscreenElement === frame.value }
function keyboard(event) {
  if (event.ctrlKey || event.altKey || event.metaKey || event.defaultPrevented || document.querySelector('dialog[open]')) return
  if (event.target.closest('select, input, textarea, [contenteditable], .video-learning-list') || (event.target.closest('button') && event.code === 'Space')) return
  const action = {
    Space: toggle, ArrowLeft: () => skip(-5), ArrowRight: () => skip(5),
    ArrowUp: () => changeVolume(volume.value + 0.05), ArrowDown: () => changeVolume(volume.value - 0.05),
    KeyM: toggleMute, KeyF: toggleScreen, Escape: () => { if (fullscreen.value && isTauri()) toggleScreen() }
  }[event.code]
  if (action) { event.preventDefault(); action() }
}
watch(() => props.transcript, () => { mode.value = 'bilingual' })
onMounted(() => {
  window.addEventListener('keydown', keyboard)
  document.addEventListener('fullscreenchange', screenChanged)
})
onBeforeUnmount(() => {
  cancelAnimationFrame(animation)
  window.removeEventListener('keydown', keyboard)
  document.removeEventListener('fullscreenchange', screenChanged)
  if (fullscreen.value && isTauri()) void getCurrentWindow().setFullscreen(false)
})
defineExpose({ video })
</script>

<template>
  <section ref="frame" class="player" :class="{ fullscreen }" aria-label="视频播放">
    <div class="screen">
      <video ref="video" :src="src" playsinline preload="metadata" :muted="muted" :playbackRate="speed"
        @play="playback(true)" @pause="playback(false)" @ended="playback(false)" @seeking="sync" @timeupdate="sync"
        @durationchange="duration = Number.isFinite(video?.duration) ? video.duration : 0"
        @click="toggle" @dblclick="toggleScreen" @error="failed = true" />
      <div v-if="failed" class="play-error">无法播放这个文件，请换用 H.264 / AAC 编码的 MP4 视频。</div>
      <button v-else-if="!playing" class="big-play" aria-label="播放视频" @click="toggle"><Icon name="play" :size="29" /></button>
      <div class="captions" aria-live="off"><span v-for="line in lines" :key="line">{{ line }}</span></div>
    </div>
    <div class="controls">
      <input class="timeline" type="range" min="0" :max="duration" step="0.01" :value="current" :disabled="!duration" aria-label="播放进度"
        :style="{ '--fill': `${duration ? current / duration * 100 : 0}%` }" @input="seek(Number($event.target.value))" />
      <div class="control-row">
        <button :title="playing ? '暂停 (空格)' : '播放 (空格)'" @click="toggle"><Icon :name="playing ? 'pause' : 'play'" /></button>
        <button title="后退 5 秒" @click="skip(-5)"><Icon name="back" /></button>
        <button title="前进 5 秒" @click="skip(5)"><Icon name="next" /></button>
        <span class="time">{{ clock(current) }} <span>/ {{ clock(duration) }}</span></span>
        <div class="spacer" />
        <button :title="muted ? '取消静音 (M)' : '静音 (M)'" @click="toggleMute"><Icon :name="muted ? 'muted' : 'volume'" /></button>
        <input class="volume" type="range" aria-label="音量" min="0" max="1" step="0.01" :value="muted ? 0 : volume"
          :style="{ '--fill': `${muted ? 0 : volume * 100}%` }" @input="changeVolume(Number($event.target.value))" />
        <select v-model.number="speed" title="播放倍速" aria-label="播放倍速">
          <option v-for="rate in [0.5, 0.75, 1, 1.25, 1.5, 1.75, 2]" :key="rate" :value="rate">{{ rate }}×</option>
        </select>
        <select v-if="transcript" v-model="mode" title="字幕显示" aria-label="字幕显示">
          <option v-for="[key, label] in modes" :key="key" :value="key">{{ label }}</option>
        </select>
        <button v-else title="导入字幕" @click="emit('import')"><Icon name="captions" /></button>
        <button :title="fullscreen ? '退出全屏 (F)' : '全屏 (F)'" @click="toggleScreen"><Icon :name="fullscreen ? 'shrink' : 'expand'" /></button>
      </div>
    </div>
  </section>
</template>
