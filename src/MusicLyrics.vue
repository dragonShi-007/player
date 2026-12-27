<script setup>
import { computed, nextTick, ref, watch } from 'vue'
import { timedIndex } from './learning/video-transcript.js'
import { captionLines } from './learning/subtitle-file.js'
import Icon from './Icon.vue'

const props = defineProps({ transcript: Object, current: Number, progress: Object, busy: Boolean, canGenerate: Boolean })
const emit = defineEmits(['generate', 'seek', 'save', 'cancel'])
const rows = computed(() => props.transcript?.segments || [])
const active = computed(() => timedIndex(rows.value, props.current || 0))
const lyricList = ref(null)

watch(active, async () => {
  await nextTick()
  const currentLine = lyricList.value?.querySelector('.music-lyric.is-current')
  if (currentLine) {
    currentLine.scrollIntoView({ block: 'center', behavior: window.matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth' })
  }
}, { flush: 'post' })

function clock(value) {
  const seconds = Math.max(0, Math.floor(value || 0))
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
}
</script>

<template>
  <aside class="sidebar music-lyrics" aria-label="同步歌词">
    <div class="panel-tools">
      <strong><Icon name="captions" /> 歌词</strong>
      <div class="spacer" />
      <button :disabled="busy || !canGenerate" :title="transcript ? '重新提取歌词' : '自动提取歌词'" @click="emit('generate')">
        <Icon name="sparkle" :size="16" />{{ transcript ? '重新提取' : '提取歌词' }}
      </button>
      <button v-if="transcript" :disabled="busy" title="导出歌词 SRT" @click="emit('save')"><Icon name="download" :size="16" /></button>
    </div>
    <section v-if="progress" class="progress" role="status">
      <span>{{ progress.detail }}</span>
      <progress :value="progress.progress" max="100" />
      <button @click="$emit('cancel')">取消任务</button>
    </section>
    <div v-else-if="!transcript" class="no-subtitles">
      <Icon name="music" :size="42" />
      <h2>还没有歌词</h2>
      <p v-if="canGenerate">可从同名 LRC / SRT 自动载入；没有歌词时可本地语音转写。英文配中文，中文保留原文。</p>
      <p v-else>自动提取需要桌面版和本地语音模型。语音转写不等于人声分离，伴奏可能影响识别。</p>
      <button v-if="canGenerate" class="primary" :disabled="busy" @click="emit('generate')">
        <Icon name="sparkle" :size="17" />{{ busy ? '正在处理…' : '自动识别歌词' }}
      </button>
    </div>
    <div v-else ref="lyricList" class="music-lyrics-list">
      <button v-for="(row, index) in rows" :key="row.id" class="music-lyric" :class="{ 'is-current': active === index }"
        :aria-current="active === index ? 'true' : undefined" @click="emit('seek', row.start)">
        <span class="music-lyric-time">{{ clock(row.start) }}</span>
        <span v-for="line in captionLines(row, 'bilingual')" :key="line">{{ line }}</span>
      </button>
    </div>
  </aside>
</template>
