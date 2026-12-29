<script setup>
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, watch } from 'vue'
import logo from '../src/assets/daowave.svg'
import { exportSrt, timestamp } from '../src/learning/subtitle-file.js'
import { timedIndex } from '../src/learning/video-transcript.js'

const library = shallowRef({ files: [] })
const search = ref(''), selected = ref(null), media = ref(null), timeline = ref(null)
const rows = shallowRef([]), now = ref(0), task = ref({}), busy = ref(null)
const warning = ref(''), playbackError = ref(false), loading = ref(false)
const matches = computed(() => library.value.files.filter(file => file.name.toLowerCase().includes(search.value.trim().toLowerCase())))
const video = computed(() => selected.value?.kind === 'video')
const models = computed(() => library.value.models[selected.value.kind])
const index = computed(() => timedIndex(rows.value, now.value))
const current = computed(() => rows.value[index.value])
let timer, revision = 0

watch(index, i => {
  const list = timeline.value
  const line = list?.children[i]
  if (line) list.scrollTop = line.offsetTop - (list.clientHeight - line.clientHeight) / 2
}, { flush: 'post' })

async function api(path, options) {
  const response = await fetch('/api/' + path, options)
  if (!response.ok) throw new Error(await response.text())
  return response.json()
}

async function refresh() {
  loading.value = true
  warning.value = ''
  try {
    library.value = await api('library')
    if (!library.value.files.some(f => f.id === selected.value?.id)) select(null)
    else status()
  } catch (e) { warning.value = e.message }
  finally { loading.value = false }
}

function select(file) {
  clearTimeout(timer)
  revision++
  selected.value = file
  playbackError.value = false
  warning.value = ''
  now.value = 0
  rows.value = []
  task.value = {}
  if (file) status()
}

async function status(start = false) {
  clearTimeout(timer)
  const token = ++revision
  const path = 'jobs/' + selected.value.id
  try {
    if (start) await api(path, { method: 'POST', headers: { 'X-DaoWave-Models': library.value.version } })
    const result = await api(path)
    if (token !== revision) return
    rows.value = result.rows
    task.value = result.task
    busy.value = result.busy
    if (result.busy) timer = setTimeout(() => status(), 1500)
  } catch (e) {
    if (token === revision) { busy.value = null; warning.value = e.message }
  }
}

function generate() {
  const [speech, translation] = models.value
  const notice = [
    speech.includes(' → ') && '音频分片将发送至 ' + speech,
    translation.includes(' → ') && '待翻译文字将发送至 ' + translation
  ].filter(Boolean)
  if (notice.length && !window.confirm(notice.join('\n') + '\n服务可能收费，确认继续？')) return
  busy.value = selected.value.id
  warning.value = ''
  status(true)
}

function record(event) {
  const player = event.target
  if (player !== media.value) return
  now.value = player.currentTime
  if (video.value) {
    try { localStorage.setItem('dao-nas-' + selected.value.id, player.ended ? 0 : Math.floor(now.value)) } catch {}
  }
}

function resume() {
  if (!video.value) return
  try {
    const t = Number(localStorage.getItem('dao-nas-' + selected.value.id))
    if (t > 0 && t < media.value.duration - 2) media.value.currentTime = t
  } catch {}
}

function save() {
  const text = exportSrt({ segments: rows.value, language: 'mixed' })
  const link = document.createElement('a')
  link.href = URL.createObjectURL(new Blob([text], { type: 'text/plain;charset=utf-8' }))
  link.download = selected.value.name.split('/').pop() + '.srt'
  link.click()
  setTimeout(() => URL.revokeObjectURL(link.href), 30000)
}

onMounted(refresh)
onBeforeUnmount(() => { revision++; clearTimeout(timer) })
</script>

<template>
  <header><img :src="logo" alt="">DaoWave <small>NAS 媒体库</small><button @click="refresh" :disabled="loading">{{ loading ? '扫描中…' : '刷新媒体库' }}</button></header>
  <p v-if="warning" role="alert">{{ warning }}</p>
  <main>
    <aside>
      <input type="search" v-model="search" aria-label="搜索媒体" placeholder="搜索文件或目录">
      <nav>
        <button v-for="file in matches" :key="file.id" :class="{ active: selected?.id === file.id }" @click="select(file)">
          <span>{{ busy === file.id ? '生成中' : file.kind === 'video' ? '视频' : '音乐' }}</span>{{ file.name }}
        </button>
        <p v-if="!matches.length && !loading">{{ search ? '没有匹配的文件' : '请检查 /media 挂载和读取权限' }}</p>
      </nav>
    </aside>
    <section v-if="selected">
      <h2>{{ selected.name }}</h2>
      <div class="stage" :class="{ music: !video }">
        <img v-if="!video" :src="logo" alt="">
        <component :is="video ? 'video' : 'audio'" :key="selected.id" ref="media" controls preload="metadata"
          :src="'/api/media/' + selected.id" @timeupdate="record" @loadedmetadata="resume" @error="playbackError = true" />
        <div v-if="current" class="caption">{{ current.text }}<br><b v-if="current.zh !== current.text">{{ current.zh }}</b></div>
      </div>
      <p v-if="playbackError" role="alert">浏览器无法播放此文件，请检查编码或转为 H.264 + AAC 的 MP4。</p>
      <div class="tools">
        <button class="primary" :disabled="!!busy" @click="generate">{{ rows.length ? '重新生成' : '生成' }}{{ video ? '字幕' : '歌词' }}</button>
        <button :disabled="!rows.length" @click="save">导出 SRT</button>
        <span aria-live="polite">{{ busy && busy !== selected.id ? '其他文件正在生成，请稍候' : task.detail }}</span>
      </div>
      <p>识别 · {{ models[0] }}　翻译 · {{ models[1] }}</p>
      <div ref="timeline" class="timeline">
        <button v-for="(row, i) in rows" :key="i" :class="{ active: index === i }" @click="media.currentTime = row.start">
          <time>{{ timestamp(row.start).slice(0, 8) }}</time>
          <div>{{ row.text }}<b v-if="row.zh && row.zh !== row.text">{{ row.zh }}</b></div>
        </button>
      </div>
    </section>
    <section v-else class="empty"><img :src="logo" alt=""><h2>选择视频或音乐</h2><p>播放时不会自动调用 AI。生成的字幕和歌词保存在 NAS 上。</p></section>
  </main>
</template>

<style scoped>
header, main { width:min(1440px,94%); margin:auto }
header, .tools { display:flex; gap:12px; align-items:center }
header { height:78px; font-size:23px; font-weight:700 }
header img { width:40px }
small, header button, p, span, time { font-size:13px; font-weight:400; color:var(--secondary) }
header button { margin-left:auto; background:var(--hover) }
main { display:grid; grid-template-columns:minmax(260px,28%) minmax(0,1fr); gap:28px }
aside { background:var(--surface); padding:16px; border-radius:18px }
input { background:var(--bg); border:none; border-radius:10px; width:100%; padding:12px }
nav, .timeline { overflow:auto; position:relative; max-height:calc(100dvh - 185px); margin-top:14px }
nav button, .timeline button { width:100%; justify-content:flex-start; text-align:left; line-height:1.6; gap:14px }
nav span, time { flex:none; font-variant-numeric:tabular-nums }
button.active { color:var(--accent); background:var(--tint) }
button, h2, p { overflow-wrap:anywhere }
.stage { position:relative; background:#000; border-radius:14px; margin:16px 0; overflow:hidden }
video, audio { display:block; max-height:49dvh; width:100% }
.music { display:grid; justify-items:center; gap:22px; background:radial-gradient(ellipse at top,#185652,#0a1417); padding:26px 16px 12px }
.music img, .empty img { width:110px }
.caption { position:absolute; left:5%; right:5%; bottom:56px; color:white; font-size:clamp(16px,2vw,25px); text-align:center; text-shadow:0 1px 5px black; pointer-events:none }
.music .caption { position:static; grid-row:2 }
.tools { flex-wrap:wrap }
p { margin:12px 0 }
[role=alert] { color:#ffac93; text-align:center }
.timeline { max-height:32dvh }
.timeline b { display:block; font-weight:400; color:var(--secondary) }
.empty { margin:14vh auto; text-align:center }
@media(max-width:760px) {
  main { display:block }
  aside { margin-bottom:20px }
  nav { max-height:22dvh }
  header { font-size:18px; gap:7px }
  .empty { margin-top:6vh }
}
</style>
