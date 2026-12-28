<script setup>
import Icon from './Icon.vue'

defineProps({
  tracks: { type: Array, default: () => [] }, currentPath: String, busy: Boolean, standalone: Boolean,
  closeLabel: { type: String, default: '收起歌单' }
})
const emit = defineEmits(['select', 'import', 'remove', 'close'])
</script>

<template>
  <aside class="sidebar music-playlist" :class="{ standalone }" aria-label="本地音乐歌单">
    <div class="panel-tools music-playlist-header">
      <strong><Icon name="list" /> 我的歌单 <span>{{ tracks.length }}</span></strong>
      <div class="spacer" />
      <button :disabled="busy" title="添加本地音乐" aria-label="导入音乐" @click="emit('import')"><Icon name="import" :size="16" /><span>导入音乐</span></button>
      <button type="button" :title="closeLabel" :aria-label="closeLabel" @click="emit('close')"><Icon name="close" /></button>
    </div>
    <div v-if="tracks.length" class="music-playlist-list">
      <div v-for="(track, index) in tracks" :key="track.path || track.url" class="music-playlist-row" :class="{ active: (track.path || track.url) === currentPath }">
        <button class="music-playlist-select" :disabled="busy" :title="`播放 ${track.title}`" @click="emit('select', track)">
          <span class="music-playlist-index"><Icon v-if="(track.path || track.url) === currentPath" name="volume" :size="15" /><span v-else>{{ String(index + 1).padStart(2, '0') }}</span></span>
          <span class="music-playlist-copy"><strong>{{ track.title }}</strong><small>{{ track.linked ? '引用 · ' : '' }}{{ track.name }}</small></span>
          <Icon name="play" :size="16" class="music-playlist-play-icon" />
        </button>
        <button class="music-playlist-remove" :disabled="busy" :title="`移出歌单 ${track.title}`" :aria-label="`移出歌单 ${track.title}`" @click="emit('remove', track)"><Icon name="trash" :size="15" /></button>
      </div>
    </div>
    <div v-else class="music-playlist-empty">
      <span><Icon name="music" :size="25" /></span>
      <strong>歌单还是空的</strong>
      <p>选择本地音乐添加到歌单。</p>
      <button class="primary" :disabled="busy" @click="emit('import')"><Icon name="import" :size="16" />导入音乐</button>
    </div>
    <div v-if="tracks.length && !standalone" class="music-playlist-foot">选择歌曲立即播放 · 仅移出歌单会保留文件</div>
  </aside>
</template>
