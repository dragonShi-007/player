<script setup>
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { workspaceJson } from '../utils/workspace-files.js'
import { parseVideoSource, setSubtitleMode, VIDEO_ACTIVE_STATES, VIDEO_SUBTITLE_MODES, videoFileUrl, videoPlaybackUrl } from '../utils/video-source.js'
import { VideoLearningView } from '../utils/video-learning-view.js'
import VideoMediaControls from './VideoMediaControls.vue'

const props = defineProps({ insertable: Boolean, initialSource: { type: String, default: '' } })
const emit = defineEmits(['close', 'pick'])
const dialog = ref(null)
const player = ref(null)
const learningHost = ref(null)
let learningView
const checks = ref([])
const models = ref([])
const model = ref('')
const language = ref('auto')
const selectedFile = ref(null)
const localPreview = ref('')
const job = ref(null)
const jobs = ref([])
const subtitleMode = ref('off')
const embedSubtitles = ref(false)
const uploadPercent = ref(0)
const uploading = ref(false)
const checking = ref(false)
const error = ref('')
const playbackError = ref('')
const controller = new AbortController()
let timer, uploadRequest
let initialId = ''
try {
  if (props.initialSource) {
    const source = parseVideoSource(props.initialSource)
    initialId = source.id
    subtitleMode.value = source.subtitles
  }
} catch {}
const settings = ref({ python: '', whisper: '', ollama: 'http://127.0.0.1:11434', ffmpeg: 'ffmpeg', ffprobe: 'ffprobe', device: 'cpu' })
const savingSettings = ref(false)
const prefix = 'video-subtitles'
const modes = VIDEO_SUBTITLE_MODES
const activeStates = VIDEO_ACTIVE_STATES
const busy = computed(() => uploading.value || activeStates.has(job.value?.state) || jobs.value.some(item => activeStates.has(item.state)))
const ready = computed(() => checks.value.length > 0 && checks.value.every(item => item.ok) && models.value.includes(model.value))
const complete = computed(() => job.value?.state === 'complete')
const playable = computed(() => Boolean(job.value?.playable || complete.value))
const fileUrl = (name, download = false) => videoFileUrl(job.value.id, name, download)
const videoUrl = computed(() => playable.value ? videoPlaybackUrl(job.value.id, job.value) : localPreview.value)
const api = (suffix, options = {}) => workspaceJson(`${prefix}/${suffix}`, { ...options, signal: controller.signal })

async function refreshDependencies() {
  checking.value = true
  error.value = ''
  try {
    const data = await api('dependencies', { timeout: 20000 })
    checks.value = data.checks
    models.value = data.models
    if (data.config) settings.value = data.config
    if (!models.value.includes(model.value)) model.value = models.value.includes(data.config?.translationModel) ? data.config.translationModel : models.value[0] || ''
  } catch (failure) {
    if (!controller.signal.aborted) error.value = failure.message
  } finally { checking.value = false }
}

async function refreshJobs() {
  const data = await api('jobs')
  jobs.value = data.jobs
  if (initialId) { job.value = await api(`jobs/${initialId}`); initialId = '' }
  else if (job.value) job.value = jobs.value.find(item => item.id === job.value.id) || await api(`jobs/${job.value.id}`)
  else if (!selectedFile.value && !props.insertable) job.value = jobs.value[0] || null
  if (job.value && !jobs.value.some(item => item.id === job.value.id)) jobs.value.push(job.value)
}

async function saveSettings() {
  error.value = ''; savingSettings.value = true
  try {
    settings.value = await api('config', { body: settings.value })
    await refreshDependencies()
  } catch (failure) { if (!controller.signal.aborted) error.value = failure.message }
  finally { savingSettings.value = false }
}

function insert() {
  if (!playable.value) return
  emit('pick', JSON.stringify({ id: job.value.id, title: job.value.name, subtitles: subtitleMode.value }, null, 2))
}

async function poll() {
  try { await refreshJobs() } catch (failure) {
    if (!controller.signal.aborted) error.value = failure.message
  } finally {
    if (!controller.signal.aborted) timer = setTimeout(poll, 2000)
  }
}

function chooseFile(event) {
  const file = event.target.files?.[0]
  event.target.value = ''
  if (!file) return
  error.value = ''
  playbackError.value = ''
  if (!/\.(mp4|mov|m4v|webm|mkv)$/i.test(file.name)) {
    error.value = '请选择 MP4、MOV、M4V、WebM 或 MKV 视频'
    return
  }
  if (!file.size) {
    error.value = '视频文件为空，请重新选择'
    return
  }
  if (localPreview.value) URL.revokeObjectURL(localPreview.value)
  selectedFile.value = file
  localPreview.value = URL.createObjectURL(file)
  job.value = null
}

async function generate(mode = 'subtitles') {
  if (busy.value || (mode === 'subtitles' && !ready.value)) return
  if (!selectedFile.value) {
    if (!playable.value || mode !== 'subtitles') return
    error.value = ''
    try {
      job.value = await api(`jobs/${job.value.id}/start`, { body: { language: language.value, model: model.value, subtitleDisplay: subtitleMode.value, embedSubtitles: embedSubtitles.value } })
      window.dispatchEvent(new CustomEvent('local-video-updated', { detail: job.value.id }))
      await refreshJobs()
    }
    catch (failure) { if (!controller.signal.aborted) error.value = failure.message }
    return
  }
  error.value = ''
  playbackError.value = ''
  uploading.value = true
  uploadPercent.value = 0
  try {
    const file = selectedFile.value
    const result = await new Promise((resolve, reject) => {
      const request = new XMLHttpRequest()
      uploadRequest = request
      const params = new URLSearchParams({ name: file.name, language: language.value, model: model.value, mode, subtitleDisplay: subtitleMode.value, embedSubtitles: String(embedSubtitles.value) })
      request.open('POST', `/__learn-site/${prefix}/jobs?${params}`)
      request.setRequestHeader('Content-Type', 'application/octet-stream')
      request.responseType = 'json'
      request.timeout = 0
      request.upload.onprogress = event => {
        if (event.lengthComputable) uploadPercent.value = Math.round(100 * event.loaded / event.total)
      }
      request.onload = () => request.status >= 200 && request.status < 300 && request.response?.id
        ? resolve(request.response) : reject(new Error(request.response?.error || '视频导入失败，请确认本地服务正在运行'))
      request.onerror = () => reject(new Error('连接本地服务失败'))
      request.onabort = () => reject(new Error('已取消视频导入'))
      request.send(file)
    })
    job.value = result
    selectedFile.value = null
    if (localPreview.value) URL.revokeObjectURL(localPreview.value)
    localPreview.value = ''
    await refreshJobs()
  } catch (failure) {
    if (!controller.signal.aborted) error.value = failure.message
  } finally {
    uploading.value = false
    uploadRequest = null
  }
}

async function cancel() {
  if (uploading.value) return uploadRequest?.abort()
  const current = activeStates.has(job.value?.state) ? job.value : jobs.value.find(item => activeStates.has(item.state))
  if (!current) return
  try { await api(`jobs/${current.id}/cancel`, { body: {} }); await refreshJobs() } catch (failure) {
    if (!controller.signal.aborted) error.value = failure.message
  }
}

function applySubtitleMode() {
  if (player.value) setSubtitleMode(player.value, subtitleMode.value)
}

async function saveSubtitleDisplay() {
  applySubtitleMode()
  if (!job.value?.id) return
  try {
    const updated = await api(`jobs/${job.value.id}/display`, { body: { subtitleDisplay: subtitleMode.value } })
    job.value = updated
    window.dispatchEvent(new CustomEvent('local-video-updated', { detail: updated.id }))
  } catch (failure) { if (!controller.signal.aborted) error.value = failure.message }
}

function mediaUpdated(updated) {
  job.value = updated
  if (!jobs.value.some(item => item.id === updated.id)) jobs.value.push(updated)
}

async function prepareImported(force = false) {
  if (!job.value || busy.value) return
  error.value = ''
  try {
    job.value = await api(`jobs/${job.value.id}/prepare`, { body: { force } })
    window.dispatchEvent(new CustomEvent('local-video-updated', { detail: job.value.id }))
    await refreshJobs()
  } catch (failure) { if (!controller.signal.aborted) error.value = failure.message }
}

function syncSubtitleMode() {
  const showing = Array.from(player.value?.textTracks || []).find(track => track.mode === 'showing')
  subtitleMode.value = modes.find(mode => mode.label === showing?.label)?.key || 'off'
}

function openJob(event) {
  const saved = jobs.value.find(item => item.id === event.target.value)
  if (!saved) return
  job.value = saved
  if (localPreview.value) URL.revokeObjectURL(localPreview.value)
  localPreview.value = ''
  selectedFile.value = null
  playbackError.value = ''
  subtitleMode.value = saved.subtitleDisplay || 'off'
  embedSubtitles.value = saved.embedSubtitles ?? false
}

watch(() => job.value?.id, () => {
  if (!job.value) return
  subtitleMode.value = job.value.subtitleDisplay || subtitleMode.value
  embedSubtitles.value = job.value.embedSubtitles ?? false
})
watch(subtitleMode, applySubtitleMode)
watch(player, (next, previous) => {
  previous?.textTracks.removeEventListener('change', syncSubtitleMode)
  next?.textTracks.addEventListener('change', syncSubtitleMode)
})
watch([videoUrl, complete], () => { playbackError.value = ''; void nextTick(applySubtitleMode) })
watch([player, learningHost, () => job.value?.id], ([video, host, id]) => {
  learningView?.destroy(); learningView = null
  if (host && id) {
    learningView = new VideoLearningView({ video: video || host.ownerDocument.createElement('video'), id, job: job.value })
    host.replaceChildren(learningView.dom)
  }
}, { flush: 'post' })
watch(job, value => { if (value && learningView?.id === value.id) learningView.updateJob(value) }, { flush: 'post' })
onMounted(() => {
  dialog.value.showModal()
  void refreshDependencies()
  void poll()
})
onBeforeUnmount(() => {
  learningView?.destroy()
  player.value?.textTracks.removeEventListener('change', syncSubtitleMode)
  controller.abort()
  clearTimeout(timer)
  uploadRequest?.abort()
  if (localPreview.value) URL.revokeObjectURL(localPreview.value)
})
</script>

<template>
  <dialog ref="dialog" class="workspace-dialog video-subtitles" aria-label="本地视频字幕" @cancel.prevent="emit('close')">
    <header><h2>本地视频字幕</h2><button type="button" @click="emit('close')">关闭</button></header>
    <p class="intro">导入视频后可管理音轨、提取已有字幕，或识别语音生成中英文全文。全部在本机处理。</p>
    <details :open="!ready" class="setup">
      <summary>本地模型{{ checking ? '检测中…' : ready ? '已就绪' : '待配置' }}</summary>
      <ul class="dependency-list">
        <li v-for="item in checks" :key="item.label"><strong :class="{ missing: !item.ok }">{{ item.ok ? '✓' : '待配置' }} {{ item.label }}</strong><span v-if="!item.ok"> — {{ item.detail }}</span></li>
      </ul>
      <div class="settings-fields">
        <label>Python 命令或绝对路径<input v-model="settings.python" :disabled="busy" placeholder="python3"></label>
        <label>语音模型绝对路径<input v-model="settings.whisper" :disabled="busy" placeholder="/本地目录/faster-whisper-small"></label>
        <label>FFmpeg<input v-model="settings.ffmpeg" :disabled="busy" placeholder="ffmpeg"></label>
        <label>ffprobe<input v-model="settings.ffprobe" :disabled="busy" placeholder="ffprobe"></label>
        <label>本机 Ollama 地址<input v-model="settings.ollama" :disabled="busy" placeholder="http://127.0.0.1:11434"></label>
        <label>识别设备<select v-model="settings.device" :disabled="busy"><option value="cpu">CPU（Apple Silicon 选此项）</option><option value="cuda">CUDA</option></select></label>
      </div>
      <p v-if="!ready">Mac 首次运行 <code>npm run setup:subtitles</code>，或双击项目中的 <code>install-subtitles.command</code>，自动安装软件并下载 Whisper medium 和 Google Gemma 3 12B 量化模型。已有环境可运行 <code>npm run switch:subtitles:gemma</code> 切换翻译与解析模型。安装后重新检测；重启电脑后可运行 <code>npm run start:subtitles</code> 恢复本地服务。</p>
      <button type="button" :disabled="busy || savingSettings" @click="saveSettings">保存配置并检测</button>
      <button type="button" :disabled="checking" @click="refreshDependencies">重新检测</button>
    </details>
    <form class="video-form" @submit.prevent="generate()">
      <label class="file-field">选择视频（支持大文件）<input type="file" accept=".mp4,.mov,.m4v,.webm,.mkv" :disabled="busy" @change="chooseFile"></label>
      <label>视频原语言<select v-model="language" :disabled="busy"><option value="auto">自动识别</option><option value="zh">中文</option><option value="en">English</option></select></label>
      <label>本地翻译模型<select v-model="model" :disabled="busy || !models.length"><option v-if="!models.length" value="">尚未检测到本地模型</option><option v-for="name in models" :key="name" :value="name">{{ name }}</option></select></label>
      <label>字幕显示<select v-model="subtitleMode" :disabled="busy" @change="saveSubtitleDisplay"><option value="off">仅下方双语全文，不叠加字幕</option><option v-for="mode in modes" :key="mode.key" :value="mode.key">画面内 {{ mode.label }} + 下方全文</option></select></label>
      <label class="export-option"><input v-model="embedSubtitles" type="checkbox" :disabled="busy">生成时另外导出带可切换字幕轨道的视频</label>
      <div class="workspace-actions">
        <button type="button" :disabled="!selectedFile || busy" @click="generate('preview')">仅导入，管理音轨 / 提取字幕</button>
        <button v-if="job && !selectedFile && !playable && !busy" type="button" @click="prepareImported()">继续导入已上传视频（无需重传）</button>
        <button v-if="job && !selectedFile && (playable || !busy)" type="button" :disabled="busy" @click="prepareImported(true)">播放不兼容时转换</button>
        <button class="generate" type="submit" :disabled="(!selectedFile && !playable) || !ready || busy">{{ complete && !selectedFile ? '重新生成字幕与词级时间' : '生成中英文字幕' }}</button>
        <button v-if="insertable" type="button" :disabled="!playable || uploading" @click="insert">插入到文档</button>
        <button v-if="busy" type="button" @click="cancel">取消处理</button>
      </div>
    </form>
    <p>视频大小不设固定上限，导入时直接写入本地磁盘；请为原视频和处理副本预留空间。视频时长最多 8 小时。</p>
    <div v-if="uploading || job" class="job-status" role="status">
      <strong>{{ uploading ? `正在导入视频 ${uploadPercent}%` : job.name }}</strong>
      <p v-if="!uploading">{{ activeStates.has(job?.state) ? `${job.progress}% · ` : '' }}{{ job.detail }}</p>
      <progress v-if="uploading || activeStates.has(job?.state)" :value="uploading ? uploadPercent : job.progress" max="100" aria-label="视频字幕处理进度" />
    </div>
    <p v-if="error" role="alert" class="error">{{ error }}</p>
    <VideoMediaControls v-if="playable && !selectedFile" :job="job" :busy="busy" :model="model" :subtitle-mode="subtitleMode" :embed-subtitles="embedSubtitles" @updated="mediaUpdated" />
    <div v-if="videoUrl" class="video-preview">
      <label v-if="complete" class="subtitle-switch">字幕
        <select v-model="subtitleMode" @change="saveSubtitleDisplay"><option v-for="mode in modes" :key="mode.key" :value="mode.key">{{ mode.label }}</option><option value="off">仅下方显示</option></select>
      </label>
      <video :key="videoUrl" ref="player" controls playsinline preload="metadata" :src="videoUrl" @loadedmetadata="applySubtitleMode" @error="playbackError = complete ? '视频无法播放，请尝试下载后用本地播放器打开' : '此格式可能无法直接预览，生成后会转换为可播放的 MP4'">
        <template v-if="complete">
          <track v-for="mode in modes" :key="mode.key" kind="subtitles" :label="mode.label" :srclang="mode.language" :src="fileUrl(`${mode.key}.vtt`)" :default="mode.key === subtitleMode" @load="applySubtitleMode" @error="error = '字幕轨道加载失败，请重新打开该任务'">
        </template>
      </video>
      <p v-if="playbackError" role="alert">{{ playbackError }}</p>
      <div v-if="playable" class="downloads">
        <a v-if="job.editedAvailable" :href="fileUrl('edited.mp4', true)">下载音轨处理副本（无新增字幕）</a>
        <a :href="fileUrl(job.playback ? 'playback' : 'preview.mp4', true)">{{ job.playback?.file === 'source' ? '下载原视频' : '下载播放副本（无新增字幕）' }}</a>
        <a v-if="complete && job.embedSubtitles !== false" :href="fileUrl('subtitled.mp4', true)">下载视频（可开关字幕）</a>
        <template v-if="complete"><a v-for="mode in modes" :key="mode.key" :href="fileUrl(`${mode.key}.srt`, true)">{{ mode.label }} SRT</a></template>
      </div>
      <p class="hint">「仅下方显示」只关闭新增字幕；画面原有的硬字幕仍会保留。音轨处理副本保留勾选的音轨，站内播放和识别使用选定的一条。</p>
    </div>
    <div v-if="job && !selectedFile" ref="learningHost" />
    <label v-if="jobs.length" class="history">最近的视频
      <select :value="job?.id || ''" :disabled="uploading" @change="openJob"><option v-if="!job" value="">选择已导入的视频</option><option v-for="item in jobs" :key="item.id" :value="item.id">{{ item.name }} · {{ item.state === 'complete' ? '已完成' : item.state === 'error' ? '处理失败' : item.detail }}</option></select>
    </label>
    <p class="hint">视频保存在本机 videos/ 目录。开始处理后可关闭此窗口，稍后再打开查看；关闭开发服务会中断任务。</p>
  </dialog>
</template>

<style scoped>
.video-subtitles { width: min(980px, 96vw); }
h2 { margin: 0; }
.intro, .hint, .setup { color: var(--text-dim); font-size: 13px; line-height: 1.7; }
.setup { padding: 12px; margin-bottom: 18px; border: 1px solid var(--border); border-radius: var(--radius-sm); }
.setup summary { cursor: pointer; color: var(--text); }
.dependency-list { padding-left: 20px; }
.missing, .error { color: var(--danger); }
.video-form { display: grid; grid-template-columns: 1fr 1fr; gap: 14px; }
.settings-fields { display:grid; grid-template-columns:1fr 1fr; gap:10px; margin:12px 0; }
.settings-fields input { width:100%; padding:7px; border:1px solid var(--border-strong); border-radius:var(--radius-sm); background:var(--surface); }
label { display: grid; gap: 6px; min-width: 0; font-size: 13px; }
.file-field, .video-form .workspace-actions { grid-column: 1 / -1; }
select, input { max-width: 100%; color: var(--text); font: inherit; }
select { width: 100%; padding: 7px; border: 1px solid var(--border-strong); border-radius: var(--radius-sm); background: var(--surface); }
.generate { color: var(--accent); }
.export-option { display: flex; align-items: center; gap: 8px; }
.job-status { margin-block: 18px; overflow-wrap: anywhere; font-size: 13px; }
.job-status p { margin: 6px 0; white-space: pre-wrap; }
progress { display: block; width: 100%; height: 10px; accent-color: var(--accent); }
video { display: block; width: 100%; max-height: 62vh; background: #000; border-radius: var(--radius); }
video::cue { color: #fff; background: rgb(0 0 0 / 75%); font-size: 20px; }
.subtitle-switch { display: flex; align-items: center; justify-content: flex-end; gap: 10px; margin-bottom: 10px; }
.subtitle-switch select { width: 160px; }
.downloads { display: flex; flex-wrap: wrap; gap: 10px 18px; margin-top: 14px; font-size: 13px; }
.downloads a { color: var(--accent); }
.history { margin-top: 20px; }
@media (max-width: 520px) { .video-form, .settings-fields { grid-template-columns: 1fr; } video::cue { font-size: 15px; } }
</style>
