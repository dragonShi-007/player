<script setup>
import UiPerformance from './UiPerformance.vue'
import { showPerformance } from './ui-performance.js'
import { computed, nextTick, provide, reactive, toRef, onBeforeUnmount, onMounted, ref, shallowReactive, shallowRef, watch } from 'vue'
import { Channel, convertFileSrc, invoke, isTauri } from '@tauri-apps/api/core'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { getCurrentWebview } from '@tauri-apps/api/webview'
import { listen } from '@tauri-apps/api/event'
import { ask, open } from '@tauri-apps/plugin-dialog'
import dialogPolyfill from 'dialog-polyfill'
import { directMkv } from './learning/mkv-playback.js'
import { VideoLearningView } from './learning/video-learning-view.js'
import { appendRecognition, applyTranslation, normalizeTranscript } from './learning/video-transcript.js'
import { parseMusicLyrics } from './learning/music-lyrics.js'
import { browserFileId } from './learning/playback-position.js'
import { exportSrt, parseSubtitleFile, subtitleLimit } from './learning/subtitle-file.js'
import audioTypes from './learning/audio-extensions.json'
import lyricsLanguages from './learning/lyrics-languages.json'
import videoTypes from './learning/video-extensions.json'
import Icon from './Icon.vue'
import TranscriptEditor from './TranscriptEditor.vue'
import { alignCaptions, alignment } from './learning/align.js'
import { correctionKey, applyCorrections, revise } from './learning/corrections.js'
import { providePlaybackOptions } from './usePlaybackOptions.js'
import { collectionKey, validLists } from './learning/music-collection.js'
import { useCollection } from './useCollection.js'
import SettingsCenter from './SettingsCenter.vue'
import PrivateLibrary from './PrivateLibrary.vue'
import SoundHome from './SoundHome.vue'
import './pulse.css'
import { albumStyle, sceneFor } from './learning/appearance.js'
import MusicPlayer from './MusicPlayer.vue'
import { useSystemMedia } from './useSystemMedia.js'
import { useDesktopLyrics } from './useDesktopLyrics.js'
import { musicOptions, musicPreferences, createPlayOrder } from './learning/music-player.js'
import { provideLyricClock } from './useLyricClock.js'
import { validMode, limitOffset } from './learning/karaoke.js'
import { readPreference, savePreference } from './learning/lyric-window.js'
import MusicLyrics from './MusicLyrics.vue'
import { useListening } from './useListening.js'
import MusicPlaylist from './MusicPlaylist.vue'
import Player from './Player.vue'
import { startMaintenance } from './maintenance.js'
import VideoOutline from './VideoOutline.vue'
import { videoGroups, videoQueue } from './learning/video-queue.js'
import VideoLibrary from './VideoLibrary.vue'
import ModelManager from './ModelManager.vue'
import TaskQueue from './TaskQueue.vue'
import { captionChoices, captionTranscript } from './learning/embedded-captions.js'
import { importVideo, importProgress, convertVideo, interruptConversion, scanCaptions } from './learning/video-conversion.js'
import { createQueue, pending, belongsTo } from './learning/task-queue.js'

const desktop = isTauri()
const shortcut = /Mac/.test(navigator.platform) ? '⌘ O' : 'Ctrl O'
const settingsShortcut = /Mac/.test(navigator.platform) ? '⌘ ,' : 'Ctrl ,'
const shortcuts = [[shortcut, '打开视频或音乐'], [settingsShortcut, '打开设置'], ['空格', '播放或暂停'], ['←  →', '后退或前进 5 秒'], ['↑  ↓', '调整音量'], ['M', '静音或恢复'], ['F', '切换全屏'], ['A / B', '标记循环起点和终点'], ['X', '清除区间循环'], ['P', '切换视频画中画'], ['Esc', '退出画中画或全屏'], ['Shift + ←  →', '上一首或下一首']]
const subtitleTypes = ['srt', 'vtt', 'json']
const light = ref(document.documentElement.dataset.theme === 'light')
const player = ref(null), musicPlayer = ref(null), sidebar = ref(null), picker = ref(null), help = ref(null), settings = ref(null)
const media = shallowRef(null), transcript = shallowRef(null), generated = ref(false), panelOpen = ref(true)
const musicLibrary = ref([]), musicPanel = ref('playlist'), pickerMultiple = ref(false)
const playlistCollapsed = ref(false)
const browse = ref('')
const videoLibrary = shallowRef([])
const staging = ref('')
let stagingId = null
function cancelStaging() {
  if (!stagingId) return
  const id = stagingId
  stagingId = null
  staging.value = ''
  void invoke('cancel_import',{id}).catch(notify)
}
const otherVideos = shallowRef([])
const catalogVideos = computed(() => videoLibrary.value.concat(otherVideos.value))
const retention = ref(0)
let cleanTimer
async function cleanupTrash() {
  if (!retention.value) return
  let removed = 0
  for (const item of otherVideos.value) {
    const days = retention.value
    if (!days) break
    if (!item.deletedAt || item.missing || Date.now() - item.deletedAt < days * 86400000) continue
    try {
      await invoke('manage_video', { id:item.id, signature:item.fileSignature, change:{ action:'purge', days } })
      removed++
    } catch { /* Retry busy or offline entries on the next pass. */ }
  }
  if (removed) await refreshVideos()
}
async function setRetention(days) {
  if (days && !await ask('将永久删除回收站中已满 ' + days + ' 天的视频及关联字幕，包括已有的过期条目。确认启用？', {kind:'warning'})) return
  retention.value = days
  localStorage.setItem('video-trash-days', String(days))
  void cleanupTrash()
}
async function batchImport(files) {
  try {
    const paths = files || await invoke('select_video_folder')
    if (!paths.length) return notify('未选择可导入的视频')
    if (!await ask('将依次验证 ' + paths.length + ' 个视频。成功后原文件会移入视频库，无法直放时会尝试转换并仅保留兼容版。重复或失败的原文件保留在原处。', { title:'批量导入', kind:'warning' })) return
    const count = queue.addVideos(paths.map(path => ({ path, name:fileName(path) })))
    notify(count + ' 个视频已加入后台任务')
    if (count) showTasks()
  } catch (e) { notify(e) }
}
const musicActionDialog = ref(null), musicAction = shallowRef(null)
const musicCurrent = ref(0), musicPlaying = ref(false)
const lyricMode = ref(validMode(readPreference('music-lyric-mode')))
const lyricDelay = ref(0)
const offsetKey = computed(() => media.value?.kind === 'audio' ? 'music-lyric-delay:' + media.value.source : null)
watch(offsetKey, key => { lyricDelay.value = key ? limitOffset(readPreference(key)) : 0 })
watch(lyricDelay, value => { if (offsetKey.value) savePreference(offsetKey.value, value) })
watch(lyricMode, mode => savePreference('music-lyric-mode', mode))
const music = reactive(musicPreferences(readPreference('music-player')))
const preferencesDialog = ref(null)
const preferencesOpen = ref(false)
const scene = ref(sceneFor(readPreference('home-scene-v2')).id)
const privateView = shallowRef(null), privateLibrary = ref(null), watchingPrivate = ref(false)
// Keep the active player mounted while the user browses a collection.
const page = computed(() => privateView.value ? 'vault' : browse.value || (media.value ? '' : 'home'))
function navigate(to) {
  privateLibrary.value?.close()
  browse.value = to
}
const followCover = ref(readPreference('cover-accent') !== false)
const albumTint = computed(() => media.value?.kind === 'audio'
  ? albumStyle(followCover.value, music.theme, musicPlayer.value) : null)
watch(scene, value => savePreference('home-scene-v2', value))
watch(followCover, value => savePreference('cover-accent', value))
if (desktop) watch(light, value => {
  void getCurrentWindow().setTheme(value ? 'light' : 'dark').catch(error => console.warn('窗口主题未同步', error))
}, { immediate: true })
const musicScreen = ref(false)
const lowPower = toRef(music, 'lowPower')
provide(musicOptions, music)
provideLyricClock(musicCurrent, musicPlaying, lyricDelay, lowPower)
watch(music, value => savePreference('music-player', value))
watch(() => media.value?.kind, kind => {
  if (kind === 'audio' || !musicScreen.value) return
  musicScreen.value = false
  if (desktop) void getCurrentWindow().setFullscreen(false).catch(notify)
  else if (document.fullscreenElement) void document.exitFullscreen().catch(notify)
})
const musicDuration = ref(0), lyricsSidecar = shallowRef(null)
const dragging = ref(false), message = ref(''), importing = ref(false)
const model = ref(''), language = ref('auto'), options = ref(null), setupError = ref('')
const installing = shallowRef(null), downloadSource = ref('auto'), cancelling = ref(false)
const lyricsLanguage = ref('auto'), separateVocals = ref(false)
const enhance = ref(readPreference("refine-speech") === true)
watch(enhance, value => savePreference("refine-speech", value))
const cpuOnly = ref(false)
const performanceTiers = { compact: '节省内存', balanced: '均衡', large: '高性能' }
for (const [name, setting] of Object.entries({ separateVocals, cpuOnly })) {
  try { setting.value = localStorage.getItem(name) === 'true' } catch {}
  watch(setting, enabled => {
    try { localStorage.setItem(name, String(enabled)) } catch {}
  })
}
const dataWriting = ref(false)
const busy = computed(() => importing.value || !!installing.value || dataWriting.value)
const localModel = 'local:gemma-3-12b'
const manager = ref(false), recognizer = ref('auto'), removing = ref(false)
try {
  recognizer.value = localStorage.getItem('speechModel') || 'auto'
  model.value = localStorage.getItem('translationModel') || ''
} catch {}
watch(recognizer, value => { try { localStorage.setItem('speechModel', value) } catch {} })
watch(model, value => { try { localStorage.setItem('translationModel', value) } catch {} })
const themeTitle = computed(() => light.value ? '切换到深色模式' : '切换到浅色模式')
let timer, dragDepth = 0, revision = 0, cacheRead = 0, learningView
const cleanup = []
const taskDialog = ref(null), taskOpen = ref(false), unread = ref(0)
const destination = shallowRef(null)
let taskStorage
try { if (desktop) taskStorage = localStorage } catch {}
const queue = createQueue({
  execute: runTask, storage: taskStorage,
  interrupt: (runId, task) => task.request.kind === 'conversion'
    ? interruptConversion(runId, task) : invoke('cancel_generation', { runId }),
  discard: async (taskId, task) => {
    if (task.request.kind !== 'conversion') return invoke('discard_task', { taskId })
    const session = task.session
    task.session = task.controller = null
    if (!session) return
    if (session === media.value) {
      if (task.output) {
        const remux = session.entry.requiresRemux || directMkv(session.entry)
        archived(task.output.info)
        if (remux) void loadCaptions(session, session.otherCaptions)
      }
      player.value?.converted(task.output, task.detail)
    } else {
      await invoke('release_playback', { id: session.url })
    }
    task.output = null
  },
  report: (text, completed) => {
    notify(text)
    if (completed) {
      if (!taskDialog.value?.open) unread.value++
      void invoke('notify_task', { message: text }).catch(() => {})
      void refreshVideos()
    }
  }
})
const activeTasks = computed(() => queue.tasks.filter(pending))
const conversion = computed(() => activeTasks.value.find(t => t.request.kind === 'conversion' && t.session === media.value))
function enqueueConversion(mode) {
  const current = media.value
  const entry = current.entry
  if (!queue.add(current.name, {
    kind: 'conversion', path: current.source, videoId: entry.id, mode,
    original: entry.previousKey ? current.original : null, signature: entry.previousKey || entry.positionKey
  }, current)) return showTasks()
  notify('视频已加入后台任务，可继续打开其他视频或音乐。')
}
const mediaPending = computed(() => activeTasks.value.some(t => t.request.path === media.value?.source))
function trackOf(current) {
  return current?.kind === 'audio' ? null : player.value?.selectedAudioTrack ?? current?.entry?.track ?? 0
}
function taskFor(current, track = trackOf(current)) {
  return activeTasks.value.find(t => belongsTo(t, current?.source, track))
}
const progress = computed(() => taskFor(media.value))
function showTasks() {
  unread.value = 0
  taskOpen.value = true
  taskDialog.value.showModal()
}
function attachLive(current, track) {
  const task = taskFor(current, track)
  if (!task?.live) return false
  current.embedded = task.request.embedded ?? null
  transcript.value = task.live
  generated.value = !task.request.captions
  return true
}

function notify(error) {
  message.value = error?.message || String(error)
  clearTimeout(timer)
  timer = setTimeout(() => { message.value = '' }, 5500)
}
function toggleTheme() {
  light.value = !light.value
  const theme = light.value ? 'light' : 'dark'
  document.documentElement.dataset.theme = theme
  try { localStorage.setItem('daowave-theme-v2', theme) } catch {}
}
function fileName(file) { return typeof file === 'string' ? file.split(/[\\/]/).pop() : file.name }
function extension(file) { return fileName(file).split('.').pop().toLowerCase() }
async function choose(subtitles = false, kind = 'video') {
  if (busy.value) return
  if (desktop && player.value) await player.value.exitPip()
  const extensions = subtitles ? subtitleTypes : kind === 'audio' ? audioTypes : videoTypes
  if (!desktop) {
    picker.value.accept = extensions.map(ext => `.${ext}`).join(',')
    pickerMultiple.value = kind === 'audio'
    picker.value.value = ''
    picker.value.click()
    return
  }
  try {
    const selected = await open({ multiple: !subtitles, filters: [{ name: subtitles ? '字幕' : kind === 'audio' ? '音乐' : '视频', extensions }] })
    if (selected) await loadFiles(Array.isArray(selected) ? selected : [selected])
  } catch (error) { notify(error) }
}
function clearMedia(stopAudio = true) {
  revision++
  cacheRead++
  if (stopAudio && desktop && media.value?.kind === 'audio') void invoke('audio_stop').catch(() => {})
  if (media.value?.kind === 'video') {
    if (desktop) {
      if (!conversion.value) void invoke('release_playback', { id: media.value.url }).catch(() => {})
    }
    else URL.revokeObjectURL(media.value.url)
  }
  media.value = transcript.value = null
  generated.value = false
  musicPlaying.value = false
  musicCurrent.value = 0
  musicDuration.value = 0
  lyricsSidecar.value = null
  lyricsLanguage.value = 'auto'
  message.value = ''
}
const playback = providePlaybackOptions(() => {
  privateLibrary.value?.stopForSleep()
  clearMedia()
  notify('睡眠定时结束，已关闭播放。')
})
const resetListening = useListening(media, musicPlayer, musicCurrent, musicPlaying, notify)
const collection = useCollection(musicLibrary, desktop, notify)
function restoredData() {
  collection.lists.value = validLists(readPreference(collectionKey) ?? [])
  collection.view.value = 'all'
  collection.selected.value = ''
  collection.source.value = null
  void refreshVideos()
}
const editDialog = ref(null), editing = shallowRef(null)
function corrected(data, current, generated, track = trackOf(current)) {
  const key = correctionKey(current, track, generated)
  return key ? applyCorrections(data, readPreference(key)) : data
}
async function alignImported() {
  const current = media.value, data = transcript.value, audioTrack = trackOf(current)
  const key = correctionKey(current, audioTrack, false)
  if (!key || !data || generated.value || progress.value || busy.value) return
  try {
    const speech = await invoke('cached_transcript', { path:current.source, audioTrack, reference:true })
    if (current !== media.value || data !== transcript.value) return
    const plan = alignment(data.segments, speech?.segments || [])
    const allowed = await ask(`已匹配 ${plan.matches} 句。整体偏移 ${plan.offset.toFixed(2)} 秒，时间比例 ${(plan.rate*100).toFixed(3)}%。保存为本机字幕校对？`, { title:'自动校时' })
    if (!allowed || current !== media.value || data !== transcript.value || progress.value || busy.value) return
    transcript.value = alignCaptions(data,plan,player.value.duration,key,localStorage)
    notify('已按本地语音时间校准导入字幕')
  } catch (error) { notify(error) }
}
function editLine(index) {
  if (busy.value || progress.value || transcript.value?.processing || !transcript.value?.segments[index]) return
  const key = correctionKey(media.value, trackOf(media.value), generated.value)
  if (!key) return notify('当前媒体无法保存修改')
  editing.value = { index, key, data: transcript.value }
  editDialog.value.showModal()
}
watch(transcript, value => {
  if (editing.value && value !== editing.value.data) editDialog.value?.close()
})
function editorTime() {
  return Math.max(0, (activePlayer.value?.current || 0) - (media.value?.kind === 'audio' ? lyricDelay.value : 0))
}
function commitLine(changes) {
  const { index, key, data } = editing.value
  if (data !== transcript.value || progress.value || key !== correctionKey(media.value, trackOf(media.value), generated.value)) throw Error('音轨或字幕已切换，请重新打开编辑器')
  const duration = activePlayer.value?.duration
  if (duration > 0 && changes && changes.end > duration + .001 && changes.end !== data.segments[index].end) {
    throw Error('结束时间不能超出媒体时长')
  }
  const updated = revise(data, index, key, changes, localStorage)
  editing.value = { index, key, data: updated }
  transcript.value = updated
}
const captionPreference = current => 'caption-track:' + current.entry.id
async function autoTranslate(current) {
  const data = transcript.value
  if (!desktop || current !== media.value || !data?.partial || generated.value ||
      current.savingCaption || current.entry.previousKey || mediaPending.value || busy.value || player.value?.conversion) return
  const track = trackOf(current)
  try {
    if (!model.value) await refreshModels()
    if (media.value !== current || transcript.value !== data || track !== trackOf(current) ||
        mediaPending.value || settings.value.open) return
    if (!model.value) return notify('字幕已显示。配置本地翻译模型后可补译缺少中文的句子。')
    await generate(true)
  } catch (error) { if (current === media.value) notify(error) }
}
async function chooseEmbedded(current, id) {
  if (media.value !== current) return
  const choice = current.choices?.find(c => c.id === id)
  if (!choice) {
    current.embedded = null
    transcript.value = null
    savePreference(captionPreference(current), null)
    return restoreTranscript(current, trackOf(current))
  }
  const key = ++cacheRead
  const audioTrack = trackOf(current)
  const cached = await invoke('cached_transcript', { path: current.source, audioTrack, embedded: id })
  if (key !== cacheRead || media.value !== current) return
  current.embedded = id
  savePreference(captionPreference(current), id)
  generated.value = false
  current.newCaptions = !cached
  transcript.value = corrected(cached ? captionTranscript(cached) : choice.data, current, false)
  if (!cached && choice.data.partial) {
    current.savingCaption = true
    try { await invoke('save_video_subtitle', { sourceUrl: current.url, path: current.source, audioTrack, embedded: id, transcript: choice.data }) }
    finally { current.savingCaption = false }
  }
  if (key === cacheRead && !cached) void autoTranslate(current)
}
async function loadCaptions(current, manual) {
  const result = await scanCaptions(current)
  if (media.value !== current || !result) return
  if (result.failed) return notify('无法读取内封字幕，请检查本机引擎是否为最新版本。')
  if (result.skipped || result.truncated) notify('部分字幕为图像格式或超出支持范围，可使用本地语音识别。')
  if (!result.tracks?.length && !result.companions?.length) return
  try {
    current.choices = captionChoices(result.tracks, result.companions)
    const previous = readPreference(captionPreference(current))
    const selected = current.choices.find(c => c.id === previous)
    if (!manual && !taskFor(current) && (!transcript.value || selected)) {
      await chooseEmbedded(current, selected?.id ?? current.choices[0].id)
    }
  } catch (error) { if (current === media.value) notify(error) }
}
async function restoreTranscript(current, audioTrack, imported = null) {
  if (!desktop || !current) return
  if (imported === null && attachLive(current, audioTrack)) return
  const key = ++cacheRead
  try {
    const data = await invoke('cached_transcript', { path: current.source, audioTrack, imported })
    if (!data || key !== cacheRead || media.value !== current || (transcript.value && imported === null)) return
    const result = data.imported && current.kind === 'video' ? captionTranscript(data) : normalizeTranscript(data)
    if (current.kind === 'video') { current.otherCaptions = true; current.newCaptions = false }
    result.hasAlternate = Boolean(data.hasAlternate)
    if (current.kind === 'audio') result.lyrics = data.lyrics
    transcript.value = corrected(result, current, !data.imported, audioTrack)
    generated.value = !data.imported
    if (data.partial && !taskFor(current, audioTrack)) notify('已恢复原文和部分译文，可继续补译。')
  } catch (error) {
    if (key === cacheRead) notify(error)
  }
}
function changeAudioTrack(index) {
  if (media.value?.embedded) return
  transcript.value = null
  generated.value = false
  void restoreTranscript(media.value, index)
}
async function clearTranscriptCache() {
  if (activeTasks.value.some(t => t.request.audioTrack === null)) {
    setupError.value = '仍有歌词任务，请在任务结束后再清理其缓存。'
    return
  }
  if (busy.value || !await ask('清除本机歌词及旧版识别缓存？视频库中的字幕、译文和播放进度会保留。', {
    title: '清除识别缓存', kind: 'warning'
  })) return
  try {
    await invoke('clear_transcript_cache')
    cacheRead++
    if (generated.value && media.value?.kind === 'audio') {
      generated.value = false
      transcript.value = null
    }
    notify('已清除识别缓存')
  } catch (error) { setupError.value = error.message || String(error) }
}
async function chooseMusicAction(action) {
  musicAction.value = action
  await nextTick()
  const dialog = musicActionDialog.value
  dialog.returnValue = ''
  return new Promise(resolve => {
    dialog.addEventListener('close', () => {
      musicAction.value = null
      resolve(dialog.returnValue)
    }, { once: true })
    dialog.showModal()
  })
}
let libraryRead = 0
async function refreshVideos(force = false) {
  const key = ++libraryRead
  try {
    const [items, target] = await Promise.all([invoke('list_videos', {force:force === true}), invoke('video_destination')])
    if (key === libraryRead) {
      videoLibrary.value = items.filter(i => !i.deletedAt && !i.missing)
      otherVideos.value = items.filter(i => i.deletedAt || i.missing)
      destination.value = target
    }
  } catch (error) { notify(error) }
}
async function deleteVideo(item, change = {action:"trash"}) {
  if (activeTasks.value.some(t => t.request.path === item.path)) throw new Error('请先取消此视频的后台任务。')
  if (change.action === 'purge' && !await ask('永久删除《' + item.name + '》及字幕、译文和播放记录？此操作无法撤销。', {kind:'warning',okLabel:'永久删除'})) return
  if (media.value?.entry?.id === item.id) {
    const id = media.value.url
    clearMedia()
    await nextTick()
    await invoke('release_playback', { id })
  }
  await invoke('manage_video', { id: item.id, signature: item.fileSignature, change })
  if (change.action === 'trash') notify('已移至回收站，可以恢复。')
  await refreshVideos()
}
function canProtect(item) {
  return !activeTasks.value.some(t => t.request.path === item.path || t.request.videoId === item.id)
}
async function showPrivate(item = null) {
  if (!desktop || busy.value || privateView.value) return
  if (item && !canProtect(item)) return notify('请先结束这个视频的后台任务。')
  if (media.value) {
    if (media.value.kind === 'video') await player.value?.exitPip()
    clearMedia()
    await nextTick()
  }
  privateView.value = { item }
}
function movedPrivate(item) {
  if (item.id) {
    libraryRead++
    videoLibrary.value = videoLibrary.value.filter(v => v.id !== item.id)
    for (let i = queue.tasks.length - 1; i >= 0; i--) {
      const task = queue.tasks[i]
      if (!pending(task) && (task.request.path === item.path || task.request.videoId === item.id)) queue.tasks.splice(i,1)
    }
  }
  void refreshVideos()
}
function showLibrary() {
  navigate('videos')
  void refreshVideos()
}
function archived(info) {
  libraryRead++
  videoLibrary.value = [info, ...videoLibrary.value.filter(item => item.id !== info.id)]
  if (info.notice) notify(info.notice)
  else if (media.value?.entry?.previousKey) notify('视频已移入视频库，可在顶部「视频库」中重新打开。')
  if (media.value?.entry?.id === info.id) {
    media.value.entry = info
    if (info.path) media.value.source = info.path
    const current = media.value
    if (directMkv(info) && !current.scanning) {
      void loadCaptions(current, current.otherCaptions).finally(() => {
        if (current === media.value) player.value?.loadDetails?.()
      })
    }
    if (current.newCaptions) void nextTick().then(() => autoTranslate(current))
  }
}
const groupedVideos = computed(() => videoGroups(videoLibrary.value))
const episodes = computed(() => videoQueue(groupedVideos.value, media.value?.entry?.id, playback.videoOrder))
async function advanceVideo(entry) {
  if (busy.value || privateView.value || !entry || media.value?.kind !== 'video') return
  const current = media.value
  if (entry.id === current.entry?.id) return
  await player.value?.exitPip()
  if (media.value === current) await loadFiles([entry.path], entry.id, null, current)
}
function selectVideo(entry, startAt) {
  if (busy.value) return
  browse.value = ''
  if (media.value?.entry?.id !== entry.id || media.value.source !== entry.path) void loadFiles([entry.path], entry.id, startAt)
  else if (Number.isFinite(startAt)) player.value?.seek(startAt)
}
async function loadFiles(files, libraryId = null, startAt = null, previous = null) {
  if (busy.value || !files.length) return
  const videos = files.filter(file => videoTypes.includes(extension(file)))
  const audios = files.filter(file => audioTypes.includes(extension(file)))
  const subtitles = files.filter(file => subtitleTypes.includes(extension(file)))
  if (desktop && videos.length > 1 && videos.length === files.length) return batchImport(videos)
  if (videos.length + audios.length + subtitles.length !== files.length || videos.length > 1 || (videos.length && audios.length) || subtitles.length > 1 || (audios.length && subtitles.length)) {
    return notify('请只选择一种媒体；音乐可批量导入，视频可附带一份 SRT、VTT 或 JSON 字幕。')
  }
  if (audios.length) {
    importing.value = true
    const imported = []
    try {
      let mode
      if (desktop) {
        mode = await chooseMusicAction({ count: audios.length, name: fileName(audios[0]) })
        if (!mode) return
        if (mode === 'move' && !await ask(`将选中的 ${audios.length} 首歌曲及同名歌词移动到应用音乐库？移动后，原目录将不再保留这些歌曲。其他歌曲共用的歌词会保留一份。`, {
          title: '确认移动原文件', kind: 'warning', okLabel: '移动入库', cancelLabel: '取消'
        })) return
      }
      for (const file of audios) {
        if (desktop) imported.push(await invoke('import_music', { path: file, mode }))
        else {
          const name = fileName(file)
          imported.push({ path: null, name, title: name.replace(/\.[^.]+$/, ''), url: URL.createObjectURL(file) })
        }
      }
      if (desktop) await refreshMusicLibrary()
      else musicLibrary.value = [...musicLibrary.value, ...imported]
      if (imported.length) {
        collection.view.value = 'all'
        collection.selected.value = ''
        await playMusicTrack(imported[0])
      }
    } catch (error) {
      if (desktop) {
        try { await refreshMusicLibrary() } catch {}
      }
      notify(imported.length ? `已添加 ${imported.length} 首，后续导入中止。${error?.message || error}` : error)
    } finally { importing.value = false }
    return
  }
  const source = videos[0]
  const [subtitle] = subtitles
  if (!source && (!media.value || media.value.kind !== 'video')) return notify('请先打开视频，或将视频和字幕一起拖入。')
  const detached = desktop && source && !libraryId && !subtitle
  if (stagingId && source) cancelStaging()
  const ticket = detached ? crypto.getRandomValues(new Uint32Array(4)).join('-') : null
  const before = revision
  if (!detached) importing.value = true
  try {
    if (source) {
      if (desktop && activeTasks.value.some(t => t.request.kind === 'conversion' &&
          (t.request.original === source || t.request.path === source || (libraryId && t.request.videoId === libraryId)))) {
        notify('视频正在等待转码或处理中，可在后台任务中查看。')
        return showTasks()
      }
      if (ticket) stagingId = ticket
      staging.value = desktop && !libraryId ? '正在检测重复视频…' : ''
      const onImport = importProgress(detail => { if (staging.value && ticket === stagingId) staging.value = detail })
      const opened = desktop ? await invoke('open_video_source', { path: source, libraryId, onImport, importId:ticket }) : { url: URL.createObjectURL(source) }
      if (ticket && (stagingId !== ticket || before !== revision || privateView.value)) {
        if (ticket === stagingId && !opened.duplicate && opened.item.previousKey && !privateView.value) {
          const session = { url:opened.url, entry:opened.item, source:opened.item.path }
          if (queue.add(fileName(source), {kind:'conversion', batch:true, mode:'remux', path:source, original:source}, session)) return
        }
        await invoke('release_playback', {id:opened.url})
        return
      }
      if (previous && media.value !== previous) {
        await invoke('release_playback', { id:opened.url })
        return
      }
      const continuation = previous ? player.value?.handoff() : libraryId ? {} : null
      if (!previous) browse.value = ''
      const entry = opened.item
      const key = desktop ? entry.positionKey : await browserFileId(source).catch(() => null)
      clearMedia()
      if (opened.duplicate) notify('已打开库中相同视频，所选文件保留在原处。')
      media.value = shallowReactive({ kind: 'video', revision, name: entry?.name || fileName(source), source: entry?.path || source,
        original: source, startAt, continuation, url: opened.url, preview: opened.preview, positionKey: key, entry })
      staging.value = false
      // Direct MKV sessions defer independent probes until the first decoded frame.
      if (entry?.requiresRemux) enqueueConversion('remux')
      else if (desktop && !directMkv(entry)) void scanCaptions(media.value)
    }
    if (!previous) panelOpen.value = true
    if (subtitle) {
      if (taskFor(media.value)) throw new Error('请先完成或取消当前音轨的字幕任务。')
      cacheRead++
      if (subtitle.size > subtitleLimit) throw new Error('字幕文件不能超过 16 MB')
      const text = desktop ? await invoke('read_subtitle', { path: subtitle }) : await subtitle.text()
      if (text.includes('\uFFFD') || text.includes('\0')) throw new Error('无法识别字幕编码，请转换为 UTF-8 后再导入。')
      transcript.value = desktop ? captionTranscript(parseSubtitleFile(text)) : parseSubtitleFile(text)
      generated.value = false
      if (desktop) {
        media.value.embedded = null
        media.value.newCaptions = true
        media.value.otherCaptions = true
        savePreference(captionPreference(media.value), null)
        const imported = transcript.value
        imported.hasAlternate = await invoke('save_video_subtitle', { sourceUrl: media.value.url, path: media.value.source,
          audioTrack: player.value?.selectedAudioTrack ?? media.value.entry.track, transcript: imported })
        if (transcript.value === imported) transcript.value = corrected({ ...imported }, media.value, false)
      } else transcript.value = corrected(transcript.value, media.value, false)
    } else if (source) {
      await restoreTranscript(media.value, media.value.entry?.track ?? 0)
    }
  } catch (error) {
    if (!ticket || ticket === stagingId) notify(error)
    if (source && subtitle && media.value?.kind === 'video' && !transcript.value) {
      await restoreTranscript(media.value, media.value.entry?.track ?? 0)
    }
  } finally {
    if (!detached) importing.value = false
    if (stagingId === ticket) {
      stagingId = null
      staging.value = ''
    }
    if (desktop && media.value?.kind === 'video') {
      if (source && media.value.original === source && !media.value.entry?.requiresRemux && !directMkv(media.value.entry)) void loadCaptions(media.value, !!subtitle)
      if (subtitle && media.value.newCaptions) void autoTranslate(media.value)
    }
  }
}
async function refreshMusicLibrary() {
  if (!desktop) return
  musicLibrary.value = await invoke('list_music')
  void collection.index()
}
function showPlaylist(name = '') {
  collection.view.value = name ? 'lists' : 'all'
  collection.selected.value = name
  navigate('music')
}
function toggleMusicPanel() {
  musicPanel.value = musicPanel.value === 'playlist' ? 'lyrics' : 'playlist'
  if (musicPanel.value === 'playlist') playlistCollapsed.value = false
  panelOpen.value = true
}
async function playMusicTrack(track, continuing = false, fadeMs = null) {
  if (!continuing) {
    browse.value = ''
    collection.start()
  }
  clearMedia(fadeMs == null)
  const source = track.path || track.url
  media.value = {
    kind: 'audio', revision, name: track.name, fadeMs,
    source, url: desktop ? convertFileSrc(track.path) : track.url
  }
  musicPanel.value = playlistCollapsed.value ? 'lyrics' : 'playlist'
  panelOpen.value = true
  if (desktop) {
    const current = media.value
    try {
      const file = await invoke('find_audio_lyrics', { path: track.path })
      if (media.value !== current) return
      if (attachLive(current, null)) return
      if (file) lyricsSidecar.value = file
      else await restoreTranscript(current, null)
    } catch (error) { if (media.value === current) notify(error) }
  }
}
async function removeMusic(track) {
  if (activeTasks.value.some(t => t.request.path === track.path)) return notify('请先取消这首歌曲的后台任务。')
  if (busy.value) return
  if (desktop) {
    importing.value = true
    try {
      const action = await chooseMusicAction({ track })
      if (!action) return
      let confirmedFiles = null
      if (action === 'delete') {
        confirmedFiles = await invoke('music_deletion_files', { path: track.path })
        if (!await ask(`以下文件将从应用音乐库永久删除，无法撤销。\n\n${confirmedFiles.join('\n')}`, {
          title: '确认永久删除', kind: 'warning', okLabel: '永久删除', cancelLabel: '取消'
        })) return
      }
      if (media.value?.kind === 'audio' && media.value.source === track.path) {
        await invoke('audio_stop')
        clearMedia(false)
      }
      await invoke('remove_music', { path: track.path, confirmedFiles })
      collection.forget(track.path)
    } catch (error) { notify(error) }
    finally {
      importing.value = false
      try { await refreshMusicLibrary() } catch (error) { notify(error) }
    }
  } else {
    musicLibrary.value = musicLibrary.value.filter(item => item.url !== track.url)
    collection.forget(track.url)
    URL.revokeObjectURL(track.url)
    if (media.value?.kind === 'audio' && media.value.source === track.url) clearMedia()
  }
}
const { opened: floating, locked: lyricsLocked, mini, toggleMini, toggle: toggleLyrics, updateRow } =
  useDesktopLyrics({ desktop, media, player:musicPlayer, transcript, command: controlMusic, notify, mode: lyricMode, delay: lyricDelay, lowPower })
const selectTrack = createPlayOrder()
const playList = computed(() => {
  const queue = collection.queue.value
  return queue.some(t => (t.path || t.url) === media.value?.source) ? queue : musicLibrary.value
})
const gaplessNext = computed(() => {
  if (media.value?.kind !== 'audio' || music.order === 'shuffle' || playback.transition !== 'gapless' || playback.normalize) return null
  const paths = playList.value.map(t => t.path)
  const index = createPlayOrder()(paths,media.value.source,music.order,'ended')
  return paths[index] || null
})
function transitionMusic(ms) { controlMusic('ended', ms) }
function controlMusic(action, fadeMs = null) {
  if (mini.value && Number.isFinite(action?.seek) && media.value?.kind === 'audio') return musicPlayer.value?.seek(action.seek)
  if (action?.mode) { lyricMode.value = validMode(action.mode); return }
  if (action === 'toggle') return musicPlayer.value?.toggle()
  if (!['next', 'previous', 'ended'].includes(action) || media.value?.kind !== 'audio') return
  const list = playList.value
  const index = selectTrack(list.map(track => track.path || track.url), media.value.source, music.order, action)
  if (index >= 0) void playMusicTrack(list[index], true, fadeMs)
}
async function save() {
  const text = exportSrt(transcript.value)
  if (desktop) {
    try { if (await invoke('save_subtitle', { text })) notify('已保存 SRT 字幕') } catch (error) { notify(error) }
  } else {
    const link = document.createElement('a')
    link.href = URL.createObjectURL(new Blob([text], { type: 'text/plain;charset=utf-8' }))
    link.download = media.value.name.replace(/\.[^.]+$/, '.srt')
    link.click()
    setTimeout(() => URL.revokeObjectURL(link.href), 1000)
  }
}
async function refreshModels() {
  const info = await invoke('model_options')
  if (!info.vocalsReady) separateVocals.value = false
  if (recognizer.value !== 'auto' && !(recognizer.value === 'manual' && info.manual) &&
    !(recognizer.value === 'whisper' && info.inventory?.some(item => item.id === 'whisper' && item.ready))) recognizer.value = 'auto'
  if (!info.models.includes(model.value)) model.value = info.models.includes(info.preferred) ? info.preferred : info.models[0] || ''
  return info
}
async function chooseMlxModel(enabled) {
  setupError.value = ''
  try {
    const changed = await invoke('set_mlx_model', { enabled })
    if (changed && enabled) recognizer.value = 'auto'
    options.value = await refreshModels()
  } catch (error) { setupError.value = error.message || String(error) }
}
async function removeModel(id, name) {
  if (busy.value || removing.value) return
  removing.value = true
  setupError.value = ''
  try {
    if (!await ask(`删除「${name}」的本机权重和未完成的下载？以后使用时需要重新安装。已保存的视频、字幕和译文会保留。`, {
      title: '删除本机模型', kind: 'warning', okLabel: '删除模型', cancelLabel: '取消'
    })) return
    await invoke('remove_model', { id })
    options.value = await refreshModels()
  } catch (error) { setupError.value = error.message || String(error) }
  finally { removing.value = false }
}
async function install(source, only = null) {
  if (busy.value) return
  setupError.value = ''
  cancelling.value = false
  installing.value = { progress: 0, detail: source.endsWith('offline') ? '请选择离线文件夹…' : '正在准备安装…' }
  try {
    if (await invoke('install_models', { source, only })) {
      if (source.startsWith('vocals')) separateVocals.value = true
      else if (only !== 'whisper') model.value = localModel
      options.value = await refreshModels()
    }
  } catch (error) { setupError.value = error.message || String(error) }
  finally { installing.value = null }
}
async function pauseInstall() {
  cancelling.value = true
  try { await invoke('cancel_install') } catch (error) {
    cancelling.value = false
    setupError.value = error.message || String(error)
  }
}
async function configure(manage = false) {
  manager.value = manage === true
  setupError.value = ''
  options.value = null
  settings.value.showModal()
  try { options.value = await refreshModels() } catch (error) { setupError.value = error.message || String(error) }
}
async function generate(retry = false, segmentId) {
  const current = media.value
  if (busy.value || !current) return
  if (settings.value.open) settings.value.close()
  const lyrics = current.kind === 'audio'
  if (!lyrics && player.value?.conversion) return notify('请等待兼容播放转换完成后，再为当前音轨生成字幕。')
  if (!lyrics && current.entry?.previousKey) return notify('请等待视频成功入库后再生成字幕，以便保存结果。')
  const track = trackOf(current)
  if (retry && !model.value) {
    try { await refreshModels() } catch (error) { return notify(error) }
    if (current !== media.value || track !== trackOf(current)) return
  }
  const captions = !lyrics && retry && !generated.value
  if (captions && !transcript.value?.partial) return
  if (captions && !model.value) return notify('请先在「本地 AI」中配置翻译模型。')
  const added = queue.add(current.name, {
    captions, embedded: captions ? current.embedded : null,
    path: current.source, videoId: current.entry?.id, model: model.value,
    language: lyrics ? lyricsLanguage.value : language.value,
    enhance: enhance.value, cpuOnly: cpuOnly.value, recognizer: recognizer.value,
    separateVocals: !!(lyrics && (retry ? transcript.value?.lyrics?.separated : separateVocals.value)),
    audioTrack: track, retry, segmentId
  })
  if (!added) return showTasks()
  if (captions) current.newCaptions = false
  if (!lyrics && !captions) {
    current.embedded = null
    savePreference(captionPreference(current), null)
  }
  panelOpen.value = true
  if (lyrics) musicPanel.value = 'lyrics'
  if (queue.tasks.some(t => t.state === 'queued')) notify('已加入后台任务，可继续播放或切换媒体。')
}
async function runTask(task, extracted) {
  if (task.request.kind === 'conversion') return task.request.batch ? importVideo(task) : convertVideo(task)
  const request = { ...task.request, runId: task.runId }
  const lyrics = request.audioTrack === null
  const isCurrent = () => belongsTo(task, media.value?.source, trackOf(media.value))
  let live, finished = false, previous
  if (isCurrent()) cacheRead++
  function show(result) {
    task.live = live = shallowReactive(result)
    if (!isCurrent()) return
    cacheRead++
    previous = { transcript: transcript.value, generated: generated.value }
    transcript.value = live
    generated.value = !request.captions
    if (!lyrics && !request.embedded) media.value.otherCaptions = true
  }
  function preview(recognition) {
    if (request.retry || (live && !live.recognizing)) return
    if (!live) {
      const result = normalizeTranscript({ version: 3, language: recognition.language, segments: [], processing: true })
      result.recognizing = true
      result.segments = shallowReactive(result.segments)
      if (appendRecognition(result, recognition)) show(result)
    } else if (appendRecognition(live, recognition) && learningView?.transcript === live) {
      learningView.appendRows()
    }
  }
  function publish(data, processing) {
    const result = normalizeTranscript({ ...data, processing })
    result.hasAlternate = Boolean(data.hasAlternate || (request.captions && transcript.value?.hasAlternate && isCurrent()))
    if (lyrics) result.lyrics = data.lyrics
    result.recognizing = false
    result.segments = shallowReactive(result.segments)
    previous = null
    if (!processing && isCurrent()) Object.assign(result, corrected(result, media.value, !request.captions, request.audioTrack))
    if (!live) return show(result)
    // Replace the provisional timeline in place so playback, search and
    // scrolling survive the transition to translation and the final result.
    Object.assign(live, result)
    if (learningView?.transcript === live) void learningView.load()
  }
  // The channel belongs to this invocation. Late events cannot change another task.
  function discardPreview() {
    if (!live?.recognizing) return
    task.live = null
    if (transcript.value === live) {
      generated.value = previous?.generated ?? false
      transcript.value = previous?.transcript ?? null
      if (!previous) void restoreTranscript(media.value, request.audioTrack, false)
    }
    live = null
  }
  const onProgress = new Channel(event => {
    if (finished) return
    task.progress = event.progress
    if (task.state === 'running') task.detail = event.detail
    if (event.stage === 'recognition-reset') discardPreview()
    if (event.recognition) {
      try { preview(event.recognition) } catch (error) { notify(error) }
    }
    if (event.transcript) {
      extracted()
      try { publish(event.transcript, true) } catch (error) { notify(error) }
    }
    if (event.translation && applyTranslation(live, event.translation)) {
      if (learningView?.transcript === live) learningView.updateTranslation(event.translation.id)
      if (lyrics && transcript.value === live) updateRow(event.translation.id)
    }
  })
  try {
    const data = await invoke(lyrics ? 'generate_lyrics' : 'generate_subtitles', { onProgress, request })
    if (data.partial) extracted()
    publish(data, false)
    if (isCurrent() && transcript.value && !generated.value && !lyrics && !request.captions) {
      transcript.value = { ...transcript.value, hasAlternate: true }
    }
    return data
  } catch (error) {
    if (live?.recognizing) {
      // Only a complete recognition has a durable checkpoint for retries.
      discardPreview()
    } else if (live) {
      live.processing = false
      if (learningView?.transcript === live) void learningView.load()
    }
    throw error
  } finally {
    finished = true
  }
}
async function extractLyrics() {
  const current = media.value
  if (busy.value || current?.kind !== 'audio') return
  try {
    options.value = await refreshModels()
    if (media.value !== current) return
    if (options.value.installed) {
      await generate()
    } else {
      await configure()
    }
  } catch (error) { notify(error) }
}
async function analyze(index, language) {
  const data = transcript.value
  if (!model.value) await refreshModels()
  if (!model.value) throw new Error('请先点击顶部「本地 AI」安装模型，或启动已有的 Ollama 服务。')
  const start = Math.max(0, index - 2)
  const segments = data.segments.slice(start, index + 3).map(({ text, en, zh }) => ({ text, en, zh }))
  return invoke('analyze_sentence', { transcript: { language: data.segments[index].language || data.language, segments }, index: index - start, model: model.value, language })
}
watch([transcript, sidebar, player, () => player.value?.video], ([data, container, instance], previous, onCleanup) => {
  if (!data || !container || !instance?.video) return
  const view = new VideoLearningView({ video: instance.video, service: {
    transcript: () => data,
    edit: editLine,
    analyze: desktop ? analyze : null,
    retry: desktop && (generated.value || data.partial) ? segmentId => generate(true, segmentId) : null
  } })
  learningView = view
  container.append(view.dom)
  onCleanup(() => { view.destroy(); learningView = null })
}, { flush: 'post' })
watch([lyricsSidecar, musicDuration], ([file, duration]) => {
  if (!file || media.value?.kind !== 'audio' || generated.value) return
  try {
    transcript.value = corrected(parseMusicLyrics(file.content, file.extension, duration), media.value, false)
    generated.value = false
  } catch (error) {
    transcript.value = null
    notify(error)
  }
}, { flush: 'post' })

// The tray and the in-window controls operate the same playback instance.
const activePlayer = computed(() => media.value?.kind === 'audio' ? musicPlayer.value : player.value)
if (desktop) watch(() => activePlayer.value?.playing && activePlayer.value, (target, _, cleanup) => {
  const update = busy => void invoke('playback_load', { playing: !!target, busy }).catch(() => {})
  update(false)
  const el = target?.video
  if (!el?.getVideoPlaybackQuality) return
  let prev = el.getVideoPlaybackQuality(), slow = false
  const timer = setInterval(() => {
    const next = el.getVideoPlaybackQuality()
    const frames = next.totalVideoFrames - prev.totalVideoFrames
    const dropped = next.droppedVideoFrames - prev.droppedVideoFrames
    prev = next
    if (frames < 15 || el.seeking) return
    const busy = dropped >= 2 && dropped / frames > (slow ? .015 : .04)
    if (slow !== busy) { slow = busy; update(busy) }
  }, 3000)
  cleanup(() => clearInterval(timer))
}, { immediate: true })
const systemControls = ref(readPreference('system-media') !== false)
watch(systemControls, value => savePreference('system-media', value))
const syncNowPlaying = useSystemMedia({ media, player: activePlayer, enabled: systemControls, step: controlMusic, notify })
const trayStatus = computed(() => {
  const target = activePlayer.value
  return {
    title: media.value?.name || '',
    ready: !!target && !target.loading && !target.conversion && !target.failure,
    audio: media.value?.kind === 'audio',
    playing: !!target?.playing, muted: !!target?.muted || target?.volume === 0,
    floating: floating.value && !mini.value, locked: lyricsLocked.value, tasks: activeTasks.value.length
  }
})
async function trayAction({ payload: action }) {
  if (privateView.value) return
  if (action === 'tasks') {
    await player.value?.exitPip()
    if (!document.querySelector('dialog[open]')) showTasks()
    return
  }
  if (action === 'save') return player.value?.saveTime()
  if (trayStatus.value.audio) {
    if (action === 'lyrics') return toggleLyrics()
    if (action === 'previous' || action === 'next') return controlMusic(action)
  }
  if (!trayStatus.value.ready) return
  const target = activePlayer.value
  if (action === 'toggle') return target.toggle()
  if (action === 'mute') return target.toggleMute()
  if (action === 'louder' || action === 'quieter') {
    const volume = target.muted ? 0 : target.volume
    return target.setVolume(volume + (action === 'louder' ? 0.05 : -0.05))
  }
}
function showPreferences() {
  if (desktop) void refreshVideos()
  preferencesOpen.value = true
  preferencesDialog.value.showModal()
}
function keydown(event) {
  if (privateView.value) {
    if (event.code === 'Escape' && !event.defaultPrevented) privateLibrary.value?.close()
    return
  }
  if (event.code === 'Escape' && browse.value && !event.defaultPrevented &&
      !event.target.closest?.('input,textarea,select') && !document.querySelector('dialog[open]')) {
    event.preventDefault()
    browse.value = ''
    return
  }
  if ((event.ctrlKey || event.metaKey) && event.code === 'Comma') {
    event.preventDefault()
    if (!document.querySelector('dialog[open]') && !document.documentElement.classList.contains('video-pip')) showPreferences()
    return
  }
  if ((event.ctrlKey || event.metaKey) && event.code === 'KeyO') {
    event.preventDefault()
    if (!document.querySelector('dialog[open]')) void choose()
  }
}
function drop(files) {
  dragDepth = 0
  dragging.value = false
  if (!privateView.value && !document.querySelector('dialog[open]')) void loadFiles([...files])
}
let resizeTimer
function resizing() {
  document.documentElement.toggleAttribute('data-resizing',true)
  clearTimeout(resizeTimer)
  resizeTimer = setTimeout(() => document.documentElement.removeAttribute('data-resizing'),150)
}
onMounted(async () => {
  window.addEventListener('resize',resizing)
  // macOS 12 早期的 WKWebView 没有 HTMLDialogElement。
  for (const dialog of [editDialog.value, preferencesDialog.value, settings.value, help.value, musicActionDialog.value, taskDialog.value]) {
    if (dialog && !dialog.showModal) {
      dialog.classList.add('dialog-fallback')
      dialogPolyfill.registerDialog(dialog)
    }
  }
  window.addEventListener('keydown', keydown)
  if (!desktop) return
  try {
    const refreshVisibleVideos = () => {
      if (page.value === 'videos' || page.value === 'home') void refreshVideos()
    }
    window.addEventListener('focus', refreshVisibleVideos)
    cleanup.push(() => window.removeEventListener('focus', refreshVisibleVideos))
    cleanup.push(startMaintenance(notify))
    cleanup.push(await listen('tray-action', trayAction))
    cleanup.push(watch(() => JSON.stringify(trayStatus.value), () => {
      void invoke('sync_tray', { status: trayStatus.value }).catch(error => console.warn('托盘同步失败', error))
    }, { immediate: true, flush: 'post' }))
  } catch (error) { console.warn('托盘控制不可用', error) }
  try {
    const days = Number(localStorage.getItem('video-trash-days'))
    if ([7,30,90].includes(days)) retention.value = days
  } catch {}
  cleanTimer = setInterval(cleanupTrash, 3600000)
  void refreshVideos().then(cleanupTrash)
  if (activeTasks.value.length) notify('已恢复上次未完成的任务，请在「后台任务」中继续。')
  try { await refreshMusicLibrary() } catch (error) { notify(error) }
  try {
    cleanup.push(await listen('install-progress', event => { if (installing.value) installing.value = event.payload }))
    cleanup.push(await getCurrentWebview().onDragDropEvent(({ payload }) => {
      if (payload.type === 'drop') drop(payload.paths)
      else dragging.value = payload.type !== 'leave'
    }))
  } catch (error) { notify(error) }
})
onBeforeUnmount(() => {
  window.removeEventListener('resize',resizing)
  clearTimeout(resizeTimer)
  document.documentElement.removeAttribute('data-resizing')
  clearInterval(cleanTimer)
  cancelStaging()
  window.removeEventListener('keydown', keydown)
  for (const stop of cleanup) stop()
  clearTimeout(timer)
  clearMedia()
  if (!desktop) for (const track of musicLibrary.value) URL.revokeObjectURL(track.url)
})
</script>

<template>
  <div class="shell" :data-still="lowPower" :data-scene="scene" :class="{ 'album-tint': albumTint, home: !!page }" :style="albumTint"
    @dragover.prevent @dragenter.prevent="dragDepth++; dragging = true" @dragleave.prevent="dragging = --dragDepth > 0" @drop.prevent="drop($event.dataTransfer.files)">
    <UiPerformance v-if="showPerformance" />
    <header v-if="media && !page" class="topbar">
      <div class="brand">
        <img src="./assets/daowave.svg" width="36" height="36" alt="" />
        <strong>DaoWave</strong>
      </div>
      <div v-if="media" class="filename" :title="media.name">{{ media.name }}</div>
      <div class="actions">
        <button v-if="desktop" :disabled="busy" title="本地 AI 安装与设置" @click="configure"><Icon name="sparkle" /><span>本地 AI</span></button>
        <button v-if="desktop" class="task-button" title="后台任务" @click="showTasks">
          <Icon name="tasks" /><span>后台任务</span><b v-if="activeTasks.length">{{ activeTasks.length }}</b><i v-if="unread"></i>
        </button>
        <button v-if="media && desktop" :disabled="busy" title="打开视频库" @click="showLibrary"><Icon name="film" /><span>视频库</span></button>
        <button v-if="media" :disabled="busy" :title="desktop ? '打开其他视频，播放成功后移入视频库' : '打开其他视频'" @click="choose()"><Icon name="folder" /><span>打开视频</span></button>
        <button v-if="media" :disabled="busy" title="打开本地音乐" @click="choose(false, 'audio')"><Icon name="music" /><span>打开音乐</span></button>
        <button v-if="media && musicLibrary.length" title="打开我的本地歌单" @click="showPlaylist()"><Icon name="list" /><span>我的歌单</span></button>
        <button v-if="media?.kind === 'audio'" class="music-view-switch" :title="musicPanel === 'playlist' ? '查看同步歌词' : '打开本地歌单'" @click="toggleMusicPanel"><Icon :name="musicPanel === 'playlist' ? 'captions' : 'list'" /><span>{{ musicPanel === 'playlist' ? '歌词' : '歌单' }}</span></button>
        <div v-if="desktop || media" class="tool-divider" />
        <button title="快捷键" @click="help.showModal()"><Icon name="keyboard" /></button>
        <button :title="themeTitle" :aria-label="themeTitle" @click="toggleTheme"><Icon :name="light ? 'moon' : 'sun'" /></button>
        <button title="设置" aria-label="设置" @click="showPreferences"><Icon name="settings" /></button>
        <button v-if="media" :title="panelOpen ? '隐藏歌词或字幕栏' : '显示歌词或字幕栏'" :aria-pressed="panelOpen" @click="panelOpen = !panelOpen"><Icon name="panel" /></button>
        <button v-if="desktop" title="打开隐私库" :disabled="busy" @click="showPrivate()"><Icon name="lock" /></button>
        <button v-if="media" title="关闭媒体" :disabled="busy" @click="clearMedia"><Icon name="close" /></button>
      </div>
    </header>
    <input ref="picker" type="file" hidden :multiple="pickerMultiple" @change="loadFiles([...$event.target.files])" />

    <SoundHome v-if="page" :page="page" :watching="watchingPrivate" :media="media" :playing="activePlayer?.playing"
      @home="navigate('home')" @back="navigate('')" @toggle="activePlayer?.toggle()" :scene="scene" :desktop="desktop" :busy="busy" :tracks="musicLibrary" :videos="videoLibrary"
      :tasks="activeTasks.length" :unread="!!unread" :light="light" :collapsed="playlistCollapsed" :shortcut="shortcut"
      @music="choose(false, 'audio')" @video="choose()" @playlist="showPlaylist" @library="showLibrary" @vault="showPrivate()"
      @track="playMusicTrack" @select="selectVideo" @ai="configure()" @tasks="showTasks" @shortcuts="help.showModal()"
      @settings="showPreferences" @theme="toggleTheme" @collapse="playlistCollapsed=true" @remove="removeMusic">
      <PrivateLibrary v-if="privateView" ref="privateLibrary" :source="privateView.item" :available="canProtect" :notice="notify" :moved="movedPrivate"
        @watching="watchingPrivate=$event" @library="showLibrary" @restored="refreshVideos" @close="privateView = null" />
      <VideoLibrary v-else-if="page === 'videos'" :groups="groupedVideos" :items="catalogVideos" :retention="retention" @retention="setRetention" @folder="batchImport()" :destination="destination" :remove="deleteVideo"
        :active="media?.entry?.id" @refresh="refreshVideos" @protect="showPrivate" @select="selectVideo" @add="choose()" />
      <MusicPlaylist v-else-if="page === 'music'" expanded :cover="musicPlayer?.thumbnail" :tracks="musicLibrary" :current-path="media?.source" :busy="busy"
        @select="playMusicTrack" @import="choose(false, 'audio')" @remove="removeMusic" />
    </SoundHome>
    <main v-if="media?.kind === 'audio'" v-show="!page" class="workspace music-workspace" :data-music-theme="music.theme"
      :class="{ 'low-power': lowPower, 'with-panel': panelOpen, 'lyrics-focus': musicPanel === 'lyrics', 'playlist-collapsed': playlistCollapsed }">
      <MusicPlaylist v-show="panelOpen && !playlistCollapsed" :tracks="musicLibrary" :current-path="media.source" :busy="busy" @close="playlistCollapsed = true; musicPanel = 'lyrics'" @select="playMusicTrack" @import="choose(false, 'audio')" @remove="removeMusic" />
      <MusicPlayer ref="musicPlayer" :next-path="gaplessNext" :browsing="!!page" :key="media.revision" :path="desktop ? media.source : null" :src="media.url"
        :name="media.name" :native="desktop" :fade-ms="media.fadeMs" @transition="transitionMusic" :follow-cover="followCover" :transcript="transcript" :floating="floating && !mini" :mini="mini" @toggle-mini="toggleMini" :lyrics-locked="lyricsLocked"
        v-model:mode="lyricMode" v-model:delay="lyricDelay" v-model:fullscreen="musicScreen"
        @seeking="resetListening" @seeked="syncNowPlaying" @toggle-lyrics="toggleLyrics" @playing="musicPlaying = $event" @time="musicCurrent = $event"
        @duration="musicDuration = $event" @message="notify" @step="controlMusic" @ended="controlMusic('ended')" />
      <MusicLyrics v-show="panelOpen" :transcript="transcript" :mode="lyricMode" :delay="lyricDelay" :progress="progress" :busy="busy" :can-generate="desktop"
        @edit="editLine" @generate="extractLyrics" @retry="generate(true)" @settings="configure" @seek="musicPlayer?.seek($event)" @save="save" @pause="queue.stop(progress, true)" @resume="queue.resume(progress)" @cancel="queue.stop(progress, false)" />
    </main>
    <main v-else-if="media" v-show="!page" class="workspace">
      <Player :browsing="!!page" :queue="desktop ? episodes : null" :continuation="media.continuation" @advance="advanceVideo"
        :start-at="media.startAt" ref="player" :key="media.revision" :entry="media.entry" :initial-preview="media.preview" :position-key="media.positionKey" :src="media.url" :source="desktop ? media.source : null" :transcript="transcript" :generating="mediaPending" :background="conversion"
        @seeked="syncNowPlaying" @convert="enqueueConversion" @tasks="showTasks" @stop-conversion="queue.stop(conversion, false)" @message="notify" @import="choose(true)" @track="changeAudioTrack" @archived="archived" />
      <aside v-show="panelOpen" class="sidebar" aria-label="字幕学习">
        <div class="panel-tools">
          <strong><Icon name="captions" /> 字幕</strong>
          <div class="spacer" />
          <button :disabled="busy" title="导入字幕" @click="choose(true)"><Icon name="import" :size="17" />导入</button>
          <button v-if="desktop" :disabled="busy" :title="transcript ? '重新识别视频语音并生成字幕' : '生成双语字幕'" @click="configure"><Icon name="sparkle" :size="17" />生成</button>
          <button v-if="transcript" :disabled="busy" title="导出 SRT 字幕" @click="save"><Icon name="download" :size="17" />导出</button>
        </div>
        <VideoOutline v-if="transcript?.segments.length && !progress" :rows="transcript.segments" @seek="player?.seek($event)" />
        <label v-if="media.choices?.length" class="caption-choice">
          内封字幕
          <select :value="media.embedded ?? ''" :disabled="busy || !!progress || media.savingCaption" aria-label="选择内封字幕"
            @change="chooseEmbedded(media, Number($event.target.value)).catch(notify)">
            <option v-if="media.otherCaptions || !media.embedded" value="">导入或生成的字幕</option>
            <option v-for="choice in media.choices" :key="choice.id" :value="choice.id">{{ choice.label }}{{ choice.bilingual ? ' · 双语' : '' }}</option>
          </select>
        </label>
        <button v-if="transcript?.hasAlternate && !generated && !progress" class="switch-subtitle" :disabled="busy || !!player?.conversion"
          @click="alignImported">根据已识别的语音自动校时</button>
        <button v-if="transcript?.hasAlternate" class="switch-subtitle" :disabled="busy || !!player?.conversion" @click="restoreTranscript(media, player.selectedAudioTrack, generated)">
          <Icon name="captions" :size="15" />{{ generated ? '查看导入字幕' : '查看已生成的字幕和译文' }}
        </button>
        <section v-if="progress" class="progress" role="status">
          <span>{{ progress.detail }}</span>
          <progress :value="progress.progress" max="100" />
          <template v-if="!['pausing', 'cancelling'].includes(progress.state)">
            <button v-if="progress.state === 'paused'" @click="queue.resume(progress)">继续任务</button>
            <button v-else @click="queue.stop(progress, true)">暂停任务</button>
            <button @click="queue.stop(progress, false)">取消任务</button>
          </template>
        </section>
        <div v-if="!transcript && !progress" class="no-subtitles">
          <Icon name="captions" :size="45" />
          <h2>导入字幕，逐句跟读</h2>
          <p>拖入 SRT、VTT 或字幕全文 JSON 文件，<br />点击任意一句即可跳转复听。</p>
          <button class="primary" :disabled="busy" @click="choose(true)"><Icon name="import" :size="17" />选择字幕文件</button>
          <button v-if="desktop" :disabled="busy" @click="configure"><Icon name="sparkle" :size="17" />本地生成双语字幕</button>
        </div>
        <div v-if="transcript" ref="sidebar" class="learning-host" />
      </aside>
    </main>
    <div v-if="staging" style="position:fixed;bottom:80px;left:20px;background:var(--surface);border-radius:12px;padding:14px;z-index:80" role="status">{{ staging }} <button v-if="stagingId" @click="cancelStaging">取消</button></div>
    <div v-else-if="dragging" class="drop-target">{{ desktop ? '松开以导入，视频可播放后将从原目录移入视频库' : '松开以打开视频、音乐或字幕' }}</div>
    <dialog ref="editDialog" class="transcript-editor" aria-label="编辑文本" @close="editing = null">
      <TranscriptEditor v-if="editing" :data="editing.data" :index="editing.index" :audio="media?.kind === 'audio'" :commit="commitLine" :current-time="editorTime"
        @move="editing = { ...editing, index: $event }" @close="editDialog.close()" />
    </dialog>
    <dialog ref="preferencesDialog" class="settings-center" aria-label="设置" @close="preferencesOpen = false" @cancel="dataWriting && $event.preventDefault()">
      <SettingsCenter :visible="preferencesOpen" :desktop="desktop" :light="light" :busy="busy" :shortcuts="shortcuts"
        :protected-ids="activeTasks.map(t => t.request.taskId)" :active-media="!!media" :writing="dataWriting"
        :working="activeTasks.some(t => t.state !== 'paused')" @writing="dataWriting = $event" @restored="restoredData"
        :destination="destination" :videos="videoLibrary" :tracks="musicLibrary.length"
        v-model:scene="scene" v-model:follow-cover="followCover" v-model:system-controls="systemControls"
        v-model:lyric-mode="lyricMode" v-model:enhance="enhance" v-model:cpu-only="cpuOnly" @toggle-theme="toggleTheme" @refresh="refreshVideos"
        @configure="preferencesDialog.close(); configure($event)" @library="preferencesDialog.close(); showLibrary()"
        @close="preferencesDialog.close()" />
    </dialog>
    <dialog v-if="desktop" ref="taskDialog" class="task-dialog" aria-label="后台任务" @close="taskOpen = false">
      <TaskQueue v-if="taskOpen" :queue="queue" @close="taskDialog.close()" />
    </dialog>
    <div v-if="message" role="status" class="toast">{{ message }}<button title="关闭提示" @click="message = ''"><Icon name="close" :size="17" /></button></div>
    <dialog v-if="desktop" ref="musicActionDialog" class="music-action" aria-labelledby="music-action-title">
      <div class="dialog-title">
        <h2 id="music-action-title">{{ musicAction?.track ? '移出歌单' : '添加音乐' }}</h2>
        <button title="取消" @click="musicActionDialog.close()"><Icon name="close" /></button>
      </div>
      <template v-if="musicAction?.track">
        <p>{{ musicAction.track.name }}</p>
        <button class="primary" @click="musicActionDialog.close('unlist')">仅移出歌单</button>
        <p>保留音乐和全部配套歌词文件。</p>
        <button v-if="!musicAction.track.linked" @click="musicActionDialog.close('delete')">永久删除音乐库文件…</button>
      </template>
      <template v-else-if="musicAction">
        <p>{{ musicAction.count === 1 ? musicAction.name : `已选择 ${musicAction.count} 首歌曲` }}</p>
        <button class="primary" @click="musicActionDialog.close('link')">引用原文件（推荐）</button>
        <p>只记录文件位置。移动或重命名原文件后需重新添加。</p>
        <button @click="musicActionDialog.close('copy')">复制到音乐库</button>
        <p>复制音乐和同名歌词，原文件留在原处。</p>
        <button @click="musicActionDialog.close('move')">移动到音乐库…</button>
        <p>移动音乐和同名歌词，确认后原曲会离开原目录。</p>
      </template>
      <button class="cancel" @click="musicActionDialog.close()">取消</button>
    </dialog>
    <dialog ref="help" aria-label="键盘快捷键">
      <div class="dialog-title"><h2>键盘快捷键</h2><button title="关闭" @click="help.close()"><Icon name="close" /></button></div>
      <div v-for="[key, label] of shortcuts" :key="label" class="shortcut"><span>{{ label }}</span><kbd>{{ key }}</kbd></div>
    </dialog>
    <dialog v-if="desktop" ref="settings" class="setup" :class="{ managing: manager }" aria-label="本地 AI" @cancel="(installing || removing) && $event.preventDefault()">
      <div class="dialog-title"><h2>{{ manager ? '模型管理中心' : '本地 AI' }}</h2><button title="关闭" :disabled="!!installing || removing" @click="settings.close()"><Icon name="close" /></button></div>
      <button v-if="options && !installing" class="manage-models" :disabled="removing" @click="manager = !manager; setupError = ''">
        <Icon :name="manager ? 'back' : 'list'" :size="16" />{{ manager ? '返回本地 AI' : '模型管理中心' }}
      </button>
      <p v-if="setupError" class="setup-error" role="alert">{{ setupError }}</p>
      <template v-if="options">
        <section v-if="installing" class="install-status" role="status">
          <strong>{{ cancelling ? '正在暂停…' : '正在安装本地模型' }}</strong>
          <progress :value="installing.progress" max="100" />
          <span>{{ installing.detail }}</span>
              <p>下载中断后可继续，已校验的文件不会重复下载。</p>
          <button :disabled="cancelling" @click="pauseInstall">暂停安装</button>
        </section>
        <ModelManager v-else-if="manager" :options="options" :removing="removing" v-model:model="model"
          v-model:recognizer="recognizer" v-model:source="downloadSource"
          v-model:cpu-only="cpuOnly" @install="install" @remove="removeModel"
          @mlx="chooseMlxModel" />
        <template v-else>
          <div v-if="options.ready" class="setup-ready"><Icon name="shield" /> 语音识别、翻译与解析已就绪<button @click="install('auto')" title="校验模型文件，损坏时自动重新下载">校验修复</button></div>
          <p v-else-if="!options.engine">此版本未内置推理引擎。请安装完整桌面版，或使用已有的 Whisper 和 Ollama 环境。播放和字幕导入不受影响。</p>
          <section v-else>
            <strong>一次安装，离线使用</strong>
            <p>下载 Whisper Large V3 Turbo 与 Google Gemma 3 12B，约 10.1 GB。32 GB 内存可用；建议预留至少 13 GB 磁盘空间。</p>
            <p>语音识别可自动回退到 CPU。内置翻译和解析在 Mac 上优先尝试 Metal，在 Windows 上使用 CPU。</p>
            <label>下载来源<select v-model="downloadSource">
              <option value="auto">自动 · 优先国内下载镜像，失败后切换官方源</option>
              <option value="china">仅国内下载镜像</option>
              <option value="official">仅 Hugging Face</option>
            </select></label>
            <div class="install-actions">
              <button class="primary" @click="install(downloadSource)"><Icon name="download" :size="17" />{{ setupError ? '继续安装' : '一键安装' }}</button>
              <button @click="install('offline')"><Icon name="folder" :size="17" />离线安装</button>
            </div>
            <details><summary>离线文件夹需要哪些文件？</summary><p>将 model.bin 和 gemma-3-12b-it-Q5_K_M.gguf 放在同一文件夹。安装时将校验两个文件，不会联网。</p></details>
          </section>
          <details v-if="options.performance" class="lyrics-option">
            <summary>性能设置 · {{ performanceTiers[options.performance.tier] }}</summary>
            <p>内存 {{ options.performance.totalGiB }} GiB，当前可用约 {{ options.performance.availableGiB }} GiB。每次任务开始时重新评估，目前推理线程上限为 {{ options.performance.threads }}。</p>
            <label v-if="options.performance.appleSilicon || options.performance.windows" class="vocals-switch"><input type="checkbox" v-model="cpuOnly" />{{ options.performance.appleSilicon ? '识别和分离人声仅用 CPU' : '语音识别仅用 CPU' }}</label>
            <p v-if="options.performance.windows">自动尝试 NVIDIA CUDA。需要 CUDA 12 的 cuBLAS 和 cuDNN 9，运行库不可用或显存不足时使用 CPU。</p>
            <template v-if="options.performance.appleSilicon">
              <p>人声分离会尝试 Core ML。MLX 加速需使用支持 MLX 的引擎，并选择本机的多语言 MLX Whisper 模型。未配置或加载失败时使用 CPU。</p>
              <p v-if="options.mlxModel">已绑定 · {{ options.mlxModel }}</p>
              <div class="install-actions">
                <button @click="chooseMlxModel(true)">选择 MLX 模型目录</button>
                <button v-if="options.mlxModel" @click="chooseMlxModel(false)">取消绑定 MLX</button>
              </div>
            </template>
          </details>
          <template v-if="options.models.length || options.installed">
            <label v-if="options.models.length">翻译与解析模型<select v-model="model"><option v-for="name in options.models" :key="name" :value="name">{{ name === localModel ? '内置 · Google Gemma 3 12B Q5' : `Ollama · ${name}` }}</option></select></label>
            <p v-else>可以提取原文。外语翻译和句子解析还需要本地翻译模型。</p>
            <template v-if="media && options.installed">
              <template v-if="media.kind === 'audio'">
                <label>歌词语言<select v-model="lyricsLanguage">
                  <option value="auto">自动识别</option>
                  <option value="mixed">混合语言（分段识别）</option>
                  <option v-for="(name, code) in lyricsLanguages" :key="code" :value="code">{{ name }}</option>
                </select></label>
                <section v-if="options.engine" class="lyrics-option">
                  <label v-if="options.vocalsReady" class="vocals-switch"><input type="checkbox" v-model="separateVocals" />识别前分离人声</label>
                  <strong v-else>人声分离 · 可选</strong>
                  <p>只处理送给语音模型的音频，播放保留原曲。分离需要额外时间。</p>
                  <details :open="!options.vocalsReady">
                    <summary>{{ options.vocalsReady ? '校验或重新安装' : '安装分离模型 · 约 67 MB' }}</summary>
                    <p>UVR-MDX-NET-Voc_FT.onnx，可从 GitHub 下载或选择包含该文件的文件夹。</p>
                    <div class="install-actions">
                      <button @click="install('vocals')"><Icon name="download" :size="16" />下载并启用</button>
                      <button @click="install('vocals-offline')"><Icon name="folder" :size="16" />离线导入</button>
                    </div>
                  </details>
                </section>
                <p v-if="lyricsLanguage === 'mixed'">按停顿分段判断语言，使用多语言模型。</p>
                <p v-else>自动判断有误时可手动指定本首歌的语言。</p>
              </template>
              <template v-else>
                <label>视频原声<select v-model="language">
                  <option value="auto">自动识别</option>
                  <option value="mixed">混合语言（分段识别）</option>
                  <option v-for="(name, code) in lyricsLanguages" :key="code" :value="code">{{ name }}</option>
                </select></label>
                <p>识别中取消会恢复原有字幕。识别完成后按音轨保存，重新打开时自动恢复。</p>
              </template>
              <p>识别时逐句显示原文。中文无需翻译，其他语言在识别完成后逐句补上中文。</p>
              <button class="primary" @click="generate()">{{ media.kind === 'audio' ? '提取歌词' : '开始生成' }}</button>
            </template>
            <p v-else-if="!options.installed">当前可使用 Ollama 解析已导入的字幕。生成还需要本地语音模型。</p>
            <button v-else class="primary" @click="settings.close()">完成</button>
          </template>
          <details class="lyrics-option">
            <summary>本机识别缓存</summary>
            <p>视频库中的字幕、译文和进度独立保存，清理缓存不会影响它们。</p>
            <button :disabled="busy" @click="clearTranscriptCache">清除歌词和旧版识别缓存</button>
          </details>
        </template>
      </template>
      <p v-else-if="!setupError">正在检查本地模型…</p>
    </dialog>
  </div>
</template>
