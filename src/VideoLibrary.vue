<script setup>
import VirtualCollection from './VirtualCollection.vue'
import { computed, ref, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { open } from '@tauri-apps/plugin-dialog'
import videoTypes from './learning/video-extensions.json' with { type:'json' }
import Icon from './Icon.vue'
import VideoPoster from './VideoPoster.vue'
import VideoDestination from './VideoDestination.vue'
import { bytes, clock, videoLibrarySize } from './learning/media-format.js'

const props = defineProps({ groups:Object, items: Array, active: String, destination: Object, remove: Function, retention:Number })
const emit = defineEmits(['add', 'folder', 'retention', 'select', 'refresh', 'protect'])
const changing = ref(false)
const size = computed(() => videoLibrarySize(props.items))
async function removeVideo(item, change) {
  if (changing.value) return
  changing.value = true
  error.value = ''
  try {
    await props.remove(item, change)
    editing.value = null
  } catch (e) { error.value = e.message || String(e) }
  finally { changing.value = false }
}
const query = ref(''), error = ref('')
const results = ref([]), searching = ref(false)
watch([query, () => props.items], ([term], _, cleanup) => {
  results.value = []
  searching.value = !!term.trim()
  if (!searching.value) return
  let cancelled = false
  const timer = setTimeout(async () => {
    try {
      const rows = await invoke('search_video_text', { query:term })
      if (cancelled) return
      const items = new Map(props.items.map(item => [item.id,item]))
      results.value = rows.map(hit => ({...hit,item:items.get(hit.id)})).filter(hit=>hit.item)
    } catch { if (!cancelled) error.value = '部分字幕无法搜索，请检查视频库目录。' }
    finally { if (!cancelled) searching.value = false }
  },350)
  cleanup(() => { cancelled = true; clearTimeout(timer) })
})
const series = ref(''), storage = ref(false), unfinished = ref(false)
const filtered = computed(() => props.groups.series.find(g=>g.key===series.value)?.items)
const view = ref(''), folder = ref(''), tag = ref(''), editing = ref(null)
const categories = [['','全部'],['favorite','收藏'],['movie','电影'],['series','电视剧'],['missing','失效'],['trash','回收站']]
const folders = computed(() => [...new Set(props.items.map(i=>i.organization?.folder).filter(Boolean))].sort())
const tags = computed(() => [...new Set(props.items.flatMap(i=>i.organization?.tags || []))].sort())
function switchView(mode) {
  view.value = mode
  series.value = folder.value = tag.value = query.value = ''
  unfinished.value = false
  editing.value = null
}
const candidates = computed(() => (filtered.value || props.items).filter(item => {
  const org = item.organization || {}
  if (!!item.deletedAt !== (view.value === 'trash')) return false
  if (view.value === 'favorite' && !org.favorite) return false
  if (view.value === 'missing' && !item.missing) return false
  if (['movie','series'].includes(view.value) && view.value !== org.kind) return false
  if (folder.value && folder.value !== org.folder || tag.value && !org.tags?.includes(tag.value)) return false
  return !unfinished.value || item.position > 0
}))
function edit(item) {
  const dot = item.filename.lastIndexOf('.')
  editing.value = { item, stem:item.filename.slice(0,dot), ext:item.filename.slice(dot),
    ...item.organization, tags:item.organization.tags.join('，') }
}
async function submitEdit() {
  const { item, stem, folder, favorite, kind, tags } = editing.value
  const unique = [...new Set(tags.split(/[,，]/).map(t => t.trim()).filter(Boolean))]
  await removeVideo(item, {action:'edit', stem, organization:{folder:folder.trim(), favorite, kind, tags:unique}})
  if (!error.value) switchView('')
}
async function repair(item) {
  try {
    const path = await open({title:'定位原片（复制到视频库）',filters:[{name:'视频', extensions:videoTypes}]})
    if (path) await removeVideo(item, {action:'repair',path})
  } catch (e) { error.value = e.message || String(e) }
}
const matches = computed(() => {
  if (!results.value.length) return []
  const ids = new Set(candidates.value.map(item=>item.id))
  return results.value.filter(hit=>ids.has(hit.id))
})
watch(filtered, value => { if (!value) series.value = '' })
const videos = computed(() => candidates.value.filter(item => item.name.toLowerCase().includes(query.value.trim().toLowerCase())))
async function reveal(id) {
  error.value = ''
  try { await invoke('reveal_video', { id }) } catch (e) { error.value = e.message || String(e) }
}
</script>

<template>
  <section class="video-library" aria-label="视频库">
    <header class="collection-heading">
      <h1>视频库</h1>
      <small>{{ items.length }} 部 · {{ size }}</small>
      <div class="spacer"></div>
      <button class="storage" @click="emit('refresh',true)">重新扫描</button>
      <button class="storage" @click="emit('folder')">导入文件夹</button>
      <button v-if="destination" class="storage" :aria-expanded="storage" @click="storage=!storage"><Icon name="folder" :size="17"/>存储目录</button>
      <button class="primary" :disabled="changing" @click="emit('add')"><Icon name="import" :size="16" />导入视频</button>
    </header>
    <VideoDestination v-if="storage" :destination="destination" :busy="changing" @refresh="emit('refresh')" />
    <div class="filters">
      <button v-for="[key,label] in categories" :key="key" :aria-pressed="view===key" @click="switchView(key)">{{ label }}</button>
      <select v-model="folder" aria-label="按文件夹筛选"><option value="">所有文件夹</option><option v-for="f in folders" :key="f">{{ f }}</option></select>
      <select v-model="tag" aria-label="按标签筛选"><option value="">所有标签</option><option v-for="t in tags" :key="t">{{ t }}</option></select>
    </div>
    <div v-if="view==='trash'" class="filters">
      <span>回收站仍占用磁盘空间</span>
      <select :value="retention" aria-label="清理期限" @change="emit('retention',Number($event.target.value)); $event.target.value=retention">
        <option value="0">仅手动清理</option>
        <option v-for="d in [7,30,90]" :key="d" :value="d">{{ d }} 天后永久删除</option>
      </select>
    </div>
    <div v-else-if="items.length" class="filters">
      <button :aria-pressed="!unfinished" @click="unfinished=false">所有进度</button>
      <button :aria-pressed="unfinished" @click="unfinished=true">继续观看</button>
      <select v-if="groups.series.length" v-model="series" aria-label="按剧集筛选">
        <option value="">全部剧集</option>
        <option v-for="g in groups.series" :key="g.key" :value="g.key">{{ g.name }} · {{ g.items.length }} 集</option>
      </select>
      <div class="spacer"></div>
      <label class="collection-search"><Icon name="find" :size="17"/><input v-model="query" type="search" placeholder="搜索视频、字幕或译文" aria-label="搜索视频名称" /></label>
    </div>
    <form v-if="editing" class="editor" @submit.prevent="submitEdit">
      <label>文件名<input required v-model="editing.stem"/>{{ editing.ext }}</label>
      <label>文件夹<input v-model="editing.folder" list="video-folders" placeholder="选择或新建分类"/></label>
      <datalist id="video-folders"><option v-for="f in folders" :key="f">{{ f }}</option></datalist>
      <label>标签<input v-model="editing.tags" placeholder="多个标签以逗号分隔"/></label>
      <select v-model="editing.kind" aria-label="类型"><option value="">未分类</option><option value="movie">电影</option><option value="series">电视剧</option></select>
      <label><input type="checkbox" v-model="editing.favorite"/>收藏</label>
      <button class="primary" :disabled="changing">保存</button>
      <button type="button" @click="editing=null">取消</button>
    </form>
    <p v-if="error" role="alert">{{ error }}</p>
    <VirtualCollection v-if="videos.length" class="videos" grid :items="videos" v-slot="{items:rows}">
      <article v-for="item in rows" :key="item.id" class="video-entry" :class="{ current:active===item.id }">
        <button class="select" :disabled="!!item.deletedAt || item.missing" :title="item.name" @click="emit('select', item)">
          <span class="frame">
            <VideoPoster v-if="!item.missing && !item.deletedAt" :item="item" />
            <span v-else class="lost">{{ item.offline ? '磁盘离线' : item.missing ? '找不到原片' : '已移入回收站' }}</span>
            <span class="play"><Icon name="play" :size="21"/></span>
            <span v-if="item.subtitles" class="tag"><Icon name="captions" :size="15"/>字幕</span>
            <span class="duration">{{ clock(item.duration) }}</span>
            <progress v-if="item.position && item.duration" :value="item.position" :max="item.duration" aria-label="播放进度" />
          </span>
          <strong>{{ item.organization?.favorite ? '★ ' : '' }}{{ item.name }}</strong>
          <small>{{ [item.organization?.folder, ...(item.organization?.tags || [])].filter(Boolean).join(' · ') }}</small>
        </button>
        <div v-if="item.deletedAt" class="meta">
          <small>{{ new Date(item.deletedAt).toLocaleDateString() }} · {{ bytes(item.bytes) }}</small>
          <button :disabled="changing || item.offline" @click="removeVideo(item,{action:'restore'})">恢复</button>
          <button :disabled="changing || item.offline" @click="removeVideo(item,{action:'purge'})">永久删除</button>
        </div>
        <div v-else-if="item.missing" class="meta">
          <button :disabled="changing || item.offline" @click="repair(item)">重新定位</button>
          <button :disabled="changing || item.offline" @click="removeVideo(item)">移入回收站</button>
        </div>
        <div v-else class="meta">
          <button :disabled="changing" title="重命名与分类" @click="edit(item); $nextTick(() => $el.querySelector('.editor')?.scrollIntoView({block:'nearest'}))">编辑</button>
          <small>{{ active===item.id ? '当前视频' : item.position ? '已看 ' + clock(item.position) : bytes(item.bytes) }}{{ item.converted ? ' · 兼容版' : '' }}</small>
          <button title="显示所在位置" @click="reveal(item.id)"><Icon name="folder" :size="16"/></button>
          <button title="移入隐私库" :disabled="changing" @click="emit('protect',item)"><Icon name="lock" :size="16"/></button>
          <button title="移入回收站" :disabled="changing" @click="removeVideo(item)"><Icon name="trash" :size="16"/></button>
        </div>
      </article>
    </VirtualCollection>
    <p v-if="searching" role="status">正在搜索普通库字幕…</p>
    <template v-if="matches.length">
      <h3>字幕匹配</h3>
      <button class="match" v-for="(hit,i) of matches" :key="i" @click="emit('select',hit.item,hit.time)">
        <small>{{ hit.item.name }} · {{ clock(hit.time) }}</small>{{ hit.line }}
      </button>
    </template>
    <div v-if="!videos.length && !matches.length && !searching" class="empty">
      <Icon name="film" :size="44"/>
      <h2>{{ items.length ? '没有符合条件的视频' : '还没有视频' }}</h2>
      <p v-if="!items.length">导入第一部视频，在这里查看画面、字幕和观看进度。</p>
      <button v-else @click="switchView('')">查看全部视频</button>
    </div>
    <p class="note">视频入库后会离开原目录。转码成功且确认可播放后，仅保留兼容版。占用包含字幕、译文和播放记录。</p>
  </section>
</template>

<style scoped>
.collection-heading { flex-wrap:wrap; }
.editor { display:flex; gap:14px; align-items:center; flex-wrap:wrap; margin:0 0 24px; padding:18px; background:var(--surface); border-radius:14px; }
.editor label { display:flex; align-items:center; gap:8px; font-size:13px; }
.editor input:not([type=checkbox]) { width:160px; padding:8px; border:1px solid var(--line); border-radius:8px; }
.lost { position:absolute; inset:0; display:grid; place-items:center; color:var(--secondary); }
.select small { height:16px; line-height:16px; display:block; overflow:hidden; text-overflow:ellipsis; white-space:nowrap; }
.filters,.meta,.tag { display:flex; align-items:center; }
.filters { gap:16px; margin-bottom:24px; padding-bottom:14px; border-bottom:1px solid var(--line); flex-wrap:wrap; }
.filters button,.filters select,.storage { font-size:14px; color:var(--secondary); white-space:nowrap; }
.filters select { max-width:25%; }
.filters button { padding:9px 2px; position:relative; border-radius:0; }
.filters button[aria-pressed=true] { color:var(--text); font-weight:700; }
.filters button[aria-pressed=true]:after { content:''; position:absolute; bottom:-15px; height:3px; background:var(--accent); inset-inline:0; border-radius:4px; }
.collection-search { width:min(300px,36%); }
.videos { display:grid; grid-template-columns:repeat(auto-fill,minmax(min(100%,clamp(232px,20vw,280px)),1fr)); gap:26px 20px; }
.video-entry { min-width:0; }
.select { display:block; width:100%; padding:0; text-align:left; }
.select:hover:not(:disabled) { background:none; }
.frame { display:block; position:relative; overflow:hidden; border-radius:15px; aspect-ratio:16/9; background:var(--surface); }
.video-poster { position:absolute; inset:0; transition:transform .3s; }
.frame:after { content:''; position:absolute; inset:0; background:linear-gradient(transparent 70%,#03060d70); border:1px solid #ffffff13; border-radius:inherit; }
.play { position:absolute; top:50%; left:50%; transform:translate(-50%,-50%); width:46px; height:46px; display:grid; place-items:center; border-radius:50%; background:#10121abb; color:white; opacity:0; transition:opacity .18s; }
.select:is(:hover,:focus-visible) .play { opacity:1; }
.current .frame { outline:2px solid var(--accent); outline-offset:2px; }
.current strong,.storage,.select:hover strong { color:var(--accent); }
.duration,.tag { position:absolute; z-index:1; color:white; background:#090b12bd; border-radius:6px; padding:3px 7px; font-size:12px; font-variant-numeric:tabular-nums; }
.duration { bottom:11px; right:10px; }
.tag { top:10px; left:10px; gap:4px; }
progress { position:absolute; width:100%; height:4px; bottom:0; left:0; z-index:1; border:0; appearance:none; }
progress::-webkit-progress-bar { background:#ffffff45; }
progress::-webkit-progress-value { background:var(--accent); }
strong,small { overflow:hidden; white-space:nowrap; text-overflow:ellipsis; }
strong { display:block; margin:12px 2px 3px; font-size:16px; font-weight:650; }
.meta { height:36px; color:var(--secondary); padding-left:2px; }
.meta small { flex:1; }
.meta button { padding:7px; }
.meta button:last-child:hover { color:#f67e72; }
.match { width:100%; display:grid; justify-items:start; justify-content:start; text-align:left; gap:4px; padding:12px; overflow-wrap:anywhere; }
.match small { max-width:100%; }
small,.note,.empty p { color:var(--secondary); font-size:12px; }
.note { padding-top:24px; margin-top:28px; border-top:1px solid var(--line); line-height:1.7; }
.empty { display:grid; justify-items:center; gap:16px; padding:11vh 0; background:radial-gradient(ellipse at center,var(--tint),transparent 70%); }
.empty svg { color:var(--accent); }
@media (prefers-reduced-motion:no-preference) {
  .shell:not([data-still=true]) .select:hover .video-poster { transform:scale(1.04); }
}
@media (max-width:670px) {
  .collection-heading { gap:10px; }
  .collection-heading small { order:4; width:100%; }
  .collection-heading .storage { padding:5px; }
  .collection-heading .primary { padding:10px 12px; }
  .filters { gap:10px; }
  .filters button[aria-pressed=true] { color:var(--accent); }
  .filters button:after { display:none; }
  .collection-search { width:100%; }
  .filters select { max-width:42%; }
}
</style>
