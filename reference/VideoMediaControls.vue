<script setup>
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import { workspaceJson } from '../utils/workspace-files.js'

const props = defineProps({ job: Object, busy: Boolean, model: String, subtitleMode: String, embedSubtitles: Boolean })
const emit = defineEmits(['updated', 'error'])
const media = ref(null)
const error = ref('')
const loading = ref(false)
const submitting = ref(false)
const keep = ref([])
const selected = ref(null)
const channel = ref('all')
const track = ref(null)
const companion = ref(null)
const subtitleLanguage = ref('auto')
const ocrLanguage = ref('bilingual')
const ocrCrop = ref(0.35)
const ocrInterval = ref(0.5)
const audioOpen = ref(false)
const subtitlesOpen = ref(false)
const ocrOpen = ref(false)
const disabled = computed(() => props.busy || submitting.value || loading.value)
const retained = computed(() => media.value?.audio.filter(item => keep.value.includes(item.index)) || [])
const stereo = computed(() => retained.value.find(item => item.index === selected.value)?.channels === 2)
const textTracks = computed(() => media.value?.subtitles.filter(item => item.extractable) || [])
let request
let submission
const trackName = item => `音轨 ${item.index + 1} · ${item.language} · ${item.channels} 声道${item.title ? ` · ${item.title}` : ''}`
const subtitleName = item => `字幕 ${item.index + 1} · ${item.language}${item.title ? ` · ${item.title}` : ''}${item.extractable ? '' : '（图像字幕，需要 OCR）'}`

async function load(reset = false) {
  request?.abort()
  request = new AbortController()
  const current = request
  error.value = ''; loading.value = true
  try {
    const data = await workspaceJson(`video-subtitles/jobs/${props.job.id}/media`, { signal: current.signal, timeout: 20000 })
    if (current.signal.aborted) return
    media.value = data
    keep.value = data.selection.keep; selected.value = data.selection.selected; channel.value = data.selection.channel
    const first = data.subtitles.find(item => item.extractable)
    if (reset) {
      track.value = first?.index ?? null
      companion.value = null
      subtitleLanguage.value = first && /^(en|eng)$/.test(first.language) ? 'en' : first && /^(zh|zho|chi)$/.test(first.language) ? 'zh' : 'auto'
      subtitlesOpen.value = Boolean(first)
    }
  } catch (failure) { if (!current.signal.aborted) error.value = failure.message }
  finally { if (!current.signal.aborted) loading.value = false }
}

// Watch primitive sources separately: returning a fresh array reloaded the media
// on every polling response, removed <details>, and discarded the user's edits.
watch([() => props.job?.id, () => props.job?.mediaRevision, () => props.job?.playable], ([id, , playable], [previousId] = []) => {
  const reset = id !== previousId || !media.value
  if (id !== previousId) {
    request?.abort()
    media.value = null
    audioOpen.value = false; subtitlesOpen.value = false; ocrOpen.value = false
  }
  if (id && playable) void load(reset)
}, { immediate: true })
watch(retained, items => {
  if (!items.some(item => item.index === selected.value)) selected.value = items[0]?.index ?? null
})
watch(stereo, value => { if (!value) channel.value = 'all' })
watch([track, subtitleLanguage], () => {
  if (companion.value === track.value || subtitleLanguage.value === 'bilingual') companion.value = null
})

async function submit(action, body) {
  submitting.value = true; error.value = ''
  submission?.abort()
  const current = submission = new AbortController()
  const id = props.job.id
  try {
    const job = await workspaceJson(`video-subtitles/jobs/${id}/${action}`, { body, timeout: 30000, signal: current.signal })
    if (current.signal.aborted || id !== props.job.id) return
    emit('updated', job)
    window.dispatchEvent(new CustomEvent('local-video-updated', { detail: job.id }))
  } catch (failure) { if (!current.signal.aborted && id === props.job.id) error.value = failure.message }
  finally { submitting.value = false }
}

function applyAudio() {
  void submit('audio', { keep: keep.value, selected: selected.value, channel: channel.value })
}
function extract() {
  void submit('start', { source: 'embedded', model: props.model, subtitleDisplay: props.subtitleMode, embedSubtitles: props.embedSubtitles,
    embedded: { track: track.value, companion: companion.value, language: subtitleLanguage.value } })
}
function extractOcr() {
  void submit('start', { source: 'ocr', model: props.model, subtitleDisplay: props.subtitleMode, embedSubtitles: props.embedSubtitles,
    ocr: { language: ocrLanguage.value, crop: ocrCrop.value, interval: ocrInterval.value } })
}
onBeforeUnmount(() => { request?.abort(); submission?.abort() })
</script>

<template>
  <section class="video-media" aria-label="音轨和已有字幕">
    <p v-if="loading" role="status">正在检测音轨和已有字幕…</p>
    <p v-if="error" class="error" role="alert">{{ error }} <button type="button" @click="load(!media)">重新检测</button></p>
    <template v-if="media">
      <details :open="audioOpen" @toggle="audioOpen = $event.target.open">
        <summary>音轨管理 · {{ media.audio.length }} 条音轨</summary>
        <p>勾选要保留的音轨，取消勾选即从处理副本中删除；全部取消可生成无声视频。原文件保留，可重新勾选恢复。</p>
        <label v-for="item in media.audio" :key="item.index" class="keep-track">
          <input v-model="keep" type="checkbox" :value="item.index" :disabled="disabled">{{ trackName(item) }}
        </label>
        <p v-if="!media.audio.length">这个视频没有音轨。</p>
        <div v-if="retained.length" class="media-fields">
          <label>播放和语音识别使用<select v-model="selected" :disabled="disabled"><option v-for="item in retained" :key="item.index" :value="item.index">{{ trackName(item) }}</option></select></label>
          <label>声道<select v-model="channel" :disabled="disabled || !stereo"><option value="all">保留全部声道</option><option value="left">只保留左声道，复制到双耳</option><option value="right">只保留右声道，复制到双耳</option></select></label>
        </div>
        <p v-if="stereo">如果左右声道分别是中文和英文，可以只保留其中一侧。已混在同一声道的两个声音不能靠这个选项分离。</p>
        <p v-if="job.state === 'complete'">已有全文会保留。若改成另一种语言的音轨，请重新生成语音字幕，以便词级高亮与新声音对应。</p>
        <button type="button" :disabled="disabled || !media.audio.length" @click="applyAudio">应用音轨设置，生成副本</button>
      </details>
      <details :open="subtitlesOpen" @toggle="subtitlesOpen = $event.target.open">
        <summary>提取视频已有字幕 · {{ media.subtitles.length }} 条轨道</summary>
        <template v-if="textTracks.length">
          <div class="media-fields">
            <label>主字幕轨道<select v-model="track" :disabled="disabled"><option v-for="item in media.subtitles" :key="item.index" :value="item.index" :disabled="!item.extractable">{{ subtitleName(item) }}</option></select></label>
            <label>主字幕语言<select v-model="subtitleLanguage" :disabled="disabled"><option value="auto">按轨道标记识别，缺失时由模型翻译</option><option value="en">English</option><option value="zh">中文</option><option value="bilingual">同轨中英对照（分别占一行）</option></select></label>
            <label v-if="subtitleLanguage !== 'bilingual'">另一语言字幕（可选）<select v-model="companion" :disabled="disabled"><option :value="null">没有，使用本地模型补译</option><option v-for="item in textTracks.filter(item => item.index !== track)" :key="item.index" :value="item.index">{{ subtitleName(item) }}</option></select></label>
          </div>
          <p>已有中英字幕可以直接提取；只有一种语言时，用本地模型补译另一种。保留原有句级时间，不重复识别语音。选择两条字幕时，请确认它们分别是中英文且时间轴一致。</p>
          <button type="button" :disabled="disabled || track === null" @click="extract">提取已有字幕到双语全文</button>
        </template>
        <p v-else>未检测到可直接提取的文字字幕。{{ media.subtitles.length ? '检测到的图像字幕轨道需要先用外部工具转成文字；下方 OCR 只识别已经出现在视频画面里的文字。' : '如果画面上仍有字幕，通常是硬字幕，可以使用下方的画面 OCR。' }}</p>
      </details>
      <details :open="ocrOpen" @toggle="ocrOpen = $event.target.open">
        <summary>识别画面中的字幕（本地 OCR）</summary>
        <template v-if="media.ocrAvailable">
          <div class="media-fields">
            <label>画面字幕语言<select v-model="ocrLanguage" :disabled="disabled"><option value="bilingual">中英双语，分别占一行</option><option value="en">英文，使用本地模型补译中文</option><option value="zh">中文，使用本地模型补译英文</option><option value="auto">自动判断中英文，使用本地模型翻译</option></select></label>
            <label>识别范围<select v-model="ocrCrop" :disabled="disabled"><option :value="0.2">画面底部 20%</option><option :value="0.35">画面底部 35%</option><option :value="0.5">画面底部 50%</option><option :value="1">整个画面</option></select></label>
            <label>采样间隔<select v-model="ocrInterval" :disabled="disabled"><option :value="0.2">0.2 秒，更细致</option><option :value="0.5">0.5 秒，推荐</option><option :value="1">1 秒，更快</option></select></label>
          </div>
          <p>使用已安装对应语言包的本地 Tesseract，或 Mac 自带的文字识别，全程本地，不会自动下载模型。按设定范围识别并合并重复字幕，不会移除画面原有文字；小字、特效和其他画面文字可能造成错字，请校对。时间精度取决于采样间隔，只按句跟随。</p>
          <button type="button" :disabled="disabled" @click="extractOcr">从画面识别字幕到双语全文</button>
        </template>
        <p v-else>画面 OCR 需要 Mac 和 Command Line Tools（swift），或已安装对应语言包的本地 Tesseract。仍可提取文字字幕轨道，或从语音生成全文。</p>
      </details>
    </template>
  </section>
</template>

<style scoped>
.video-media { margin: 16px 0; border: 1px solid var(--border); border-radius: var(--radius-sm); }
details { padding: 12px; }
details + details { border-top: 1px solid var(--border); }
summary { cursor: pointer; font-size: 14px; font-weight: 500; }
p { color: var(--text-dim); font-size: 12px; line-height: 1.7; }
.keep-track { display: flex; align-items: center; gap: 8px; margin: 9px 0; font-size: 13px; }
.media-fields { display: grid; grid-template-columns: 1fr 1fr; gap: 12px; margin: 14px 0; }
label { display: grid; gap: 6px; min-width: 0; font-size: 13px; }
select { width: 100%; min-width: 0; color: var(--text); font: inherit; }
button { padding: 6px 10px; border: 1px solid var(--border); border-radius: var(--radius-sm); background: var(--surface); color: var(--text); font: inherit; cursor: pointer; }
button:disabled { opacity: .55; cursor: default; }
.error { color: var(--danger); padding-inline: 12px; }
@media (max-width: 600px) { .media-fields { grid-template-columns: 1fr; } }
</style>
