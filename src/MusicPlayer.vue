<script>
// A moving estimate survives track changes, but never persists device timing to disk.
let warmupMs = 140
</script>
<script setup>
import { computed, inject, toRef, onBeforeUnmount, onMounted, ref, shallowRef, watch } from 'vue'
import { Channel, invoke } from '@tauri-apps/api/core'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { claim, Gapless, pass } from './learning/gapless.js'
import Icon from './Icon.vue'
import { playbackOptions, frequencies, handoff } from './learning/playback-options.js'
import { clock } from './learning/media-format.js'
import MusicVisualizer from './MusicVisualizer.vue'
import MusicStage from './MusicStage.vue'
import { coverHue, musicOptions, orders, themes, visualizers } from './learning/music-player.js'
import './music.css'
import { lyricModes, limitOffset } from './learning/karaoke.js'
import { applyMediaVolume, nativeVolume } from './learning/playback-audio.js'
import { bandCount, bandLevels } from './learning/spectrum.js'

const props = defineProps({ nextPath:String, path: String, src: String, name: String, native: Boolean, fadeMs: Number, followCover: Boolean, transcript: Object, floating: Boolean, mini:Boolean, browsing:Boolean, lyricsLocked: Boolean })
const mode = defineModel('mode', { type: String, required: true })
const delay = defineModel('delay', { type: Number, required: true })
const fullscreen = defineModel('fullscreen', { type: Boolean, required: true })
const music = inject(musicOptions)
const preferences = ref(false), idle = ref(false), hue = ref(28)
const stillPlayer = computed(() => music.lowPower || props.mini || props.browsing)
const effect = computed(() => stillPlayer.value ? 'off' : music.visualizer)
const hasWords = computed(() => props.transcript?.segments.some(row => row.words?.length))
const waveform = computed(() => effect.value === 'wave')
const volume = toRef(music, 'volume')
let idleTimer
function reveal() {
  idle.value = false
  clearTimeout(idleTimer)
  if (fullscreen.value && playing.value && !preferences.value) {
    idleTimer = setTimeout(() => { idle.value = true }, 3000)
  }
}
function cycleOrder() {
  const keys = Object.keys(orders)
  music.order = keys[(keys.indexOf(music.order) + 1) % keys.length]
}
const thumbnail = ref(null)
const visualizerHue = computed(() => music.theme === 'album' || (music.theme === 'vinyl' && props.followCover && thumbnail.value)
  ? hue.value : null)
function sampleCover(event) {
  try {
    const canvas = document.createElement('canvas')
    canvas.width = canvas.height = 24
    const context = canvas.getContext('2d')
    context.drawImage(event.target, 0, 0, 24, 24)
    hue.value = coverHue(context.getImageData(0, 0, 24, 24).data)
    const image = event.target
    const side = Math.min(image.naturalWidth, image.naturalHeight)
    canvas.width = canvas.height = 256
    context.drawImage(image, (image.naturalWidth - side) / 2, (image.naturalHeight - side) / 2, side, side, 0, 0, 256, 256)
    thumbnail.value = canvas.toDataURL('image/jpeg', 0.84)
  } catch { hue.value = 28 }
}
const emit = defineEmits(['seeking', 'toggle-mini', 'transition', 'step', 'playing', 'message', 'time', 'duration', 'ended', 'toggle-lyrics', 'seeked'])
const audio = ref(null)
const frame = ref(null), deck = ref(null), record = ref(null)
const track = ref({ title: props.name.replace(/\.[^.]+$/, ''), artist: '', album: '' })
const current = ref(0), duration = ref(0), playing = ref(false), loading = ref(true)
watch([fullscreen, playing, preferences], reveal)
const { options } = inject(playbackOptions)
let previousVolume = volume.value || .8
const volumeHint = ref('')
let hintTimer
function volumeRejected(confirmed, error) {
  if (Number.isFinite(confirmed)) volume.value = confirmed / 100
  volumeHint.value = error?.kind && error.kind !== 'unavailable'
    ? '音量调整失败' : '请用系统音量'
  clearTimeout(hintTimer)
  hintTimer = setTimeout(() => { volumeHint.value = '' }, 2800)
}
const outputVolume = nativeVolume(value => invoke('audio_set_volume', { volume:value }), volumeRejected, Math.round(volume.value * 100))
let poll, disposed = false, statusInFlight = false, playbackRevision = 0, reportedError = false, endedReported = false, visualizerRun = 0, audioContext, analyser, frequencyData, animationFrame
const timeSamples = new Float32Array(2048)
let angle = 0, spinSpeed = 0, spinFrame, spinPrevious = 0, bassAverage = 0, pulse = 0
const reducedMotion = typeof matchMedia === 'function' ? matchMedia('(prefers-reduced-motion: reduce)') : null
const visualizerLevels = shallowRef(Array(bandCount).fill(0))
const spectrumAvailable = ref(false)
let filters = [], preamp, measuredGain = 0, gainRequest = 0, effectTimer
let stream, transferred = false, seeking = false
function applySound() {
  if (disposed || loading.value) return
  if (stream) return stream.sound(volume.value, options.bands)
  if (props.native) {
    void invoke('audio_equalizer', { path: props.path, bands: [...options.bands], gain: measuredGain })
      .catch(error => { if (!disposed) emit('message', error.message || '无法调整音效') })
  } else if (preamp) {
    const now = audioContext.currentTime
    preamp.gain.setTargetAtTime(10 ** (-Math.max(0,...options.bands)/20), now, .02)
    filters.forEach((filter,i) => filter.gain.setTargetAtTime(options.bands[i], now, .02))
  }
}
watch(() => options.bands.slice(), () => {
  clearTimeout(effectTimer)
  effectTimer = setTimeout(applySound, 45)
})
watch([() => options.normalize, loading, () => options.fullGain], async ([enabled, waiting]) => {
  if (waiting) return
  const id = ++gainRequest
  measuredGain = 0
  applySound()
  if (!enabled || !props.native || stream) return
  try {
    const value = await invoke('measure_audio_gain', { path: props.path, full: options.fullGain })
    if (disposed || gainRequest !== id || !Number.isFinite(value)) return
    measuredGain = value
    applySound()
  } catch (error) { if (!disposed && id === gainRequest) emit('message', error.message || '无法均衡音量') }
})
// Use the native playhead, never an elapsed wall-clock estimate for the whole track.
let handedOff = false, openedAt = 0
watch([current, playing, duration, () => options.transition, () => options.seconds], (_, __, cleanup) => {
  if (stream || !props.native || !playing.value || handedOff || endedReported) return
  const next = handoff(options, duration.value, current.value, warmupMs)
  if (!next) return
  const timer = setTimeout(() => {
    if (disposed || !playing.value || endedReported) return
    handedOff = true
    emit('transition', next.fadeMs)
  }, next.wait)
  cleanup(() => clearTimeout(timer))
})
function closePreferences(event) {
  if (!event.target.closest('.music-tools, .music-preferences')) preferences.value = false
}

async function status() {
  if (!props.native || disposed || statusInFlight) return
  statusInFlight = true
  const requestRevision = playbackRevision
  try {
    const value = await invoke('audio_status')
    if (disposed || requestRevision !== playbackRevision) return
    if (props.fadeMs == null || value.current * 1000 >= Math.max(800, props.fadeMs)) {
      void outputVolume.restore(value, Math.round(volume.value * 100))
    }
    if (openedAt && value.state === 3) {
      const delay = performance.now() - openedAt - (value.current || 0)*1000
      if (delay > 0 && delay < 800) warmupMs = Math.round(.6*warmupMs + .4*Math.max(35, Math.min(320,delay)))
      openedAt = 0
    }
    current.value = Math.max(0, Number(value.current) || 0)
    duration.value = value.duration || duration.value
    emit('duration', duration.value)
    playing.value = value.playing || value.state === 3 || ([0, 1, 2].includes(value.state) && playing.value)
    if (value.state === 6 && !endedReported && !handedOff) {
      endedReported = true
      emit('ended')
    } else if (value.state !== 6) endedReported = false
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
  if (stream) {
    if (playing.value) await stream.context.suspend()
    else {
      if (endedReported) await seek(0)
      await stream.context.resume()
    }
    playing.value = stream.context.state === 'running'
    return
  }
  if (props.native) {
    const shouldPlay = !playing.value
    playbackRevision += 1
    playing.value = shouldPlay
    try {
      await invoke(shouldPlay ? 'audio_play' : 'audio_pause', shouldPlay ? {} : { paused: true })
      if (!shouldPlay) void status()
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
  emit('seeking')
  handedOff = false
  playbackRevision++
  current.value = Math.max(0, Math.min(duration.value, value))
  if (stream) {
    const revision = playbackRevision
    endedReported = false
    seeking = true
    try { await stream.startTrack(props.path, current.value) }
    catch (e) { if (revision === playbackRevision && !disposed) emit('message',e.message) }
    finally { if (revision === playbackRevision) seeking = false }
  } else if (props.native) {
    try { await invoke('audio_seek', { seconds: current.value }) }
    catch (error) { emit('message', error.message || '无法跳转到指定位置。') }
    if (playing.value) void startNativeVisualizer()
  } else if (audio.value) audio.value.currentTime = current.value
  if (!disposed) emit('seeked')
}
watch(current, value => emit('time', value), { immediate: true })
watch(duration, value => emit('duration', value), { immediate: true })
watch(playing, active => emit('playing', active))
watch([playing, effect], ([active, kind], [, previous]) => {
  const enabled = active && kind !== 'off'
  if (!enabled || previous === 'wave' || kind === 'wave') {
    spectrumAvailable.value = false
    visualizerLevels.value = []
  }
  if (props.native && !stream) {
    if (enabled) void startNativeVisualizer()
    else void stopNativeVisualizer()
  } else {
    cancelAnimationFrame(animationFrame)
    if (enabled) animateBrowserSpectrum()
  }
})
async function startNativeVisualizer() {
  if (disposed || !props.native || !playing.value || effect.value === 'off') return
  const run = ++visualizerRun
  const channel = new Channel()
  channel.onmessage = levels => {
    if (disposed || run !== visualizerRun || !playing.value || !Array.isArray(levels) || levels.length !== (waveform.value ? 100 : bandCount)) return
    spectrumAvailable.value = true
    visualizerLevels.value = levels.map(level => Math.max(waveform.value ? -1 : 0, Math.min(1, Number(level) || 0)))
  }
  try {
    await invoke('start_audio_visualizer', { path: props.path, seconds: current.value, waveform: waveform.value, onLevels: channel })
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
  if (disposed || !analyser || !playing.value || effect.value === 'off') return
  spectrumAvailable.value = true
  if (waveform.value) {
    analyser.getFloatTimeDomainData(timeSamples)
    visualizerLevels.value = Array.from({ length: 100 }, (_, i) => timeSamples[Math.floor(i * timeSamples.length / 100)])
  } else {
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
  const still = reducedMotion?.matches || stillPlayer.value
  const target = playing.value && !still ? 48 : 0
  spinSpeed += (target - spinSpeed) * (1 - Math.exp(-seconds / (target ? 0.7 : 1.1)))
  angle = (angle + spinSpeed * seconds) % 360
  record.value.style.transform = `rotate(${angle.toFixed(2)}deg)`
  let bass = 0
  if (target && !waveform.value) {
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
watch([playing, stillPlayer], () => {
  if (!stillPlayer.value) return wakeSpin()
  cancelAnimationFrame(spinFrame)
  spinFrame = undefined
  angle = spinSpeed = pulse = bassAverage = 0
  if (record.value) record.value.style.transform = 'none'
  deck.value?.style.setProperty('--beat', '0')
})
async function setVolume(value) {
  volume.value = Math.max(0, Math.min(1, value))
  if (volume.value > 0) previousVolume = volume.value
  volumeHint.value = ''
  if (stream) stream.sound(volume.value, options.bands)
  else if (props.native) await outputVolume.change(Math.round(volume.value * 100))
  else if (audio.value && !applyMediaVolume(audio.value, volume.value)) volumeRejected(audio.value.volume * 100)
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
    else await frame.value.closest('.music-workspace').requestFullscreen()
  } catch { emit('message', '当前环境暂不支持全屏播放。') }
}
// macOS can leave native fullscreen via its own window controls.
async function checkNativeScreen() {
  if (props.native && fullscreen.value) {
    const active = await getCurrentWindow().isFullscreen().catch(() => null)
    if (!disposed && active === false) fullscreen.value = false
  }
}
function screenChanged() {
  if (!props.native) fullscreen.value = !!document.fullscreenElement
}
function keyboard(event) {
  reveal()
  if (event.ctrlKey || event.metaKey || event.altKey || event.defaultPrevented || props.browsing || document.querySelector('dialog[open]')) return
  if (event.code === 'Escape' && preferences.value) { preferences.value = false; return }
  if (event.code === 'Escape' && fullscreen.value && props.native) { void toggleScreen(); return }
  if (event.target.closest('select, input, textarea, [contenteditable], button') && event.code === 'Space') return
  if (event.shiftKey && ['ArrowLeft', 'ArrowRight'].includes(event.code) && !event.target.closest('input, select, textarea')) {
    event.preventDefault()
    emit('step', event.code === 'ArrowLeft' ? 'previous' : 'next')
    return
  }
  if (event.target.closest('select, input, textarea, [contenteditable]')) return
  if (event.code === 'Space') { event.preventDefault(); void toggle() }
  else if (event.code === 'ArrowLeft') { event.preventDefault(); void seek(current.value - 5) }
  else if (event.code === 'ArrowRight') { event.preventDefault(); void seek(current.value + 5) }
  else if (event.code === 'ArrowUp') { event.preventDefault(); void setVolume(volume.value + 0.05) }
  else if (event.code === 'ArrowDown') { event.preventDefault(); void setVolume(volume.value - 0.05) }
  else if (event.code === 'KeyM') { event.preventDefault(); void toggleMute() }
  else if (event.code === 'KeyF') { event.preventDefault(); void toggleScreen() }
}
function htmlStatus() {
  if (!audio.value) return
  current.value = audio.value.currentTime || 0
  if (Number.isFinite(audio.value.duration)) duration.value = audio.value.duration
  emit('duration', duration.value)
  playing.value = !audio.value.paused
}
async function startGapless() {
  const previous = claim(props.path)
  if (!previous && (options.transition !== 'gapless' || options.normalize || props.fadeMs != null || !window.AudioContext)) return false
  try {
    stream = previous || new Gapless()
    stream.sound(volume.value,options.bands)
    if (!previous) {
      await Promise.race([stream.context.resume(),new Promise(resolve => setTimeout(resolve,1200))])
      if (disposed || stream.context.state !== 'running') throw Error('音频设备不可用')
      await stream.startTrack(props.path)
    }
    if (disposed) return true
    analyser = stream.analyser
    frequencyData = new Float32Array(analyser.frequencyBinCount)
    audioContext = stream.context
    playing.value = true
    poll = setInterval(() => {
      if (!playing.value || handedOff || disposed || seeking) return
      current.value = stream.position
      const action = stream.tick(props.nextPath)
      if (action === 'advance') {
        handedOff = transferred = true
        pass(stream)
        emit('transition',0)
      } else if (action === 'ended') {
        endedReported = true
        playing.value = false
        emit('ended')
      }
    },80)
    void invoke('open_local_audio',{path:props.path,inspectOnly:true}).then(meta => {
      if (!disposed) { track.value = meta; duration.value = meta.duration }
    }).catch(() => {})
    return true
  } catch {
    stream?.close()
    stream = null
    return false
  }
}
onMounted(async () => {
  document.addEventListener('pointerdown', closePreferences)
  window.addEventListener('keydown', keyboard)
  window.addEventListener('resize', checkNativeScreen)
  document.addEventListener('fullscreenchange', screenChanged)
  if (props.native && await startGapless()) {
    loading.value = false
    return
  }
  if (disposed) return
  if (props.native) {
    try {
      openedAt = performance.now()
      track.value = await invoke('open_local_audio', { path: props.path, fadeMs: props.fadeMs, volume: Math.round(volume.value * 100) })
      if (disposed) return
      duration.value = track.value.duration || 0
      playbackRevision += 1
      playing.value = true
      poll = setInterval(status, 300)
      await status()
      if (disposed) return
    } catch (error) {
      if (!disposed && props.fadeMs != null) void invoke('audio_stop').catch(() => {})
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
      preamp = audioContext.createGain()
      audioContext.createMediaElementSource(audio.value).connect(preamp)
      filters = frequencies.map(frequency => {
        const filter = audioContext.createBiquadFilter()
        filter.type = 'peaking'
        filter.frequency.value = Math.min(frequency, audioContext.sampleRate / 2)
        filter.Q.value = 1
        return filter
      })
      filters.reduce((source, filter) => source.connect(filter), preamp).connect(analyser)
      analyser.connect(audioContext.destination)
    } catch {
      spectrumAvailable.value = false
    }
  }
  loading.value = false
  if (!props.native && audio.value && !disposed) {
    try {
      applyMediaVolume(audio.value, volume.value)
      await audioContext?.resume()
      await audio.value?.play()
    } catch {
      // Browser autoplay policy can require another click on the play button.
    }
  }
})
onBeforeUnmount(() => {
  disposed = true
  outputVolume.stop()
  clearTimeout(hintTimer)
  clearInterval(poll)
  clearTimeout(effectTimer)
  cancelAnimationFrame(animationFrame)
  cancelAnimationFrame(spinFrame)
  if (stream) { if (!transferred) stream.close() }
  else if (props.native) void stopNativeVisualizer()
  else void audioContext?.close()
  document.removeEventListener('pointerdown', closePreferences)
  window.removeEventListener('keydown', keyboard)
  window.removeEventListener('resize', checkNativeScreen)
  document.removeEventListener('fullscreenchange', screenChanged)
  clearTimeout(idleTimer)
  if (!props.native && audio.value) { audio.value.pause(); audio.value.removeAttribute('src'); audio.value.load() }
})
defineExpose({ track, thumbnail, hue, current, duration, seek, toggle, toggleMute, playing, volume, setVolume, loading })
</script>

<template>
  <section ref="frame" class="music-player" :class="{ fullscreen, idle, playing }"
    :data-theme="music.theme" :style="{ '--cover-hue': hue }"
    @pointermove="reveal" @pointerdown="reveal" @focusin="reveal" aria-label="本地音乐播放器">
    <audio v-if="!native" ref="audio" :src="src" preload="metadata" @loadedmetadata="htmlStatus" @timeupdate="htmlStatus" @play="playing = true" @pause="playing = false" @ended="playing = false; emit('ended')" @error="emit('message', '浏览器无法解码此音频文件。')" />
    <img v-if="track.artwork && !music.lowPower && music.theme !== 'oled'" class="music-backdrop" :src="track.artwork" alt="" @error="track.artwork = null" />
    <div v-if="music.motion && !music.lowPower && music.theme !== 'oled'" class="cover-flow"
      :style="{ '--flow-hue': visualizerHue ?? 171 }" aria-hidden="true" />
    <div v-if="fullscreen" class="music-status"><Icon name="equalizer" :size="17" />{{ playing ? '正在播放' : '已暂停' }}</div>
    <div class="music-content" :class="{ split: fullscreen && transcript?.segments.length }">
      <div class="music-album">
        <div ref="deck" class="music-deck" :class="{ playing }">
          <MusicVisualizer v-if="effect !== 'off'" :key="effect" :effect="effect" :theme="music.theme" :hue="visualizerHue" :levels="visualizerLevels" :active="playing" :measured="spectrumAvailable" />
          <button class="music-record-button" :title="playing ? '点击暂停' : '点击播放'" :aria-label="playing ? '暂停音乐' : '播放音乐'" :aria-pressed="playing" :disabled="loading" @click="toggle">
            <span ref="record" class="music-record">
              <span class="music-record-label">
                <img v-if="track.artwork" class="music-cover" @load="sampleCover" @error="track.artwork = null" :src="track.artwork" alt="" />
                <img v-else-if="music.theme === 'vinyl'" class="record-mark" src="./assets/daowave.svg" alt="" />
                <Icon v-else name="music" :size="30" />
              </span>
            </span>
          </button>
        </div>
        <div class="music-details">
          <h1 :title="track.title">{{ track.title }}</h1>
          <p v-if="loading">正在读取本地音频…</p>
          <p v-else>{{ track.artist || '未知艺术家' }}<template v-if="track.album"> · {{ track.album }}</template></p>
        </div>
      </div>
      <MusicStage v-if="fullscreen && transcript?.segments.length" :rows="transcript.segments" :mode="mode"
        :language="transcript.language" @seek="seek($event + delay)" />
    </div>
    <div class="music-tools">
      <button title="播放设置" :aria-expanded="preferences" @click="preferences = !preferences"><Icon name="sliders" :size="17" />{{ lyricModes[mode] }}</button>
      <button v-if="native" :aria-pressed="mini" :title="mini ? '关闭迷你播放器' : '打开迷你播放器'" @click="emit('toggle-mini')">
        <Icon name="pip" :size="17" />迷你
      </button>
      <button v-if="native" :aria-pressed="floating" :title="lyricsLocked ? '解锁桌面歌词' : floating ? '关闭桌面歌词' : '打开桌面歌词'" @click="emit('toggle-lyrics')">
        <Icon :name="lyricsLocked ? 'lock' : 'desktop'" :size="17" />{{ lyricsLocked ? '解锁歌词' : '桌面歌词' }}
      </button>
    </div>
    <section v-if="preferences" class="music-preferences" aria-label="播放设置">
      <header>播放设置<button title="关闭播放设置" @click="preferences = false"><Icon name="close" :size="15" /></button></header>
      <div class="theme-picker" role="group" aria-label="播放器主题">
        <button v-for="(label, id) in themes" :key="id" :data-theme="id" :aria-pressed="music.theme === id" @click="music.theme = id">
          <i />{{ label }}
        </button>
      </div>
      <label>播放顺序<select aria-label="播放顺序" v-model="music.order">
        <option v-for="(label,id) in orders" :key="id" :value="id">{{ label }}</option>
      </select></label>
      <label>音频可视化<select aria-label="音频可视化" v-model="music.visualizer" :disabled="music.lowPower">
        <option v-for="(label,id) in visualizers" :key="id" :value="id">{{ label }}</option>
      </select></label>
      <label>省电模式<input type="checkbox" v-model="music.lowPower" /></label>
      <label>歌词模式
        <select aria-label="歌词模式" v-model="mode">
          <option v-for="(label, id) in lyricModes" :key="id" :value="id">{{ label }}</option>
        </select>
      </label>
      <div>歌词时间 <output>{{ delay > 0 ? '+' : '' }}{{ delay.toFixed(1) }} 秒</output></div>
      <div>
        <button @click="delay = limitOffset(delay - .1)">提前 0.1 秒</button>
        <button @click="delay = 0">重置</button>
        <button @click="delay = limitOffset(delay + .1)">延后 0.1 秒</button>
      </div>
      <small v-if="transcript && !hasWords">当前歌词只有行时间。可重新提取，或导入带逐词时间的 LRC。</small>
    </section>
    <div class="music-controls">
      <input class="timeline" type="range" min="0" :max="duration" step="0.1" :value="current" :disabled="!duration" aria-label="播放进度" :style="{ '--fill': `${duration ? current / duration * 100 : 0}%` }" @input="seek(Number($event.target.value))" />
      <div class="music-control-row">
        <span class="time">{{ clock(current) }} <span>/ {{ clock(duration) }}</span></span>
        <div class="spacer" />
        <button class="play-order" :title="orders[music.order] + '，点击切换'" @click="cycleOrder"><Icon :name="music.order" /></button>
        <button class="jump" title="后退 5 秒" @click="seek(current - 5)"><Icon name="back" /></button>
        <button title="上一首" @click="emit('step', 'previous')"><Icon name="previousSong" /></button>
        <button class="music-play" :title="playing ? '暂停 (空格)' : '播放 (空格)'" :disabled="loading" @click="toggle"><Icon :name="playing ? 'pause' : 'play'" /></button>
        <button title="下一首" @click="emit('step', 'next')"><Icon name="nextSong" /></button>
        <button class="jump" title="前进 5 秒" @click="seek(current + 5)"><Icon name="next" /></button>
        <div class="spacer" />
        <button :title="volume === 0 ? '取消静音 (M)' : '静音 (M)'" @click="toggleMute"><Icon :name="volume === 0 ? 'muted' : 'volume'" /></button>
        <small v-if="volumeHint" class="volume-hint" role="status">{{ volumeHint }}</small>
        <input v-show="!volumeHint" class="volume" type="range" aria-label="音量" min="0" max="1" step="0.01" :value="volume" :style="{ '--fill': `${volume * 100}%` }" @input="setVolume(Number($event.target.value))" />
        <button :title="fullscreen ? '退出全屏 (F)' : '全屏 (F)'" @click="toggleScreen"><Icon :name="fullscreen ? 'shrink' : 'expand'" /></button>
      </div>
    </div>
  </section>
</template>
