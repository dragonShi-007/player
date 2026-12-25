<script setup>
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, watch } from 'vue'
import { convertFileSrc, invoke, isTauri } from '@tauri-apps/api/core'
import { getCurrentWebview } from '@tauri-apps/api/webview'
import { listen } from '@tauri-apps/api/event'
import { open } from '@tauri-apps/plugin-dialog'
import { VideoLearningView } from './learning/video-learning-view.js'
import { normalizeTranscript } from './learning/video-transcript.js'
import { exportSrt, parseSubtitleFile, subtitleLimit } from './learning/subtitle-file.js'
import Icon from './Icon.vue'
import Player from './Player.vue'

const desktop = isTauri()
const shortcut = /Mac/.test(navigator.platform) ? '⌘ O' : 'Ctrl O'
const shortcuts = [[shortcut, '打开视频'], ['空格', '播放或暂停'], ['←  →', '后退或前进 5 秒'], ['↑  ↓', '调整音量'], ['M', '静音或恢复'], ['F', '切换全屏']]
const videoTypes = ['mp4', 'mov', 'm4v', 'webm'], subtitleTypes = ['srt', 'vtt', 'json']
const light = ref(document.documentElement.dataset.theme === 'light')
const player = ref(null), sidebar = ref(null), picker = ref(null), help = ref(null), settings = ref(null)
const media = shallowRef(null), transcript = shallowRef(null), generated = ref(false), panelOpen = ref(true)
const dragging = ref(false), message = ref(''), importing = ref(false)
const progress = shallowRef(null), model = ref(''), language = ref('auto'), options = ref(null), setupError = ref('')
const installing = shallowRef(null), downloadSource = ref('auto'), cancelling = ref(false)
const busy = computed(() => importing.value || !!progress.value || !!installing.value)
const localModel = 'local:gemma-3-12b'
const themeTitle = computed(() => light.value ? '切换到深色模式' : '切换到浅色模式')
let timer, dragDepth = 0, revision = 0
const cleanup = []

function notify(error) {
  message.value = error?.message || String(error)
  clearTimeout(timer)
  timer = setTimeout(() => { message.value = '' }, 5500)
}
function toggleTheme() {
  light.value = !light.value
  const theme = light.value ? 'light' : 'dark'
  document.documentElement.dataset.theme = theme
  try { localStorage.setItem('theme', theme) } catch {}
}
function fileName(file) { return typeof file === 'string' ? file.split(/[\\/]/).pop() : file.name }
function extension(file) { return fileName(file).split('.').pop().toLowerCase() }
async function choose(subtitles = false) {
  if (busy.value) return
  const extensions = subtitles ? subtitleTypes : videoTypes
  if (!desktop) {
    picker.value.accept = extensions.map(ext => `.${ext}`).join(',')
    picker.value.value = ''
    picker.value.click()
    return
  }
  try {
    const path = await open({ filters: [{ name: subtitles ? '字幕' : '视频', extensions }] })
    if (path) await loadFiles([path])
  } catch (error) { notify(error) }
}
function clearMedia() {
  if (media.value && !desktop) URL.revokeObjectURL(media.value.url)
  media.value = transcript.value = null
  generated.value = false
  message.value = ''
}
async function loadFiles(files) {
  if (busy.value || !files.length) return
  const videos = files.filter(file => videoTypes.includes(extension(file)))
  const subtitles = files.filter(file => subtitleTypes.includes(extension(file)))
  if (videos.length + subtitles.length !== files.length || videos.length > 1 || subtitles.length > 1) {
    return notify('一次可打开一个视频和一份字幕，支持 MP4、MOV、M4V、WebM 和 SRT、VTT、JSON。')
  }
  const [source] = videos, [subtitle] = subtitles
  if (!source && !media.value) return notify('请先打开视频，或将视频和字幕一起拖入。')
  importing.value = true
  try {
    if (source) {
      clearMedia()
      media.value = { revision: ++revision, name: fileName(source), source, url: desktop ? convertFileSrc(source) : URL.createObjectURL(source) }
    }
    panelOpen.value = true
    if (subtitle) {
      if (subtitle.size > subtitleLimit) throw new Error('字幕文件不能超过 16 MB')
      const text = desktop ? await invoke('read_subtitle', { path: subtitle }) : await subtitle.text()
      if (text.includes('\uFFFD') || text.includes('\0')) throw new Error('无法识别字幕编码，请转换为 UTF-8 后再导入。')
      transcript.value = parseSubtitleFile(text)
      generated.value = false
    }
  } catch (error) { notify(error) } finally { importing.value = false }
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
  if (!info.models.includes(model.value)) model.value = info.models.includes(info.preferred) ? info.preferred : info.models[0] || ''
  return info
}
async function install(source) {
  if (busy.value) return
  setupError.value = ''
  cancelling.value = false
  installing.value = { progress: 0, detail: source === 'offline' ? '请选择离线文件夹…' : '正在准备安装…' }
  try {
    if (await invoke('install_models', { source })) {
      model.value = localModel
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
async function configure() {
  setupError.value = ''
  options.value = null
  settings.value.showModal()
  try { options.value = await refreshModels() } catch (error) { setupError.value = error.message || String(error) }
}
async function generate(retry = false, segmentId) {
  if (busy.value) return
  settings.value.close()
  progress.value = { progress: 0, detail: '正在启动本地字幕任务…' }
  try {
    const data = await invoke('generate_subtitles', { request: {
      path: media.value.source, model: model.value, language: language.value, retry, segmentId
    } })
    transcript.value = normalizeTranscript(data)
    generated.value = true
    panelOpen.value = true
  } catch (error) { notify(error) } finally { progress.value = null }
}
async function analyze(index, language) {
  const data = transcript.value
  if (!model.value) await refreshModels()
  if (!model.value) throw new Error('请先点击顶部「本地 AI」安装模型，或启动已有的 Ollama 服务。')
  const start = Math.max(0, index - 2)
  const segments = data.segments.slice(start, index + 3).map(({ text, en, zh }) => ({ text, en, zh }))
  return invoke('analyze_sentence', { transcript: { language: data.language, segments }, index: index - start, model: model.value, language })
}
watch([transcript, sidebar, player], ([data, container, instance], previous, onCleanup) => {
  if (!data || !container || !instance?.video) return
  const view = new VideoLearningView({ video: instance.video, service: {
    transcript: () => data,
    analyze: desktop ? analyze : null,
    retry: generated.value ? segmentId => generate(true, segmentId) : null
  } })
  container.append(view.dom)
  onCleanup(() => view.destroy())
}, { flush: 'post' })

function keydown(event) {
  if ((event.ctrlKey || event.metaKey) && event.code === 'KeyO') {
    event.preventDefault()
    if (!document.querySelector('dialog[open]')) void choose()
  }
}
function drop(files) {
  dragDepth = 0
  dragging.value = false
  if (!document.querySelector('dialog[open]')) void loadFiles([...files])
}
onMounted(async () => {
  window.addEventListener('keydown', keydown)
  if (!desktop) return
  try {
    cleanup.push(await listen('install-progress', event => { if (installing.value) installing.value = event.payload }))
    cleanup.push(await getCurrentWebview().onDragDropEvent(({ payload }) => {
      if (payload.type === 'drop') drop(payload.paths)
      else dragging.value = payload.type !== 'leave'
    }))
    cleanup.push(await listen('subtitle-progress', event => { if (progress.value) progress.value = event.payload }))
  } catch (error) { notify(error) }
})
onBeforeUnmount(() => {
  window.removeEventListener('keydown', keydown)
  for (const stop of cleanup) stop()
  clearTimeout(timer)
  clearMedia()
})
</script>

<template>
  <div class="shell" @dragover.prevent @dragenter.prevent="dragDepth++; dragging = true" @dragleave.prevent="dragging = --dragDepth > 0" @drop.prevent="drop($event.dataTransfer.files)">
    <header class="topbar">
      <div class="brand">
        <svg viewBox="0 0 36 36" width="34" height="34" aria-hidden="true">
          <rect width="36" height="36" rx="11" fill="#afa0ff"/>
          <path d="M10 10Q10 8 12 9L25 17Q27 18 25 19L12 27Q10 28 10 26Z" fill="#231f3e"/>
          <path d="m21 10 9 6q2 2 0 4l-9 6" stroke="white" stroke-width="2.5" fill="none" stroke-linecap="round"/>
        </svg>
        <strong>双语视频播放器</strong>
      </div>
      <div v-if="media" class="filename" :title="media.name">{{ media.name }}</div>
      <div class="actions">
        <button v-if="desktop" :disabled="busy" title="本地 AI 安装与设置" @click="configure"><Icon name="sparkle" /><span>本地 AI</span></button>
        <button v-if="media" :disabled="busy" title="打开其他视频" @click="choose()"><Icon name="folder" /><span>打开视频</span></button>
        <button title="快捷键" @click="help.showModal()"><Icon name="keyboard" /><span>快捷键</span></button>
        <button :title="themeTitle" :aria-label="themeTitle" @click="toggleTheme"><Icon :name="light ? 'moon' : 'sun'" /></button>
        <button v-if="media" title="显示或隐藏字幕栏" :aria-pressed="panelOpen" @click="panelOpen = !panelOpen"><Icon name="panel" /></button>
        <button v-if="media" title="关闭视频" :disabled="busy" @click="clearMedia"><Icon name="close" /></button>
      </div>
    </header>
    <input ref="picker" type="file" hidden @change="loadFiles([...$event.target.files])" />

    <main v-if="!media" class="welcome">
      <div class="welcome-inner">
        <section class="landscape">
          <div class="intro">
            <h1>拖放视频到这里</h1>
            <p>也可以将视频和字幕一起拖入，开始双语学习。</p>
            <button class="primary open-video" @click="choose()"><Icon name="folder" :size="22" />打开视频 <kbd>{{ shortcut }}</kbd></button>
          </div>
        </section>
        <footer class="formats">
          <span><Icon name="film" :size="17" /> MP4、MOV、M4V、WebM</span>
          <span><Icon name="captions" :size="17" /> SRT、VTT、JSON</span>
          <span><Icon name="shield" :size="17" /> 仅在本机处理</span>
        </footer>
      </div>
    </main>
    <main v-else class="workspace" :class="{ 'with-panel': panelOpen }">
      <Player ref="player" :key="media.revision" :src="media.url" :transcript="transcript" @message="notify" @import="choose(true)" />
      <aside v-show="panelOpen" class="sidebar" aria-label="字幕学习">
        <div class="panel-tools">
          <strong><Icon name="captions" /> 字幕</strong>
          <div class="spacer" />
          <button :disabled="busy" title="导入字幕" @click="choose(true)"><Icon name="import" :size="17" />导入</button>
          <button v-if="desktop" :disabled="busy" title="生成双语字幕" @click="configure"><Icon name="sparkle" :size="17" />生成</button>
          <button v-if="transcript" :disabled="busy" title="导出 SRT 字幕" @click="save"><Icon name="download" :size="17" />导出</button>
        </div>
        <section v-if="progress" class="progress" role="status">
          <span>{{ progress.detail }}</span>
          <progress :value="progress.progress" max="100" />
          <button @click="invoke('cancel_generation').catch(notify)">取消任务</button>
        </section>
        <div v-if="!transcript && !progress" class="no-subtitles">
          <Icon name="captions" :size="45" />
          <h2>导入字幕，逐句跟读</h2>
          <p>拖入 SRT、VTT 或字幕全文 JSON 文件，<br />点击任意一句即可跳转复听。</p>
          <button class="primary" :disabled="busy" @click="choose(true)"><Icon name="import" :size="17" />选择字幕文件</button>
          <button v-if="desktop" :disabled="busy" @click="configure"><Icon name="sparkle" :size="17" />本地生成双语字幕</button>
        </div>
        <div v-if="transcript" ref="sidebar" class="learning-host" :inert="!!progress" />
      </aside>
    </main>
    <div v-if="dragging" class="drop-target">松开以打开视频或字幕</div>
    <div v-if="message" role="status" class="toast">{{ message }}<button title="关闭提示" @click="message = ''"><Icon name="close" :size="17" /></button></div>
    <dialog ref="help" aria-label="键盘快捷键">
      <div class="dialog-title"><h2>键盘快捷键</h2><button title="关闭" @click="help.close()"><Icon name="close" /></button></div>
      <div v-for="[key, label] of shortcuts" :key="label" class="shortcut"><span>{{ label }}</span><kbd>{{ key }}</kbd></div>
    </dialog>
    <dialog v-if="desktop" ref="settings" class="setup" aria-label="本地 AI" @cancel="installing && $event.preventDefault()">
      <div class="dialog-title"><h2>本地 AI</h2><button title="关闭" :disabled="!!installing" @click="settings.close()"><Icon name="close" /></button></div>
      <p v-if="setupError" class="setup-error" role="alert">{{ setupError }}</p>
      <template v-if="options">
        <section v-if="installing" class="install-status" role="status">
          <strong>{{ cancelling ? '正在暂停…' : '正在安装本地模型' }}</strong>
          <progress :value="installing.progress" max="100" />
          <span>{{ installing.detail }}</span>
          <p>下载中断后可继续，已校验的文件不会重复下载。</p>
          <button :disabled="cancelling" @click="pauseInstall">暂停安装</button>
        </section>
        <template v-else>
          <div v-if="options.ready" class="setup-ready"><Icon name="shield" /> 语音识别、翻译与解析已就绪<button @click="install('auto')" title="校验模型文件，损坏时自动重新下载">校验修复</button></div>
          <p v-else-if="!options.engine">此版本未内置推理引擎。请安装完整桌面版，或使用已有的 Whisper 和 Ollama 环境。播放和字幕导入不受影响。</p>
          <section v-else>
            <strong>一次安装，离线使用</strong>
            <p>下载 Whisper Large V3 Turbo 与 Google Gemma 3 12B，约 10.1 GB。32 GB 内存可用；建议预留至少 13 GB 磁盘空间。</p>
            <p>首次加载模型需要一些时间；Mac 使用 Metal，Windows 速度取决于 CPU。</p>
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
          <template v-if="options.models.length">
            <label>翻译与解析模型<select v-model="model"><option v-for="name in options.models" :key="name" :value="name">{{ name === localModel ? '内置 · Google Gemma 3 12B Q5' : `Ollama · ${name}` }}</option></select></label>
            <template v-if="media && options.installed">
              <label>视频原声<select v-model="language"><option value="auto">自动识别</option><option value="en">英语</option><option value="zh">中文</option></select></label>
              <p>生成成功后将替换当前字幕，请导出 SRT 以永久保存。</p>
              <button class="primary" @click="generate()">开始生成</button>
            </template>
            <p v-else-if="!options.installed">当前可使用 Ollama 解析已导入的字幕。生成还需要本地语音模型。</p>
            <button v-else class="primary" @click="settings.close()">完成</button>
          </template>
        </template>
      </template>
      <p v-else-if="!setupError">正在检查本地模型…</p>
    </dialog>
  </div>
</template>
