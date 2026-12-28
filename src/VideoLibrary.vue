<script setup>
import { computed, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import Icon from './Icon.vue'

const props = defineProps({ items: Array, active: String })
defineEmits(['close', 'add', 'select'])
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
    <h2>视频库 <small>{{ items.length }} 部</small></h2>
    <button title="关闭视频库" @click="$emit('close')"><Icon name="close" /></button>
  </div>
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
            {{ item.converted ? ' · 兼容版' : '' }}{{ item.subtitles ? ' · 已存字幕' : '' }}</small>
          <progress :value="item.position" :max="item.duration" />
        </span>
      </button>
      <button title="显示原片所在位置" @click="reveal(item.id)"><Icon name="folder" /></button>
    </div>
    <p v-if="!videos.length" class="empty">{{ items.length ? '没有符合条件的视频' : '打开视频后，原片、字幕和观看进度会保存在这里。' }}</p>
  </div>
  <p class="note">新视频确认可播放后会移入视频库，原目录不再保留原片。转换后的兼容版本会与原片一起保存。</p>
</template>

<style scoped>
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
