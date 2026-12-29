<script setup>
import { computed, inject, nextTick, ref, watch } from 'vue'
import { timedIndex } from './learning/video-transcript.js'
import { lyricLines } from './learning/subtitle-file.js'
import KaraokeLine from './KaraokeLine.vue'
import { musicOptions } from './learning/music-player.js'
import { lyricClock } from './useLyricClock.js'
import lyricsLanguages from './learning/lyrics-languages.json'
import Icon from './Icon.vue'

const props = defineProps({ transcript: Object, mode: String, delay: Number, progress: Object, busy: Boolean, canGenerate: Boolean })
const emit = defineEmits(['edit', 'generate', 'retry', 'seek', 'save', 'cancel', 'pause', 'resume', 'settings'])
const rows = computed(() => props.transcript?.segments || [])
const music = inject(musicOptions)
const time = inject(lyricClock)
const active = computed(() => timedIndex(rows.value, time.value))
const lyricList = ref(null)

watch(active, async () => {
  await nextTick()
  const currentLine = lyricList.value?.querySelector('.music-lyric.is-current')
  if (currentLine) {
    currentLine.scrollIntoView({ block: 'center', behavior: music.lowPower || window.matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth' })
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
      <button v-if="!busy && !progress && transcript?.lyrics && transcript.counts.translated < transcript.counts.total"
        title="重试未完成翻译" @click="emit('retry')">补译</button>
      <button :disabled="busy || !canGenerate" :title="transcript ? '重新提取歌词' : '自动提取歌词'" @click="emit('generate')">
        <Icon name="sparkle" :size="16" />{{ transcript ? '重新提取' : '提取歌词' }}
      </button>
      <button v-if="rows.length" :disabled="busy || !!progress" title="编辑歌词" @click="emit('edit', Math.max(0, active))"><Icon name="edit" :size="16" /></button>
      <button v-if="transcript" :disabled="busy" title="导出歌词 SRT" @click="emit('save')"><Icon name="download" :size="16" /></button>
    </div>
    <button v-if="!progress && transcript?.lyrics" class="lyrics-info" :disabled="busy" title="人声分离与语言设置" @click="emit('settings')">
      {{ transcript.language === 'mixed' ? '混合语言' : lyricsLanguages[transcript.language] || transcript.language }} · {{ transcript.lyrics.usedSpecialist ? '第二个语音模型' : '默认语音模型' }} · {{ transcript.lyrics.separated ? '已分离人声' : '原曲识别' }}
    </button>
    <section v-if="progress" class="progress" role="status">
      <span>{{ progress.detail }}</span>
      <progress :value="progress.progress" max="100" />
      <template v-if="!['pausing', 'cancelling'].includes(progress.state)">
        <button v-if="progress.state === 'paused'" @click="emit('resume')">继续任务</button>
        <button v-else @click="emit('pause')">暂停任务</button>
        <button @click="emit('cancel')">取消任务</button>
      </template>
    </section>
    <div v-if="!transcript && !progress" class="no-subtitles">
      <Icon name="music" :size="42" />
      <h2>还没有歌词</h2>
      <p v-if="canGenerate">自动载入同名 LRC / SRT，或用本地语音模型识别。伴奏较响时可先分离人声。</p>
      <p v-else>自动提取需要桌面版和本地语音模型。</p>
      <button v-if="canGenerate" class="primary" :disabled="busy" @click="emit('generate')">
        <Icon name="sparkle" :size="17" />{{ busy ? '正在处理…' : '自动识别歌词' }}
      </button>
      <button v-if="canGenerate" :disabled="busy" @click="emit('settings')">人声分离与语言设置</button>
    </div>
    <div v-else-if="transcript" ref="lyricList" class="music-lyrics-list" :class="mode">
      <button v-for="(row, index) in rows" :key="row.id" class="music-lyric" :class="{ 'is-current': active === index }"
        :aria-current="active === index ? 'true' : undefined" @dblclick="emit('edit', index)" @click="emit('seek', row.start + delay)">
        <span class="music-lyric-time">{{ clock(row.start) }}</span>
        <KaraokeLine v-if="active === index" :row="row" :language="transcript.language" :mode="mode" />
        <template v-else>
          <span v-for="line in lyricLines(row, transcript.language)" :key="line">{{ line }}</span>
        </template>
      </button>
    </div>
  </aside>
</template>
