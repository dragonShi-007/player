<script setup>
import { computed, shallowRef, inject, onBeforeUnmount, onMounted, reactive, ref, watch } from 'vue'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { isTauri } from '@tauri-apps/api/core'
import VideoTools from './VideoTools.vue'
import VideoTimeline from './VideoTimeline.vue'
import { chapterList, neutral, pictureFilter, safeCaptionBox } from './learning/video-tools.js'
import { screenshot } from './learning/screenshot.js'
import Icon from './Icon.vue'
import { clock } from './learning/media-format.js'
import { captionStyle, loopPoints, playbackOptions } from './learning/playback-options.js'
import { applyMediaVolume } from './learning/playback-audio.js'
import { NativeVideo, enginePreference, preferNativeOutput } from './learning/native-video.js'
import { playMkv } from './learning/mkv-playback.js'
import { useLibraryVideo } from './useLibraryVideo.js'
import { usePictureInPicture } from './usePictureInPicture.js'
import { sourceLanguage } from './learning/video-transcript.js'
import { captionLinesAt } from './learning/subtitle-file.js'

const props = defineProps({ browsing:Boolean, queue:Object, continuation:Object, privateSession: Object, startAt: Number, src: String, source: String, positionKey: String, entry: Object, initialPreview: String, transcript: Object, generating: Boolean, background: Object })
const emit = defineEmits(['advance', 'message', 'import', 'track', 'archived', 'convert', 'tasks', 'stop-conversion', 'seeked', 'playing'])
const frame = ref(null), webVideo = ref(null), timeline = ref(null)
const canvas = ref(null), native = shallowRef(null)
const video = computed(() => native.value || webVideo.value)
function activate(decoder) {
  native.value = decoder
  decoder.addEventListener('play', () => playback(true))
  decoder.addEventListener('pause', () => playback(false))
  decoder.addEventListener('ended',ended)
  decoder.addEventListener('timeupdate',timeUpdated)
  decoder.addEventListener('seeking',sync)
  decoder.addEventListener('seeked',() => { sync(); saveTime(); emit('seeked') })
  decoder.muted = muted.value
  decoder.volume = volume.value
  metadataLoaded()
  decoded()
  decoder.start()
}
const current = ref(0), duration = ref(0), playing = ref(false)
const failure = ref(''), resolution = ref(''), captionsVisible = ref(true)
const readingMkv = ref(false)
const prior = props.continuation
const volume = ref(prior?.volume ?? 1), muted = ref(prior?.muted ?? false), speed = ref(prior?.speed ?? 1)
watch(muted, value => { if (native.value) native.value.muted = value })
watch(speed, value => { if (native.value) native.value.playbackRate = value })
const session = props.privateSession
const library = session ? null : reactive(useLibraryVideo(props, emit, { video, playing, failure, volume, muted, native, canvas, activate }))
const position = session ? session.position : library.position
let closePrivateStream
const privateNative = ref(!!session?.nativeCall && enginePreference() === 'mpv')
const mediaUrl = computed(() => session ? (privateNative.value || session.mkv ? null : session.url) : library.mediaUrl)
onMounted(async () => {
  readingMkv.value = !!(session?.mkv || library?.direct)
  if (privateNative.value) {
    let decoder
    try {
      const info = await session.nativeCall('mpv_open',{nativeOutput:preferNativeOutput(),sourceUrl:session.route,track:session.track || 0})
      decoder = new NativeVideo(session.route,canvas.value,info,() => {
        if (!disposed) {
          playback(false)
          failure.value = '隐私视频播放已中断，请重新打开。'
        }
      },session.nativeCall)
      if (disposed) return decoder.close()
      await decoder.draw(true)
      if (disposed) return decoder.close()
      activate(decoder)
      return
    } catch {
      decoder?.close()
      if (disposed) return
      native.value = null
      privateNative.value = false
    }
  }
  if (session?.mkv) {
    closePrivateStream = playMkv(video.value, {
      session:session.route, size:session.mediaBytes, track:session.track, privateVideo:true,
      onError:() => { failure.value = '系统无法直接播放此 MKV，请移回普通库选择兼容播放。' }
    })
  }
})
const conversion = computed(() => library?.conversion)
const opening = ref(null), openingFailed = ref(false)
const showOpening = computed(() => ['running','committing'].includes(conversion.value?.state) && conversion.value.openingUrl && !openingFailed.value)
watch(() => conversion.value?.openingUrl, () => { openingFailed.value = false })
function converted(output, detail) {
  library?.converted(output, detail, opening.value)
}
const selectedAudioTrack = computed(() => library?.selectedAudioTrack)
const mode = ref('bilingual'), fullscreen = ref(prior?.fullscreen ?? false)
const modes = [['bilingual', '双语'], ['original', '原文'], ['zh', '中文']]
const chineseOnly = computed(() => sourceLanguage(props.transcript?.language) === 'zh' &&
  !props.transcript.segments.some(row => row.en))
const lines = computed(() => captionLinesAt(props.transcript, current.value, mode.value))
const { options } = inject(playbackOptions)
const picture = reactive({ ...neutral })
let pictureTimer
watch([native,picture], ([decoder], [old]) => {
  clearTimeout(pictureTimer)
  if (!decoder?.gpu || (decoder !== old && Object.keys(neutral).every(k => picture[k] === neutral[k]))) return
  pictureTimer = setTimeout(() => {
    if (!decoder.closed) decoder.surfaceCommand('picture',{...picture}).catch(() => {
      if (!disposed && !decoder.closed) emit('message','原生画面调节不可用，可在设置中切换到兼容画布。')
    })
  },80)
})
onBeforeUnmount(() => clearTimeout(pictureTimer))
const sharp = computed(() => picture.sharpness / 200)
const capturing = ref(false)
async function capture(withText) {
  if (session || capturing.value || !video.value) return
  const at = video.value.currentTime
  const text = withText ? captionLinesAt(props.transcript, at, mode.value) : []
  if (withText && !text.length) return emit('message','当前画面没有字幕')
  capturing.value = true
  try {
    if (await screenshot(props.src, at, text)) emit('message','已保存 PNG 截图')
  } catch (e) { emit('message',e.message || String(e)) }
  finally { capturing.value = false }
}
const filterId = session ? 'private-sharp' : 'public-sharp'
const chapters = computed(() => chapterList(library?.details?.chapters, duration.value))
const points = ref([])
function mark(which) {
  if (!duration.value || conversion.value || failure.value) return
  try {
    points.value = loopPoints(points.value, video.value.currentTime, which)
    if (points.value.length === 2) seek(points.value[0])
  } catch (e) { emit('message', e.message) }
}
function repeat() {
  if (points.value.length !== 2 || !playing.value || !video.value || video.value.seeking || conversion.value) return
  if (video.value.currentTime >= points.value[1]) seek(points.value[0])
}
function ended() {
  if (disposed) return
  if (points.value.length === 2) {
    seek(points.value[0])
    void video.value.play().catch(() => playback(false))
  } else {
    position.finish()
    playback(false)
    if (library && props.queue?.autoplay) emit('advance', props.queue.next)
  }
}
let startAt = props.startAt
let animation
let disposed = false
function playbackError() {
  if (disposed || !video.value || video.value.error?.code === 1) return
  if (library) library.playbackError()
  else failure.value = '视频读取失败，请检查文件完整性或系统解码支持。'
}
function updateResolution() {
  const el = video.value
  resolution.value = el?.videoWidth && el.videoHeight ? el.videoWidth + ' × ' + el.videoHeight : ''
}
function metadataLoaded() {
  if (disposed || !video.value || conversion.value) return
  const element = video.value
  updateResolution()
  duration.value = mediaDuration(element)
  const saved = position.restore(duration.value)
  applyMediaVolume(element, volume.value)
  element.playbackRate = speed.value
  if (library && Number.isFinite(startAt) && duration.value > 0 && !library.resuming()) {
    element.currentTime = Math.min(startAt,duration.value)
    startAt = null
    void element.play().catch(() => {})
  } else if (library) library.restorePlayback(saved)
  else {
    if (saved) element.currentTime = saved
    void element.play().catch(() => {})
  }
  sync()
}
function mediaDuration(element) {
  return Number.isFinite(element.duration) && element.duration > 0 ? element.duration : session?.duration || 0
}
function decoded() {
  if (disposed) return
  readingMkv.value = false
  if (library) void library.decoded()
  else if (video.value?.readyState >= 2 && !video.value.videoWidth) playbackError()
}
function timeUpdated() {
  sync()
  if (playing.value) saveTime(false)
  library?.checkAudio()
  repeat()
}
function durationChanged() {
  const element = video.value
  if (!element || disposed) return
  const previous = duration.value
  duration.value = mediaDuration(element)
  // Some containers expose the duration only after the first decoded frame.
  if (!previous && duration.value > 0 && element.readyState >= 2 && !conversion.value) {
    metadataLoaded()
    void decoded()
  }
}
function saveTime(force = true) {
  const element = video.value
  if (!disposed && element && !library?.resuming() && !element.error && !conversion.value && element.readyState >= 1) {
    position.save(element.currentTime, duration.value, force)
  }
}
function sync() {
  if (video.value) current.value = video.value.currentTime
}
// Keep display-rate animation in CSS. Subtitle timing needs no more than 60 samples/s.
let lastSample = 0
function tick(now = performance.now()) {
  if (props.browsing || document.hidden) return
  if (!playing.value || now - lastSample >= 15) {
    repeat()
    sync()
    lastSample = now
  }
  if (playing.value) animation = requestAnimationFrame(tick)
}
function refreshClock() {
  cancelAnimationFrame(animation)
  if (playing.value) tick()
}
watch(() => props.browsing,refreshClock)
onMounted(() => document.addEventListener('visibilitychange',refreshClock))
onBeforeUnmount(() => document.removeEventListener('visibilitychange',refreshClock))
function playback(active) {
  if (disposed) return
  if (active) position.replay()
  else saveTime()
  playing.value = active
  if (!active) library?.resetAudio()
  emit('playing', active)
  revealControls()
  cancelAnimationFrame(animation)
  tick()
}
function seek(time) {
  if (conversion.value || failure.value || !duration.value) return
  video.value.currentTime = Math.max(0, Math.min(time, duration.value))
  sync()
}
function skip(offset) { seek(video.value.currentTime + offset) }
function toggle() {
  if (conversion.value || failure.value) return
  const url = mediaUrl.value
  if (video.value.paused) video.value.play().catch(error => {
    if (disposed || url !== mediaUrl.value) return
    if (error.name === 'NotSupportedError') playbackError()
    else if (error.name !== 'AbortError' && !conversion.value && !disposed) emit('message', '播放失败，请重新点击播放。')
  })
  else video.value.pause()
}
const systemVolume = ref(false)
function changeVolume(value) {
  const next = Math.min(1, Math.max(0, value))
  systemVolume.value = !applyMediaVolume(video.value, next)
  volume.value = systemVolume.value ? video.value.volume : next
  muted.value = next === 0
}
function toggleMute() {
  if (!volume.value) changeVolume(0.5)
  else muted.value = !muted.value
}
const { active: pip, compact, changing: pipChanging, toggle: switchPip, exit: exitPip, drag: dragPip, desktop } =
  usePictureInPicture({ enabled:!!library, frame, video, keyboard, notify: error => emit('message', error) })
watch([fullscreen,compact,() => props.browsing],() => native.value?.surface?.schedule(),{flush:'post'})
const canFloat = computed(() => !!library && !conversion.value && !failure.value && duration.value > 0 && !fullscreen.value)
function togglePip() {
  if (pip.value || canFloat.value) void switchPip()
}
watch([conversion, failure], ([converting, failed]) => {
  if (converting || failed) void exitPip()
})

const idle = ref(false)
const screenBox = ref(null), header = ref(null), controls = ref(null), captions = ref(null)
const safeStyle = ref({}), toolbox = ref(null)
watch([screenBox, header, controls, captions, toolbox, idle, fullscreen, () => options.bottom], (_, __, cleanup) => {
  const screen = screenBox.value, text = captions.value
  if (!screen) return
  function measure() {
    const overlay = fullscreen.value && !idle.value
    const rect = screen.getBoundingClientRect()
    const top = overlay ? header.value?.getBoundingClientRect() : null
    const bar = overlay ? controls.value?.getBoundingClientRect() : null
    if (toolbox.value) {
      const height = (bar?.top ?? rect.bottom) - (top?.bottom ?? rect.top)
      toolbox.value.style.setProperty('--panel-limit', Math.max(92, height - (text?.offsetHeight || 0) - 34) + 'px')
    }
    if (text) safeStyle.value = safeCaptionBox(rect, top, toolbox.value?.getBoundingClientRect() ?? bar,
      options.bottom, text.offsetHeight)
  }
  const observer = new ResizeObserver(measure)
  for (const el of [screen, text, toolbox.value, controls.value, header.value]) if (el) observer.observe(el)
  measure()
  cleanup(() => observer.disconnect())
}, { flush:'post' })
let controlsTimer, ownsFullscreen = prior?.ownsFullscreen ?? false, switchingScreen = false
function handoff() {
  const state = { volume:volume.value, muted:muted.value, speed:speed.value,
    fullscreen:fullscreen.value, ownsFullscreen }
  ownsFullscreen = false
  return state
}
function revealControls() {
  clearTimeout(controlsTimer)
  idle.value = false
  if (!fullscreen.value || !playing.value) return
  controlsTimer = setTimeout(() => {
    if (frame.value?.querySelector('.toolbox,.sample')) return
    if (CSS.supports('selector(:focus-visible)') && frame.value?.querySelector(':focus-visible')) return
    idle.value = true
  }, 2500)
}
function screenChanged() {
  fullscreen.value = !!frame.value && document.fullscreenElement === frame.value
  revealControls()
}
async function checkWindow() {
  if (!isTauri() || !fullscreen.value || document.fullscreenElement || switchingScreen) return
  const active = await getCurrentWindow().isFullscreen().catch(() => null)
  if (!disposed && active === false && !switchingScreen && !document.fullscreenElement) {
    ownsFullscreen = fullscreen.value = false
    revealControls()
  }
}
async function toggleScreen() {
  if (pip.value || pipChanging.value) return exitPip()
  if (switchingScreen || disposed) return
  switchingScreen = true
  try {
    if (document.fullscreenElement) return await document.exitFullscreen()
    if (!isTauri()) return await frame.value.requestFullscreen()
    const win = getCurrentWindow()
    if (fullscreen.value) {
      if (ownsFullscreen) await win.setFullscreen(false)
      ownsFullscreen = fullscreen.value = false
    } else {
      const alreadyFull = await win.isFullscreen()
      if (disposed) return
      if (!alreadyFull) await win.setFullscreen(true)
      if (disposed) {
        if (!alreadyFull) await win.setFullscreen(false)
        return
      }
      ownsFullscreen = !alreadyFull
      fullscreen.value = true
    }
    revealControls()
  } catch { if (!disposed) emit('message', '当前环境不支持全屏播放') }
  finally { switchingScreen = false }
}
function keyboard(event) {
  if (disposed || event.ctrlKey || event.altKey || event.metaKey || event.defaultPrevented || (library && document.querySelector('dialog[open], .hub'))) return
  revealControls()
  if (event.code === 'Escape' && (pip.value || fullscreen.value)) {
    event.preventDefault()
    void toggleScreen()
    return
  }
  if (showOpening.value || event.target.closest('select, input, textarea, [contenteditable], .video-learning-list') || (event.target.closest('button') && event.code === 'Space')) return
  const action = {
    Space: toggle, ArrowLeft: () => skip(-5), ArrowRight: () => skip(5),
    ArrowUp: () => changeVolume(volume.value + 0.05), ArrowDown: () => changeVolume(volume.value - 0.05),
    KeyM: toggleMute, KeyC: () => { if (props.transcript) captionsVisible.value = !captionsVisible.value },
    KeyA: () => mark('a'), KeyB: () => mark('b'), KeyX: () => mark('clear'),
    KeyP: library && togglePip, KeyF: toggleScreen
  }[event.code]
  if (action) { event.preventDefault(); action() }
}
watch(() => props.transcript, () => { mode.value = 'bilingual'; captionsVisible.value = true })
onMounted(() => {
  if (library) {
    window.addEventListener('pagehide', saveTime)
    window.addEventListener('keydown', keyboard)
  } else {
    // Private shortcuts are confined to the private player. Never register them globally.
    frame.value.addEventListener('keydown', keyboard)
    frame.value.focus()
  }
  window.addEventListener('resize', checkWindow)
  document.addEventListener('fullscreenchange', screenChanged)
})
function release() {
  if (disposed) return
  disposed = true
  clearTimeout(controlsTimer)
  cancelAnimationFrame(animation)
  timeline.value?.close()
  opening.value?.pause()
  library?.detach()
  closePrivateStream?.()
  native.value?.close()
  if (session && canvas.value) canvas.value.width = 0
  webVideo.value.hidden = true
  webVideo.value.pause()
  webVideo.value.removeAttribute('src')
  webVideo.value.load()
  if (ownsFullscreen) void getCurrentWindow().setFullscreen(false).catch(() => {})
  ownsFullscreen = false
}
onBeforeUnmount(() => {
  if (library) saveTime()
  release()
  window.removeEventListener('pagehide', saveTime)
  window.removeEventListener('keydown', keyboard)
  frame.value.removeEventListener('keydown', keyboard)
  window.removeEventListener('resize', checkWindow)
  document.removeEventListener('fullscreenchange', screenChanged)
})
defineExpose({ loadDetails:library?.loadDetails, handoff, seek, speed, current, duration, exitPip, converted, video, selectedAudioTrack,
  conversion, failure, playing, toggle, toggleMute, volume, muted, setVolume:changeVolume, saveTime, release })
</script>

<template>
  <section ref="frame" class="player" :class="{ fullscreen, compact, idle, gpu:native?.gpu }" tabindex="-1" aria-label="视频播放"
    @pointermove="revealControls" @pointerdown="revealControls">
    <div v-if="$slots.header" ref="header" class="player-header"><slot name="header" :resolution="resolution" /></div>
    <div class="playback-area">
      <div ref="screenBox" class="screen">
        <svg v-if="sharp" width="0" height="0" aria-hidden="true" style="position:absolute">
          <filter :id="filterId" color-interpolation-filters="sRGB">
            <feConvolveMatrix order="3" :kernelMatrix="`0 ${-sharp} 0 ${-sharp} ${1+4*sharp} ${-sharp} 0 ${-sharp} 0`" preserveAlpha="true" />
          </filter>
        </svg>
        <canvas ref="canvas" v-show="native" class="native-view" :style="{filter:native?.gpu ? 'none' : pictureFilter(picture,filterId)}" @click="toggle" @dblclick="toggleScreen" />
        <video ref="webVideo" v-show="!native" v-bind="mediaUrl ? {src:mediaUrl} : {}" :style="{filter:pictureFilter(picture,filterId)}" playsinline preload="auto" :muted="muted" :playbackRate="speed"
          :disablePictureInPicture="!!session" :disableRemotePlayback="!!session"
          :controlslist="session ? 'nodownload noremoteplayback' : undefined" :x-webkit-airplay="session ? 'deny' : undefined"
          @resize="updateResolution" @play="!native && playback(true)" @pause="!native && playback(false)" @ended="!native && ended()" @seeking="library?.resetAudio(); sync()" @seeked="sync(); saveTime(); emit('seeked')" @timeupdate="timeUpdated"
          @durationchange="durationChanged"
          @click="toggle" @dblclick="toggleScreen" @error="playbackError" @loadedmetadata="metadataLoaded"
          @loadeddata="decoded" @canplay="decoded" />
        <div v-if="compact && desktop" class="pip-drag" title="拖动小窗" @mousedown.left.prevent="dragPip()"><i /></div>
        <video v-if="showOpening" ref="opening" :src="conversion.openingUrl" controls playsinline
          preload="metadata" disablePictureInPicture disableRemotePlayback controlslist="nodownload noremoteplayback"
          aria-label="预览视频开头" @error="openingFailed=true" />
        <div v-if="conversion" class="play-status" :class="{ 'with-opening':showOpening }" role="status">
          <strong>{{ conversion.detail }}</strong>
          <progress :value="conversion.progress" max="100" />
          <span v-if="showOpening">可先播放开头片段，完成后接着看</span>
          <span v-else>处理失败或取消会保留原文件。可以继续打开其他视频或音乐。</span>
          <button v-if="background" @click="emit('tasks')">查看后台任务</button>
          <button :disabled="['committing', 'pausing', 'cancelling'].includes(conversion.state)" @click="background ? emit('stop-conversion') : library.returnToPlayback()">取消转换</button>
        </div>
        <div v-else-if="failure" class="play-status" role="alert">
          <span>{{ failure }}</span>
          <button v-if="library && (library.direct || native)" @click="library.prepare('remux')">兼容播放</button>
          <button v-if="entry?.requiresRemux" @click="library.prepare('remux')">重试封装</button>
          <button v-if="library && source" @click="library.prepare('full')">完整转码</button>
          <button v-if="library?.canReturn" @click="library.returnToPlayback">返回播放</button>
        </div>
        <div v-else-if="library?.nativeBusy" class="play-status" role="status">正在启动 libmpv…</div>
        <div v-else-if="readingMkv" class="play-status" role="status">正在读取 MKV…</div>
        <button v-else-if="!playing && !toolbox" class="big-play" aria-label="播放视频" @click="toggle"><Icon name="play" :size="29" /></button>
        <div v-if="captionsVisible && !conversion && !failure" ref="captions" class="captions" :style="[captionStyle(options),safeStyle]" aria-live="off"><span v-for="line in lines" :key="line">{{ line }}</span></div>
      </div>
      <slot name="panel" />
    </div>
    <div v-show="!showOpening" ref="controls" class="controls">
      <div v-if="points.length && !compact" class="ab-points">
        A · {{ clock(points[0]) }}　{{ points.length === 2 ? 'B · ' + clock(points[1]) : '选择终点后按 B' }}
        <button title="清除区间循环 (X)" @click="mark('clear')">清除</button>
      </div>
      <VideoTimeline ref="timeline" :url="!compact && !failure && !conversion ? mediaUrl : ''" :duration="duration" :current="current" :chapters="chapters" @seek="seek" />
      <div class="control-row">
        <button :title="playing ? '暂停 (空格)' : '播放 (空格)'" @click="toggle"><Icon :name="playing ? 'pause' : 'play'" /></button>
        <button title="后退 5 秒" @click="skip(-5)"><Icon name="back" /></button>
        <button title="前进 5 秒" @click="skip(5)"><Icon name="next" /></button>
        <span class="time">{{ clock(current) }} <span>/ {{ clock(duration) }}</span></span>
        <div class="spacer" />
        <button v-if="!compact" class="ab-loop" :aria-pressed="points.length === 2" :disabled="!duration || !!conversion" :title="['设置循环起点 (A)', '设置循环终点 (B)', '清除区间循环 (X)'][points.length]" @click="mark(['a','b','clear'][points.length])">
          {{ ['A-B', 'B', 'A↻B'][points.length] }}
        </button>
        <span v-if="native && !compact && !failure && !conversion" class="direct-badge">libmpv 直放</span>
        <span v-else-if="!compact && !failure && !conversion && !readingMkv && (library?.direct || session?.mkv)" class="direct-badge">MKV 直放</span>
        <button v-if="library && source" class="compatibility" :disabled="!!conversion || library.nativeBusy || library.fullTranscode || !!failure"
          :title="library.preview ? '仍有问题？重新编码画面和声音' : '没有画面或声音？优先保留原画质，转换音频'"
          @click="library.prepare(library.preview ? 'full' : 'audio')">{{ library.fullTranscode ? '兼容模式' : library.preview ? '完整转码' : '兼容播放' }}</button>
        <button :title="muted ? '取消静音 (M)' : '静音 (M)'" @click="toggleMute"><Icon :name="muted ? 'muted' : 'volume'" /></button>
        <small v-if="systemVolume && !compact" class="volume-hint" role="status">请用系统音量</small>
        <input v-else class="volume" type="range" aria-label="音量" min="0" max="1" step="0.01" :value="muted ? 0 : volume"
          :style="{ '--fill': `${muted ? 0 : volume * 100}%` }" @input="changeVolume(Number($event.target.value))" />
        <select v-if="library?.audioTracks.length > 1" :value="selectedAudioTrack" title="视频音轨" aria-label="视频音轨"
          :disabled="!!conversion || !!failure" @change="library.selectAudioTrack">
          <option v-for="track in library.audioTracks" :key="track.index" :value="track.index" :disabled="track.disabled">{{ track.label }}{{ track.disabled ? '（不支持直放）' : '' }}</option>
        </select>
        <select v-model.number="speed" title="播放倍速" aria-label="播放倍速">
          <option v-for="rate in [0.5, 0.75, 1, 1.25, 1.5, 1.75, 2]" :key="rate" :value="rate">{{ rate }}×</option>
        </select>
        <select v-if="transcript && !chineseOnly" v-model="mode" title="字幕显示" aria-label="字幕显示">
          <option v-for="[key, label] in modes" :key="key" :value="key">{{ label }}</option>
        </select>
        <button v-else-if="!compact && library && !transcript" title="导入字幕" @click="emit('import')"><Icon name="captions" /></button>
        <button v-if="transcript" :title="captionsVisible ? '隐藏字幕 (C)' : '显示字幕 (C)'"
          :aria-label="captionsVisible ? '隐藏字幕' : '显示字幕'" :aria-pressed="captionsVisible"
          @click="captionsVisible = !captionsVisible"><Icon :name="captionsVisible ? 'captions' : 'captionsOff'" /></button>
        <VideoTools v-if="!compact && duration && !conversion && !failure" :element="video" :chapters="chapters" :picture="picture"
          :capture="!!library && isTauri()" :captioned="!!lines.length" :capturing="capturing" @capture="capture" @sdr="library?.prepare('sdr')"
          :current="current" :resolution="resolution" :info="library?.details" :url="mediaUrl" :preview="!!library?.preview" :queue="queue"
          @panel="toolbox=$event" @advance="emit('advance',$event)" @seek="seek" />
        <button v-if="compact" class="pip-return" title="返回主窗口 (P)" :disabled="pipChanging" @click="exitPip">
          <Icon name="dock" :size="16" />返回
        </button>
        <button v-else-if="library" :title="pip ? '退出画中画 (P)' : '画中画 (P)'" :aria-pressed="pip" :disabled="pipChanging || (!pip && !canFloat)"
          @click="togglePip"><Icon :name="pip ? 'dock' : 'pip'" /></button>
        <button v-if="!compact" :title="fullscreen ? '退出全屏 (F)' : '全屏 (F)'" @click="toggleScreen"><Icon :name="fullscreen ? 'shrink' : 'expand'" /></button>
      </div>
    </div>
  </section>
</template>
