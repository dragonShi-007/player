<script setup>
import { computed, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import Icon from './Icon.vue'

const props = defineProps({ items: Array, active: String, destination: Object, remove: Function })
const emit = defineEmits(['close', 'add', 'select', 'refresh'])
const changing = ref(false)
const size = computed(() => bytes(props.items.reduce((total, item) => total + (item.bytes || 0), 0)))
function bytes(n = 0) {
  const i = Math.max(0, Math.min(4, Math.floor(Math.log2(n || 1) / 10)))
  return (n / 1024 ** i).toFixed(i ? 1 : 0) + ' ' + ['B', 'KiB', 'MiB', 'GiB', 'TiB'][i]
}
async function action(item, reset = false) {
  if (changing.value) return
  changing.value = true
  error.value = ''
  try {
    if (item) await props.remove(item)
    else {
      await invoke('select_video_destination', { reset })
      emit('refresh')
    }
  } catch (e) { error.value = e.message || String(e) }
  finally { changing.value = false }
}
const query = ref(''), error = ref('')
const videos = computed(() => props.items.filter(item => item.name.toLowerCase().includes(query.value.trim().toLowerCase())))
function clock(value) {
  const seconds = Math.floor(value)
  const hours = Math.floor(seconds / 3600)
  const pad = n => String(n).padStart(2, '0')
  return (hours ? hours + ':' : '') + pad(Math.floor(seconds / 60) % 60) + ':' + pad(seconds % 60)
}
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
  <section v-if="destination">
    <small>新视频保存到</small>
    <div class="tools">
      <span class="path" :title="destination.path">{{ destination.path }}</span>
      <button :disabled="changing" @click="action(null)">更改目录</button>
      <button v-if="destination.custom" :disabled="changing" @click="action(null, true)">恢复默认</button>
    </div>
    <small>在所选目录下创建 Player Videos 文件夹，已有视频保留在原位置。</small>
  </section>
  <div class="tools">
    <input v-model="query" type="search" placeholder="搜索视频名称" aria-label="搜索视频名称" />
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
      <button title="删除视频" :disabled="changing" @click="action(item)"><Icon name="trash" /></button>
      <button title="显示所在位置" @click="reveal(item.id)"><Icon name="folder" /></button>
    </div>
    <p v-if="!videos.length" class="empty">{{ items.length ? '没有符合条件的视频' : '打开视频后，原片、字幕和观看进度会保存在这里。' }}</p>
  </div>
  <p class="note">视频入库后会离开原目录。转码通过校验并能播放后，仅保留兼容版。占用包含字幕、译文和播放记录。</p>
</template>

<style scoped>
section { margin-bottom:16px; padding:12px; border-radius:10px; background:var(--hover); }
section button { color:var(--accent); padding:6px; }
.path { flex:1; overflow:hidden; text-overflow:ellipsis; white-space:nowrap; font-size:13px; direction:ltr; text-align:left; }
button[title="删除视频"]:hover { color:#dc7158; }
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
