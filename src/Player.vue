<script setup>
import { computed, inject, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { Channel, convertFileSrc, invoke, isTauri } from '@tauri-apps/api/core'
import Icon from './Icon.vue'
import { clock } from './learning/media-format.js'
import { captionStyle, loopPoints, playbackOptions } from './learning/playback-options.js'
import { usePictureInPicture } from './usePictureInPicture.js'
import { sourceLanguage, timedIndex } from './learning/video-transcript.js'
import { captionLines } from './learning/subtitle-file.js'
import { createAudioMonitor } from './learning/playback-audio.js'
import { playbackPosition } from './learning/playback-position.js'

const props = defineProps({ src: String, source: String, positionKey: String, entry: Object, initialPreview: String, transcript: Object, generating: Boolean, background: Object })
const emit = defineEmits(['message', 'import', 'track', 'archived', 'convert', 'tasks', 'stop-conversion', 'seeked'])
let failedSave = false
const position = playbackPosition(props.positionKey, props.entry, time => {
  if (props.entry) void invoke('save_video_position', { path: props.source, time }).catch(() => {
    if (!disposed && !failedSave) emit('message', '视频库进度写入失败，已尝试保存在本机浏览记录中。')
    failedSave = true
  })
})
const frame = ref(null), video = ref(null)
const current = ref(0), duration = ref(0), playing = ref(false)
const preview = ref(props.initialPreview || ''), foreground = ref(null), failure = ref('')
const conversion = computed(() => props.background || foreground.value)
const canReturn = ref(false)
const fullTranscode = ref(false)
const nativeFallback = ref(false)
const streamUrl = computed(() => preview.value || props.src)
const useNative = computed(() => props.source && (nativeFallback.value || streamUrl.value.startsWith('preview:')))
const mediaUrl = computed(() => useNative.value
  ? convertFileSrc(streamUrl.value.slice(streamUrl.value.lastIndexOf('/') + 1), 'preview')
  : streamUrl.value)
const audioMonitor = createAudioMonitor()
let autoRepair = true
const audioTracks = ref([]), selectedAudioTrack = ref(props.entry?.track || 0), captionsVisible = ref(true)
const volume = ref(1), muted = ref(false), speed = ref(1), mode = ref('bilingual'), fullscreen = ref(false)
const modes = [['bilingual', '双语'], ['original', '原文'], ['zh', '中文']]
const chineseOnly = computed(() => sourceLanguage(props.transcript?.language) === 'zh' &&
  !props.transcript.segments.some(row => row.en))
const lines = computed(() => {
  const rows = props.transcript?.segments || []
  return captionLines(rows[timedIndex(rows, current.value)], mode.value, props.transcript?.language)
})
const { options } = inject(playbackOptions)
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
  if (points.value.length === 2) {
    seek(points.value[0])
    void video.value.play().catch(() => playback(false))
  } else { position.finish(); playback(false) }
}
let animation
let job, resume, disposed = false

function releasePreview(id = job) {
  if (!id) return
  if (job === id) job = null
  void invoke('release_playback', { id }).catch(() => {})
}
function returnToPlayback() {
  releasePreview()
  foreground.value = null
  failure.value = canReturn.value && !video.value.error ? '' : '已取消兼容播放'
  if (!failure.value && resume?.play) void video.value.play().catch(() => {})
  resume = null
}
async function prepare(mode, audioTrack = selectedAudioTrack.value) {
  if (disposed || !props.source || conversion.value) return false
  const targetAudioTrack = audioTracks.value.length || audioTrack ? audioTrack : null
  const element = video.value
  canReturn.value = !element.error && element.videoWidth > 0
  resume ??= { time: element.currentTime || 0, play: !element.paused || playing.value }
  audioMonitor.reset()
  autoRepair = false
  element.pause()
  failure.value = ''
  if (mode !== 'track' && !targetAudioTrack && !props.generating && props.entry) {
    emit('convert', mode)
    return true
  }
  foreground.value = { detail: '正在准备兼容播放…', progress: 0 }
  const id = crypto.getRandomValues(new Uint32Array(4)).join('-')
  job = id
  const onProgress = new Channel(event => {
    if (job === id && conversion.value) foreground.value = event
  })
  try {
    const url = await invoke('prepare_playback', {
      id, path: props.source, sourceUrl: props.src, force: mode === 'full',
      switching: mode === 'track' || props.generating,
      repairAudio: mode === 'audio', audioTrack: targetAudioTrack, onProgress
    })
    if (job === id) {
      preview.value = url
      fullTranscode.value = mode === 'full'
      autoRepair = mode === 'remux' || mode === 'track'
      if (targetAudioTrack !== null) selectedAudioTrack.value = targetAudioTrack
      return true
    }
    else releasePreview(id)
  } catch (error) {
    if (job === id) {
      job = null
      if (element.error) canReturn.value = false
      failure.value = error.message || '兼容播放失败，请检查文件是否完整。'
    }
  } finally {
    if (job === id) job = null
    if (!job) foreground.value = null
  }
  return false
}
function converted(output, detail) {
  if (disposed) return
  if (!output) {
    failure.value = detail
    if (detail === '已取消' && canReturn.value) returnToPlayback()
    return
  }
  committedUrl = output.url
  preview.value = output.url
  fullTranscode.value = output.force
  autoRepair = false
  if (restoreAfterMigration) {
    const track = restoreAfterMigration
    restoreAfterMigration = 0
    void nextTick().then(async () => {
      if (!disposed && await prepare('track', track)) emit('track', track)
    })
  }
}
async function selectAudioTrack(event) {
  const next = Number(event.target.value)
  if (!Number.isInteger(next) || next === selectedAudioTrack.value) return
  const previous = selectedAudioTrack.value
  if (!await prepare('track', next)) event.target.value = String(previous)
  else emit('track', next)
}
function playbackError() {
  const element = video.value
  if (disposed || !element || conversion.value || failure.value || element.error?.code === 1) return
  if (!props.source) failure.value = '浏览器无法解码此视频，请使用桌面版的兼容播放。'
  else if (!useNative.value && [2, 4].includes(element.error?.code)) {
    // WebView network policy can block loopback even when the codec is supported.
    resume ??= { time: element.currentTime || 0, play: !element.paused || playing.value }
    nativeFallback.value = true
  }
  else if (fullTranscode.value) {
    canReturn.value = false
    failure.value = '兼容视频仍无法播放，请尝试重新转码。'
  }
  else void prepare(preview.value ? 'full' : 'remux')
}
function checkAudio() {
  sync()
  if (playing.value) saveTime(false)
  if (!autoRepair || disposed || conversion.value || failure.value || !props.source) return
  if (audioMonitor.missing(video.value, audioTracks.value[selectedAudioTrack.value])) {
    emit('message', '检测到原片有音轨，但播放器未解码音频，正在尝试恢复声音。')
    void prepare('audio')
  }
}
function metadataLoaded() {
  if (conversion.value) return
  const element = video.value
  const saved = position.restore(element.duration)
  element.playbackRate = speed.value
  const time = resume?.time || saved
  if (time > 0) element.currentTime = Math.min(time, element.duration || time)
  if (saved && !resume?.time) emit('message', `已从 ${clock(saved)} 继续播放`)
  if (resume?.play || (saved && props.entry)) void element.play().catch(() => {})
  resume = null
  sync()
}
function durationChanged() {
  const element = video.value
  if (!element || disposed) return
  const previous = duration.value
  duration.value = Number.isFinite(element.duration) ? element.duration : 0
  // Some containers expose the duration only after the first decoded frame.
  if (!previous && duration.value > 0 && element.readyState >= 2 && !conversion.value) {
    metadataLoaded()
    void decoded()
  }
}
let committedUrl = ''
async function decoded() {
  const element = video.value
  if (disposed || !element || element.error || conversion.value || element.readyState < 2) return
  if (!element.videoWidth) return playbackError()
  const url = streamUrl.value
  if (!props.entry || committedUrl === url || !Number.isFinite(element.duration) || element.duration <= 0) return
  committedUrl = url
  try {
    const info = await invoke('commit_video', { sourceUrl: props.src, streamUrl: url, duration: element.duration })
    if (!disposed && url === streamUrl.value) {
      emit('archived', info)
      if (restoreAfterMigration) {
        const track = restoreAfterMigration
        restoreAfterMigration = 0
        await nextTick()
        if (await prepare('track', track)) emit('track', track)
      }
    }
  } catch (error) {
    committedUrl = ''
    if (!disposed && url === streamUrl.value) emit('message', '视频未能入库。' + (error.message || error))
  }
}
function saveTime(force = true) {
  const element = video.value
  if (!disposed && element && !resume && !element.error && !conversion.value && element.readyState >= 1) {
    position.save(element.currentTime, element.duration, force)
  }
}
function sync() {
  if (video.value) current.value = video.value.currentTime
}
function tick() {
  repeat()
  sync()
  if (playing.value) animation = requestAnimationFrame(tick)
}
function playback(active) {
  if (active) position.replay()
  else saveTime()
  playing.value = active
  if (!active) audioMonitor.reset()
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
function changeVolume(value) {
  volume.value = Math.min(1, Math.max(0, value))
  muted.value = volume.value === 0
  video.value.volume = volume.value
}
function toggleMute() {
  if (!volume.value) changeVolume(0.5)
  else muted.value = !muted.value
}
const { active: pip, compact, changing: pipChanging, toggle: switchPip, exit: exitPip, drag: dragPip, desktop } =
  usePictureInPicture({ frame, video, keyboard, notify: error => emit('message', error) })
const canFloat = computed(() => !conversion.value && !failure.value && duration.value > 0 && !fullscreen.value)
function togglePip() {
  if (pip.value || canFloat.value) void switchPip()
}
watch([conversion, failure], ([converting, failed]) => {
  if (converting || failed) void exitPip()
})
async function toggleScreen() {
  if (pip.value || pipChanging.value) return exitPip()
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
    KeyM: toggleMute, KeyC: () => { if (props.transcript) captionsVisible.value = !captionsVisible.value },
    KeyA: () => mark('a'), KeyB: () => mark('b'), KeyX: () => mark('clear'),
    KeyP: togglePip, KeyF: toggleScreen,
    Escape: () => { if (pip.value || (fullscreen.value && isTauri())) void toggleScreen() }
  }[event.code]
  if (action) { event.preventDefault(); action() }
}
watch(() => props.transcript, () => { mode.value = 'bilingual'; captionsVisible.value = true })
let restoreAfterMigration = 0
onMounted(() => {
  window.addEventListener('pagehide', saveTime)
  window.addEventListener('keydown', keyboard)
  document.addEventListener('fullscreenchange', screenChanged)
  if (props.source && isTauri()) {
    if (props.entry?.legacy && !props.initialPreview && !props.generating) {
      restoreAfterMigration = selectedAudioTrack.value
      void prepare('audio', 0)
    } else if (selectedAudioTrack.value && !props.initialPreview) {
      void prepare('track')
    }
    invoke('list_video_audio_tracks', { path: props.source })
      .then(tracks => { if (!disposed) audioTracks.value = tracks })
      .catch(() => {})
  }
})
onBeforeUnmount(() => {
  saveTime()
  window.removeEventListener('pagehide', saveTime)
  disposed = true
  video.value.pause()
  video.value.removeAttribute('src')
  video.value.load()
  releasePreview()
  cancelAnimationFrame(animation)
  window.removeEventListener('keydown', keyboard)
  document.removeEventListener('fullscreenchange', screenChanged)
  if (fullscreen.value && isTauri()) void getCurrentWindow().setFullscreen(false)
})
defineExpose({ seek, speed, current, duration, exitPip, converted, video, selectedAudioTrack, conversion, failure, playing, toggle, toggleMute, volume, muted, setVolume: changeVolume, saveTime })
</script>

<template>
  <section ref="frame" class="player" :class="{ fullscreen, compact }" aria-label="视频播放">
    <div class="screen">
      <video ref="video" :src="mediaUrl" playsinline preload="auto" :muted="muted" :playbackRate="speed"
        @play="playback(true)" @pause="playback(false)" @ended="ended" @seeking="audioMonitor.reset(); sync()" @seeked="sync(); saveTime(); emit('seeked')" @timeupdate="checkAudio(); repeat()"
        @durationchange="durationChanged"
        @click="toggle" @dblclick="toggleScreen" @error="playbackError" @loadedmetadata="metadataLoaded"
        @loadeddata="decoded" @canplay="decoded" />
      <div v-if="compact && desktop" class="pip-drag" title="拖动小窗" @mousedown.left.prevent="dragPip()"><i /></div>
      <div v-if="conversion" class="play-status" role="status">
        <strong>{{ conversion.detail }}</strong>
        <progress :value="conversion.progress" max="100" />
        <span>转换失败会保留原文件。入库转码成功后仅保留可播放的版本。</span>
        <button v-if="background" @click="emit('tasks')">查看后台任务</button>
        <button :disabled="['committing', 'pausing', 'cancelling'].includes(conversion.state)" @click="background ? emit('stop-conversion') : returnToPlayback()">取消转换</button>
      </div>
      <div v-else-if="failure" class="play-status" role="alert">
        <span>{{ failure }}</span>
        <button v-if="source" @click="prepare('full')">完整转码</button>
        <button v-if="canReturn" @click="returnToPlayback">返回播放</button>
      </div>
      <button v-else-if="!playing" class="big-play" aria-label="播放视频" @click="toggle"><Icon name="play" :size="29" /></button>
      <div v-if="captionsVisible && !conversion && !failure" class="captions" :style="captionStyle(options)" aria-live="off"><span v-for="line in lines" :key="line">{{ line }}</span></div>
    </div>
    <div class="controls">
      <div v-if="points.length && !compact" class="ab-points">
        A · {{ clock(points[0]) }}　{{ points.length === 2 ? 'B · ' + clock(points[1]) : '选择终点后按 B' }}
        <button title="清除区间循环 (X)" @click="mark('clear')">清除</button>
      </div>
      <input class="timeline" type="range" min="0" :max="duration" step="0.01" :value="current" :disabled="!duration" aria-label="播放进度"
        :style="{ '--fill': `${duration ? current / duration * 100 : 0}%` }" @input="seek(Number($event.target.value))" />
      <div class="control-row">
        <button :title="playing ? '暂停 (空格)' : '播放 (空格)'" @click="toggle"><Icon :name="playing ? 'pause' : 'play'" /></button>
        <button title="后退 5 秒" @click="skip(-5)"><Icon name="back" /></button>
        <button title="前进 5 秒" @click="skip(5)"><Icon name="next" /></button>
        <span class="time">{{ clock(current) }} <span>/ {{ clock(duration) }}</span></span>
        <div class="spacer" />
        <button v-if="!compact" class="ab-loop" :aria-pressed="points.length === 2" :disabled="!duration || !!conversion" :title="['设置循环起点 (A)', '设置循环终点 (B)', '清除区间循环 (X)'][points.length]" @click="mark(['a','b','clear'][points.length])">
          {{ ['A-B', 'B', 'A↻B'][points.length] }}
        </button>
        <button v-if="source" class="compatibility" :disabled="!!conversion || fullTranscode || !!failure"
          :title="preview ? '仍有问题？重新编码画面和声音' : '没有画面或声音？优先保留原画质，转换音频'"
          @click="prepare(preview ? 'full' : 'audio')">{{ fullTranscode ? '兼容模式' : preview ? '完整转码' : '兼容播放' }}</button>
        <button :title="muted ? '取消静音 (M)' : '静音 (M)'" @click="toggleMute"><Icon :name="muted ? 'muted' : 'volume'" /></button>
        <input class="volume" type="range" aria-label="音量" min="0" max="1" step="0.01" :value="muted ? 0 : volume"
          :style="{ '--fill': `${muted ? 0 : volume * 100}%` }" @input="changeVolume(Number($event.target.value))" />
        <select v-if="audioTracks.length > 1" :value="selectedAudioTrack" title="视频音轨" aria-label="视频音轨"
          :disabled="!!conversion || !!failure" @change="selectAudioTrack">
          <option v-for="track in audioTracks" :key="track.index" :value="track.index">{{ track.label }}</option>
        </select>
        <select v-model.number="speed" title="播放倍速" aria-label="播放倍速">
          <option v-for="rate in [0.5, 0.75, 1, 1.25, 1.5, 1.75, 2]" :key="rate" :value="rate">{{ rate }}×</option>
        </select>
        <select v-if="transcript && !chineseOnly" v-model="mode" title="字幕显示" aria-label="字幕显示">
          <option v-for="[key, label] in modes" :key="key" :value="key">{{ label }}</option>
        </select>
        <button v-else-if="!transcript" title="导入字幕" @click="emit('import')"><Icon name="captions" /></button>
        <button v-if="transcript" :title="captionsVisible ? '隐藏字幕 (C)' : '显示字幕 (C)'"
          :aria-label="captionsVisible ? '隐藏字幕' : '显示字幕'" :aria-pressed="captionsVisible"
          @click="captionsVisible = !captionsVisible"><Icon :name="captionsVisible ? 'captions' : 'captionsOff'" /></button>
        <button :title="pip ? '退出画中画 (P)' : '画中画 (P)'" :aria-pressed="pip" :disabled="pipChanging || (!pip && !canFloat)"
          @click="togglePip"><Icon :name="pip ? 'dock' : 'pip'" /></button>
        <button v-if="!compact" :title="fullscreen ? '退出全屏 (F)' : '全屏 (F)'" @click="toggleScreen"><Icon :name="fullscreen ? 'shrink' : 'expand'" /></button>
      </div>
    </div>
    <div v-if="compact && desktop" title="调整小窗大小" class="pip-resize" @mousedown.left.prevent="dragPip(true)" />
  </section>
</template>
