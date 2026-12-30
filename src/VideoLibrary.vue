<script setup>
import { computed, ref, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import Icon from './Icon.vue'
import VideoDestination from './VideoDestination.vue'
import { bytes, clock, videoLibrarySize } from './learning/media-format.js'

const props = defineProps({ groups:Object, items: Array, active: String, destination: Object, remove: Function })
const emit = defineEmits(['close', 'add', 'select', 'refresh', 'protect'])
const changing = ref(false)
const size = computed(() => videoLibrarySize(props.items))
async function removeVideo(item) {
  if (changing.value) return
  changing.value = true
  error.value = ''
  try {
    await props.remove(item)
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
const series = ref('')
const filtered = computed(() => props.groups.series.find(g=>g.key===series.value)?.items)
const matches = computed(() => {
  if (!filtered.value) return results.value
  const ids = new Set(filtered.value.map(item=>item.id))
  return results.value.filter(hit=>ids.has(hit.id))
})
watch(filtered, value => { if (!value) series.value = '' })
const videos = computed(() => (filtered.value || props.items).filter(item => item.name.toLowerCase().includes(query.value.trim().toLowerCase())))
async function reveal(id) {
  error.value = ''
  try { await invoke('reveal_video', { id }) } catch (e) { error.value = e.message || String(e) }
}
</script>

<template>
  <div class="dialog-title">
    <h2>视频库 <small>{{ items.length }} 部 · 共占用 {{ size }}</small></h2>
    <button title="关闭视频库" @click="$emit('close')"><Icon name="close" /></button>
  </div>
  <VideoDestination :destination="destination" :busy="changing" @refresh="emit('refresh')" />
  <div class="tools">
    <input v-model="query" type="search" placeholder="搜索视频名称、字幕和译文" aria-label="搜索视频名称" />
    <select v-if="groups.series.length" v-model="series" aria-label="按剧集筛选">
      <option value="">全部视频</option>
      <option v-for="g in groups.series" :key="g.key" :value="g.key">{{ g.name }} · {{ g.items.length }} 集</option>
    </select>
    <button class="primary" @click="$emit('add')"><Icon name="import" :size="16" />导入视频</button>
  </div>
  <p v-if="error" role="alert">{{ error }}</p>
  <div class="videos">
    <div v-for="item in videos" :key="item.id" class="video-entry">
      <button class="select" :title="item.name" @click="$emit('select', item)">
        <span class="symbol"><Icon :name="active === item.id ? 'film' : 'play'" :size="18" /></span>
        <span class="detail">
          <strong>{{ item.name }}</strong>
          <small>{{ active === item.id ? '当前视频' : item.position ? '继续观看' : '从头播放' }} · {{ clock(item.position) }} / {{ clock(item.duration) }}
             · {{ bytes(item.bytes) }}{{ item.converted ? ' · 兼容版' : '' }}{{ item.subtitles ? ' · 已存字幕' : '' }}</small>
          <progress :value="item.position" :max="item.duration" />
        </span>
      </button>
      <button title="移入隐私库" :disabled="changing" @click="query=''; emit('protect',item)"><Icon name="lock" /></button>
      <button title="删除视频" :disabled="changing" @click="removeVideo(item)"><Icon name="trash" /></button>
      <button title="显示所在位置" @click="reveal(item.id)"><Icon name="folder" /></button>
    </div>
    <p v-if="searching" role="status">正在搜索普通库字幕…</p>
    <template v-if="matches.length">
      <h3>字幕匹配</h3>
      <button class="match" v-for="(hit,i) of matches" :key="i" @click="$emit('select',hit.item,hit.time)">
        <small>{{ hit.item.name }} · {{ clock(hit.time) }}</small>{{ hit.line }}
      </button>
    </template>
    <p v-if="!videos.length && !matches.length && !searching" class="empty">{{ items.length ? '没有符合条件的视频' : '打开视频后，原片、字幕和观看进度会保存在这里。' }}</p>
  </div>
  <p class="note">视频入库后会离开原目录。转码通过校验并能播放后，仅保留兼容版。占用包含字幕、译文和播放记录。</p>
</template>

<style scoped>
.match { width:100%; display:grid; justify-items:start; justify-content:start; text-align:left; gap:4px; padding:12px; overflow-wrap:anywhere; }
button[title="删除视频"]:hover { color:#dc7158; }
.tools select { max-width:32%; min-width:0; }
.tools, .video-entry, .symbol { display: flex; align-items: center; gap: 12px; }
input { border-radius: 9px; border: 1px solid var(--line); background: var(--hover); padding: 10px 12px; flex: 1; min-width: 0; }
.videos { overflow-y: auto; max-height: 54vh; margin-top: 14px; }
.video-entry { border-bottom: 1px solid var(--line); padding: 6px 0; }
.select { flex: 1; min-width: 0; text-align: left; gap: 14px; }
.symbol { background: var(--tint); color: var(--accent); width: 46px; height: 46px; justify-content: center; border-radius: 10px; }
.detail { min-width: 0; flex: 1; display: grid; gap: 6px; }
strong { white-space: nowrap; text-overflow: ellipsis; overflow: hidden; }
small, .note { color: var(--secondary); font-weight: 400; font-size: 12px; }
progress { width: 100%; height: 4px; }
.empty { text-align: center; margin: 46px 0; }
.note { margin-bottom: 0; }
</style>
