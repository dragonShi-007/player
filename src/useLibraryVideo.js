import { computed, nextTick, onBeforeUnmount, onMounted, ref, shallowRef, watch } from 'vue'
import { Channel, convertFileSrc, invoke, isTauri } from '@tauri-apps/api/core'
import { NativeVideo, enginePreference } from './learning/native-video.js'
import { directMkv, playMkv } from './learning/mkv-playback.js'
import { clock } from './learning/media-format.js'
import { createAudioMonitor } from './learning/playback-audio.js'
import { playbackPosition } from './learning/playback-position.js'

// Only the ordinary player owns public history, archive writes and compatibility jobs.
export function useLibraryVideo(props, emit, { video, playing, failure, volume, muted, native = shallowRef(null), canvas, activate }) {
  let failedSave = false
  const position = playbackPosition(props.positionKey, props.entry, time => {
    if (props.entry) void invoke('save_video_position', { path: props.source, time }).catch(() => {
      if (!disposed && !failedSave) emit('message', '视频库进度写入失败，已尝试保存在本机浏览记录中。')
      failedSave = true
    })
  })
  const preview = ref(props.initialPreview || ''), foreground = ref(null)
  const conversion = computed(() => props.background || foreground.value)
  const canReturn = ref(false)
  const fullTranscode = ref(false)
  const nativeFallback = ref(false)
  // Never hand an unsupported raw MKV to WebKit, even for one render.
  const remux = !!props.entry?.requiresRemux
  const mkv = directMkv(props.entry) && !props.initialPreview
  const direct = computed(() => mkv && !preview.value)
  const streamUrl = computed(() => preview.value || (remux ? null : props.src))
  const useNative = computed(() => streamUrl.value && props.source && (nativeFallback.value || streamUrl.value.startsWith('preview:')))
  const engine = activate && props.source && isTauri() && !remux && !props.initialPreview && !props.entry?.legacy
    ? enginePreference() : 'system'
  let triedNative = false
  const preferNative = engine === 'mpv' || (engine === 'auto' && !mkv && props.entry?.track > 0)
  const nativeBusy = ref(preferNative)
  const mediaUrl = computed(() => native.value || nativeBusy.value || direct.value ? null : useNative.value
    ? convertFileSrc(streamUrl.value.slice(streamUrl.value.lastIndexOf('/') + 1), 'preview')
    : streamUrl.value)
  const audioMonitor = createAudioMonitor()
  let autoRepair = true
  const details = ref(null)
  const directTracks = ref([])
  const audioTracks = computed(() => native.value?.info.tracks || (direct.value ? directTracks.value : details.value?.tracks || [])), selectedAudioTrack = ref(props.entry?.track || 0)
  let job, resume, disposed = false, autoStart = !!props.continuation

  let stopDirect
  function detach() {
    stopDirect?.()
    stopDirect = null
  }
  function stopNative() {
    native.value?.close()
    native.value = null
  }
  async function tryNative(fallback) {
    if (disposed || native.value || conversion.value) return
    if (triedNative || engine === 'system' || preview.value) return fallback()
    triedNative = true
    const web = video.value
    if (web?.currentTime > 0 || (web && !web.paused)) {
      resume ??= { time:web.currentTime, play:!web.paused || playing.value }
    }
    web?.pause()
    detach()
    nativeBusy.value = true
    failure.value = ''
    let decoder
    try {
      const info = await invoke('mpv_open',{sourceUrl:props.src,track:selectedAudioTrack.value})
      decoder = new NativeVideo(props.src,canvas.value,info,error => {
        if (!disposed && native.value === decoder) {
          playing.value = false
          emit('playing',false)
          failure.value = error.message || '原生播放已中断，请尝试兼容播放。'
        }
      })
      if (disposed || preview.value) return decoder.close()
      await decoder.draw(true)
      if (disposed || preview.value) return decoder.close()
      autoRepair = false
      if (selectedAudioTrack.value !== info.track) {
        selectedAudioTrack.value = info.track
        emit('track',info.track)
      }
      committedUrl = ''
      activate(decoder)
      if (!mkv && !details.value) loadDetails()
      emit('message','libmpv 原生直放 · 未转码')
    } catch (error) {
      decoder?.close()
      if (disposed) return
      if (decoder && native.value === decoder) stopNative()
      nativeBusy.value = false
      if (engine === 'mpv') emit('message','libmpv 不可用，已切回系统解码。')
      fallback()
    } finally { nativeBusy.value = false }
  }
  function failDirect(message) {
    if (disposed || nativeBusy.value || native.value || failure.value) return
    void tryNative(() => { failure.value = message + '。可选择兼容播放，优先保留原画质。' })
  }
  function startDirect(index) {
    detach()
    failure.value = ''
    autoRepair = false
    stopDirect = playMkv(video.value, {
      session:props.src, size:props.entry.mediaBytes, track:index,
      onTracks(tracks, chosen) {
        directTracks.value = tracks
        if (chosen !== selectedAudioTrack.value) {
          selectedAudioTrack.value = chosen
          emit('track', chosen)
          if (chosen !== index) emit('message', '已选择系统可直接播放的音轨。')
        }
      },
      onError:failDirect
    })
  }
  watch(preview, value => { if (value) { detach(); stopNative() } }, { flush:'sync' })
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
    if (disposed || nativeBusy.value || !props.source || conversion.value) return false
    const targetAudioTrack = audioTracks.value.length || audioTrack ? audioTrack : null
    const element = video.value
    canReturn.value = !element.error && element.videoWidth > 0
    resume ??= { time: element.currentTime || 0, play: !element.paused || playing.value }
    audioMonitor.reset()
    autoRepair = false
    element.pause()
    failure.value = ''
    if (mode !== 'track' && mode !== 'sdr' && !targetAudioTrack && !props.generating && props.entry) {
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
        id, path: props.source, sourceUrl: props.src, force: mode === 'full' || mode === 'sdr',
        switching: mode === 'track' || mode === 'sdr' || props.generating,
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
  function converted(output, detail, clip) {
    if (disposed) return
    if (!output) {
      failure.value = detail
      if (detail === '已取消' && canReturn.value) returnToPlayback()
      return
    }
    if (clip && clip.currentTime > 0) {
      volume.value = clip.volume
      muted.value = clip.muted
      resume = { time: clip.currentTime, play: !clip.paused || clip.ended }
      clip.pause()
    }
    failure.value = ''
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
    if (native.value) {
      const decoder = native.value
      if (!audioTracks.value[next]) return
      await decoder.control('track',next)
      if (disposed || decoder.closed || native.value !== decoder) return
      selectedAudioTrack.value = next
      committedUrl = ''
      await decoded()
      emit('track',next)
      return
    }
    if (direct.value) {
      if (!audioTracks.value[next] || audioTracks.value[next].disabled) return
      resume = { time:video.value.currentTime, play:!video.value.paused }
      committedUrl = ''
      startDirect(next)
      return
    }
    if (!await prepare('track', next)) event.target.value = String(previous)
    else emit('track', next)
  }
  function playbackError() {
    const element = video.value
    if (disposed || nativeBusy.value || native.value || !element || !streamUrl.value || conversion.value || failure.value || element.error?.code === 1) return
    if (direct.value) {
      failDirect('系统未能直接解码此 MKV')
      return
    }
    if (!props.source) failure.value = '浏览器无法解码此视频，请使用桌面版的兼容播放。'
    else if (!useNative.value && [2, 4].includes(element.error?.code)) {
      // WebView network policy can block loopback even when the codec is supported.
      resume ??= { time: element.currentTime || 0, play: !element.paused || playing.value }
      nativeFallback.value = true
    }
    else if (fullTranscode.value || (preview.value && props.entry?.bytes >= 1024 ** 3)) {
      canReturn.value = false
      failure.value = '兼容视频仍无法播放，请尝试重新转码。'
    }
    else void tryNative(() => void prepare(preview.value ? 'full' : 'remux'))
  }
  function checkAudio() {
    if (!autoRepair || nativeBusy.value || native.value || disposed || conversion.value || failure.value || !props.source) return
    if (audioMonitor.missing(video.value, audioTracks.value[selectedAudioTrack.value])) {
      emit('message', '检测到原片有音轨，但播放器未解码音频，正在尝试恢复声音。')
      void tryNative(() => void prepare('audio'))
    }
  }
  function restorePlayback(saved) {
    if (conversion.value) return
    const element = video.value
    const time = resume?.time || saved
    if (time > 0) element.currentTime = Math.min(time, element.duration || time)
    if (saved && !resume?.time) emit('message', `已从 ${clock(saved)} 继续播放`)
    if (autoStart || resume?.play || (saved && props.entry)) {
      autoStart = false
      void element.play().catch(error => {
        if (!disposed && error.name !== 'AbortError') emit('message', '请点击播放以继续观看')
      })
    }
    resume = null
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
      const info = await invoke('commit_video', { sourceUrl: props.src, streamUrl: url, duration: element.duration,
        directTrack:direct.value || native.value ? selectedAudioTrack.value : null })
      if (!disposed && url === streamUrl.value) {
        emit('archived', info)
        if (mkv && !direct.value) loadDetails(props.source)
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
  let restoreAfterMigration = 0
  function loadDetails(path = props.source) {
    if (disposed || !path) return
    invoke('video_details', { path })
      .then(result => { if (!disposed && props.source === path) details.value = result })
      .catch(() => {})
  }
  function initializeWeb() {
    if (props.source && isTauri()) {
      if (direct.value) {
        startDirect(selectedAudioTrack.value)
        return
      }
      if (props.entry?.legacy && !props.initialPreview && !props.generating) {
        restoreAfterMigration = selectedAudioTrack.value
        void prepare('audio', 0)
      } else if (selectedAudioTrack.value && !props.initialPreview) {
        void prepare('track')
      }
      if (!props.entry?.requiresRemux) loadDetails()
    }
  }
  watch(() => props.source, path => {
    if (path && !props.entry?.requiresRemux && !direct.value) loadDetails(path)
  })
  onMounted(() => {
    if (preferNative) void tryNative(initializeWeb)
    else initializeWeb()
  })
  onBeforeUnmount(() => {
    disposed = true
    native.value?.close()
    releasePreview()
  })
  return {
    position, mediaUrl, nativeBusy, direct, detach, loadDetails, preview, conversion, canReturn, fullTranscode, details, audioTracks, selectedAudioTrack,
    prepare, converted, returnToPlayback, selectAudioTrack, playbackError, decoded, restorePlayback,
    checkAudio, resetAudio:audioMonitor.reset, resuming:() => !!resume
  }
}
