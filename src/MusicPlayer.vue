<script setup>
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, watch } from 'vue'
import { Channel, invoke } from '@tauri-apps/api/core'
import { getCurrentWindow } from '@tauri-apps/api/window'
import Icon from './Icon.vue'
import MusicVisualizer from './MusicVisualizer.vue'
import { timedIndex } from './learning/video-transcript.js'
import { lyricLines } from './learning/subtitle-file.js'
import { bandCount, bandLevels } from './learning/spectrum.js'
import { playbackPosition } from './learning/playback-position.js'

const props = defineProps({ path: String, src: String, name: String, native: Boolean, transcript: Object, positionKey: String, autoNext: Boolean })
const position = playbackPosition(props.positionKey, props.autoNext)
const emit = defineEmits(['message', 'time', 'duration', 'ended'])
const audio = ref(null)
const frame = ref(null), deck = ref(null), record = ref(null)
const track = ref({ title: props.name.replace(/\.[^.]+$/, ''), artist: '', album: '' })
const current = ref(0), duration = ref(0), playing = ref(false), volume = ref(0.8), loading = ref(true), fullscreen = ref(false)
let previousVolume = 0.8
let poll, disposed = false, statusInFlight = false, playbackRevision = 0, reportedError = false, endedReported = false, visualizerRun = 0, audioContext, analyser, frequencyData, animationFrame
let angle = 0, spinSpeed = 0, spinFrame, spinPrevious = 0, bassAverage = 0, pulse = 0
const reducedMotion = typeof matchMedia === 'function' ? matchMedia('(prefers-reduced-motion: reduce)') : null
const visualizerLevels = shallowRef(Array(bandCount).fill(0))
const spectrumAvailable = ref(false)
const currentLyrics = computed(() => {
  const rows = props.transcript?.segments || []
  return lyricLines(rows[timedIndex(rows, current.value)], props.transcript?.language)
})

function clock(value) {
  const seconds = Math.max(0, Math.floor(value || 0))
  const pad = number => String(number).padStart(2, '0')
  const hours = Math.floor(seconds / 3600)
  return `${hours ? `${hours}:` : ''}${pad(Math.floor(seconds / 60) % 60)}:${pad(seconds % 60)}`
}
async function status() {
  if (!props.native || disposed || statusInFlight) return
  statusInFlight = true
  const requestRevision = playbackRevision
  try {
    const value = await invoke('audio_status')
    if (disposed || requestRevision !== playbackRevision) return
    current.value = Math.max(0, Number(value.current) || 0)
    duration.value = value.duration || duration.value
    emit('duration', duration.value)
    playing.value = value.playing || value.state === 3 || ([0, 1, 2].includes(value.state) && playing.value)
    if (value.state === 6 && !endedReported) {
      position.finish()
      endedReported = true
      emit('ended')
    } else if (value.state !== 6) endedReported = false
    if (value.state === 3 || value.state === 4) {
      const saved = position.restore(duration.value)
      if (saved) await seek(saved)
      else if (playing.value) position.save(current.value, duration.value)
    }
    if (value.state === 7 && !reportedError) {
      reportedError = true
      emit('message', '无法解码此音频文件，请检查文件是否完整或编码是否受支持。')
    }
  } catch (error) {
    if (!disposed && !reportedError) {
      reportedError = true
      emit('message', error.message || '音频播放内核不可用。')
    }
  } finally {
    statusInFlight = false
  }
}
async function toggle() {
  if (props.native) {
    const shouldPlay = !playing.value
    playbackRevision += 1
    playing.value = shouldPlay
    try {
      await invoke(shouldPlay ? 'audio_play' : 'audio_pause', shouldPlay ? {} : { paused: true })
    } catch (error) {
      playing.value = !shouldPlay
      emit('message', error.message || '无法控制音频播放。')
    }
  } else if (audio.value) {
    if (audio.value.paused) {
      try { await audioContext?.resume(); await audio.value.play() } catch { emit('message', '浏览器无法播放此音频文件。') }
    } else audio.value.pause()
  }
}
async function seek(value) {
  playbackRevision++
  current.value = Math.max(0, Math.min(duration.value, value))
  if (props.native) {
    try { await invoke('audio_seek', { seconds: current.value }) }
    catch (error) { emit('message', error.message || '无法跳转到指定位置。') }
    if (playing.value) void startNativeVisualizer()
  } else if (audio.value) audio.value.currentTime = current.value
  saveTime()
}
function saveTime() { position.save(current.value, duration.value, true) }
watch(current, value => emit('time', value), { immediate: true })
watch(duration, value => emit('duration', value), { immediate: true })
watch(playing, active => {
  if (active) position.replay()
  else saveTime()
  if (props.native) {
    if (active) void startNativeVisualizer()
    else void stopNativeVisualizer()
  } else if (!active) {
    visualizerLevels.value = Array(bandCount).fill(0)
  }
})
async function startNativeVisualizer() {
  if (disposed || !props.native || !playing.value) return
  const run = ++visualizerRun
  const channel = new Channel()
  channel.onmessage = levels => {
    if (disposed || run !== visualizerRun || !playing.value || !Array.isArray(levels) || levels.length !== bandCount) return
    spectrumAvailable.value = true
    visualizerLevels.value = levels.map(level => Math.max(0, Math.min(1, Number(level) || 0)))
  }
  try {
    await invoke('start_audio_visualizer', { path: props.path, seconds: current.value, onLevels: channel })
  } catch {
    if (run === visualizerRun) spectrumAvailable.value = false
  }
}
async function stopNativeVisualizer() {
  visualizerRun += 1
  spectrumAvailable.value = false
  visualizerLevels.value = Array(bandCount).fill(0)
  if (props.native) {
    try { await invoke('stop_audio_visualizer') } catch {}
  }
}
function animateBrowserSpectrum() {
  if (disposed) return
  if (analyser && playing.value) {
    spectrumAvailable.value = true
    analyser.getFloatFrequencyData(frequencyData)
    visualizerLevels.value = Array.from(bandLevels(frequencyData, audioContext.sampleRate))
  }
  animationFrame = requestAnimationFrame(animateBrowserSpectrum)
}
function spin(now) {
  spinFrame = undefined
  if (disposed || !record.value || !deck.value) return
  const seconds = Math.min(0.05, Math.max(0, (now - spinPrevious) / 1000))
  spinPrevious = now
  const still = reducedMotion?.matches
  const target = playing.value && !still ? 48 : 0
  spinSpeed += (target - spinSpeed) * (1 - Math.exp(-seconds / (target ? 0.7 : 1.1)))
  angle = (angle + spinSpeed * seconds) % 360
  record.value.style.transform = `rotate(${angle.toFixed(2)}deg)`
  let bass = 0
  if (target) {
    for (let index = 0; index < 10; index += 1) bass += visualizerLevels.value[index] || 0
    bass /= 10
  }
  bassAverage += (bass - bassAverage) * (1 - Math.exp(-seconds / 0.6))
  const hit = Math.min(1, Math.max(0, (bass - bassAverage) * 4))
  pulse += (hit - pulse) * (1 - Math.exp(-seconds / (hit > pulse ? 0.025 : 0.16)))
  deck.value.style.setProperty('--beat', pulse.toFixed(3))
  if (target || spinSpeed > 0.3 || pulse > 0.01) spinFrame = requestAnimationFrame(spin)
}
function wakeSpin() {
  if (spinFrame) return
  spinPrevious = performance.now()
  spinFrame = requestAnimationFrame(spin)
}
watch(playing, wakeSpin)
async function setVolume(value) {
  volume.value = Math.max(0, Math.min(1, value))
  if (volume.value > 0) previousVolume = volume.value
  if (props.native) {
    try { await invoke('audio_set_volume', { volume: Math.round(volume.value * 100) }) }
    catch (error) { emit('message', error.message || '无法调整音量。') }
  } else if (audio.value) audio.value.volume = volume.value
}
async function toggleMute() {
  await setVolume(volume.value > 0 ? 0 : previousVolume || 0.5)
}
async function toggleScreen() {
  try {
    if (props.native) {
      await getCurrentWindow().setFullscreen(!fullscreen.value)
      fullscreen.value = !fullscreen.value
    } else if (document.fullscreenElement) await document.exitFullscreen()
    else await frame.value.requestFullscreen()
  } catch { emit('message', '当前环境暂不支持全屏播放。') }
}
function screenChanged() {
  if (!props.native) fullscreen.value = !!document.fullscreenElement
}
function keyboard(event) {
  if (event.ctrlKey || event.metaKey || event.altKey || event.defaultPrevented || document.querySelector('dialog[open]')) return
  if (event.target.closest('select, input, textarea, [contenteditable], button') && event.code === 'Space') return
  if (event.target.closest('select, input, textarea, [contenteditable]')) return
  if (event.code === 'Space') { event.preventDefault(); void toggle() }
  else if (event.code === 'ArrowLeft') { event.preventDefault(); void seek(current.value - 5) }
  else if (event.code === 'ArrowRight') { event.preventDefault(); void seek(current.value + 5) }
  else if (event.code === 'ArrowUp') { event.preventDefault(); void setVolume(volume.value + 0.05) }
  else if (event.code === 'ArrowDown') { event.preventDefault(); void setVolume(volume.value - 0.05) }
  else if (event.code === 'KeyM') { event.preventDefault(); void toggleMute() }
  else if (event.code === 'KeyF') { event.preventDefault(); void toggleScreen() }
  else if (event.code === 'Escape' && fullscreen.value && props.native) { void toggleScreen() }
}
function htmlStatus() {
  if (!audio.value) return
  current.value = audio.value.currentTime || 0
  if (Number.isFinite(audio.value.duration)) duration.value = audio.value.duration
  emit('duration', duration.value)
  playing.value = !audio.value.paused
  const saved = position.restore(duration.value)
  if (saved) void seek(saved)
  else if (playing.value) position.save(current.value, duration.value)
}
onMounted(async () => {
  window.addEventListener('pagehide', saveTime)
  window.addEventListener('keydown', keyboard)
  document.addEventListener('fullscreenchange', screenChanged)
  if (props.native) {
    try {
      track.value = await invoke('open_local_audio', { path: props.path })
      if (disposed) return
      duration.value = track.value.duration || 0
      playbackRevision += 1
      playing.value = true
      poll = setInterval(status, 300)
      await status()
      if (disposed) return
      try { await invoke('audio_set_volume', { volume: Math.round(volume.value * 100) }) }
      catch (error) { emit('message', error.message || '无法调整音量。') }
    } catch (error) {
      if (!disposed) emit('message', error.message || '无法打开本地音频，请检查 LibVLC 运行库。')
      playing.value = false
    }
  } else if (audio.value && 'AudioContext' in window) {
    try {
      audioContext = new AudioContext()
      analyser = audioContext.createAnalyser()
      analyser.fftSize = 2048
      analyser.smoothingTimeConstant = 0.3
      frequencyData = new Float32Array(analyser.frequencyBinCount)
      audioContext.createMediaElementSource(audio.value).connect(analyser)
      analyser.connect(audioContext.destination)
      animationFrame = requestAnimationFrame(animateBrowserSpectrum)
    } catch {
      spectrumAvailable.value = false
    }
  }
  loading.value = false
})
onBeforeUnmount(() => {
  saveTime()
  window.removeEventListener('pagehide', saveTime)
  disposed = true
  clearInterval(poll)
  cancelAnimationFrame(animationFrame)
  cancelAnimationFrame(spinFrame)
  if (props.native) void stopNativeVisualizer()
  else void audioContext?.close()
  window.removeEventListener('keydown', keyboard)
  document.removeEventListener('fullscreenchange', screenChanged)
  if (fullscreen.value && props.native) void getCurrentWindow().setFullscreen(false)
  if (!props.native && audio.value) { audio.value.pause(); audio.value.removeAttribute('src'); audio.value.load() }
})
defineExpose({ seek })
</script>

<template>
  <section ref="frame" class="music-player" :class="{ fullscreen }" aria-label="本地音乐播放器">
    <audio v-if="!native" ref="audio" :src="src" preload="metadata" @loadedmetadata="htmlStatus" @timeupdate="htmlStatus" @play="playing = true" @pause="playing = false" @ended="position.finish(); playing = false; emit('ended')" @error="emit('message', '浏览器无法解码此音频文件。')" />
    <img v-if="track.artwork" class="music-backdrop" :src="track.artwork" alt="" @error="track.artwork = null" />
    <div class="music-content">
      <div ref="deck" class="music-deck" :class="{ playing }">
        <MusicVisualizer :levels="visualizerLevels" :active="playing" :measured="spectrumAvailable" />
        <button class="music-record-button" :title="playing ? '点击暂停' : '点击播放'" :aria-label="playing ? '暂停音乐' : '播放音乐'" :aria-pressed="playing" :disabled="loading" @click="toggle">
          <span ref="record" class="music-record">
            <span class="music-record-label">
              <img v-if="track.artwork" class="music-cover" :src="track.artwork" alt="" />
              <Icon v-else name="music" :size="30" />
            </span>
          </span>
        </button>
      </div>
      <div class="music-details">
        <h1 :title="track.title">{{ track.title }}</h1>
        <p v-if="loading">正在读取本地音频…</p>
        <p v-else>{{ track.artist || '未知艺术家' }}<template v-if="track.album"> · {{ track.album }}</template></p>
        <div v-if="transcript" class="music-current-lyrics" aria-live="off">
          <span v-for="line in currentLyrics" :key="line">{{ line }}</span>
        </div>
      </div>
    </div>
    <div class="music-controls">
      <input class="timeline" type="range" min="0" :max="duration" step="0.1" :value="current" :disabled="!duration" aria-label="播放进度" :style="{ '--fill': `${duration ? current / duration * 100 : 0}%` }" @input="seek(Number($event.target.value))" />
      <div class="music-control-row">
        <span class="time">{{ clock(current) }} <span>/ {{ clock(duration) }}</span></span>
        <div class="spacer" />
        <button title="后退 5 秒" @click="seek(current - 5)"><Icon name="back" /></button>
        <button class="music-play" :title="playing ? '暂停 (空格)' : '播放 (空格)'" :disabled="loading" @click="toggle"><Icon :name="playing ? 'pause' : 'play'" /></button>
        <button title="前进 5 秒" @click="seek(current + 5)"><Icon name="next" /></button>
        <div class="spacer" />
        <button :title="volume === 0 ? '取消静音 (M)' : '静音 (M)'" @click="toggleMute"><Icon :name="volume === 0 ? 'muted' : 'volume'" /></button>
        <input class="volume" type="range" aria-label="音量" min="0" max="1" step="0.01" :value="volume" :style="{ '--fill': `${volume * 100}%` }" @input="setVolume(Number($event.target.value))" />
        <button :title="fullscreen ? '退出全屏 (F)' : '全屏 (F)'" @click="toggleScreen"><Icon :name="fullscreen ? 'shrink' : 'expand'" /></button>
      </div>
    </div>
  </section>
</template>
