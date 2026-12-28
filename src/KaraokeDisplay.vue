<script setup>
import { computed, inject } from 'vue'
import { lyricClock } from './useLyricClock.js'
import { displayLyricIndex } from './learning/karaoke.js'
import { timedIndex } from './learning/video-transcript.js'
import KaraokeLine from './KaraokeLine.vue'

const props = defineProps({ rows: Array, language: String, mode: String, desktop: Boolean })
const time = inject(lyricClock)
const active = computed(() => props.desktop || props.mode === 'alternate'
  ? displayLyricIndex(props.rows, time.value)
  : timedIndex(props.rows, time.value))
const current = computed(() => props.rows[active.value])
const preview = computed(() => current.value && time.value < current.value.start)
const next = computed(() => active.value >= 0 && props.rows[active.value + 1])
</script>

<template>
  <div class="karaoke-display" :class="[mode, { odd: active % 2 === 1 }]">
    <template v-if="current">
      <span v-if="mode === 'immersive'" class="neighbor">{{ rows[active-1]?.text }}</span>
      <div :key="active" class="music-current-lyrics" :class="{ preview }">
        <KaraokeLine :row="current" :language="language" :mode="mode" />
      </div>
      <span v-if="mode === 'alternate' || mode === 'immersive'" class="neighbor">{{ next?.text }}</span>
    </template>
    <span v-else-if="desktop" class="waiting">暂无歌词</span>
  </div>
</template>

<style scoped>
.karaoke-display { width:100%; display:flex; flex-direction:column; gap:.25em; line-height:1.3; }
.music-current-lyrics { animation:lyric-rise .24s ease-out; }
.preview { --sung-color:var(--unsung,#fff); opacity:.85; }
.neighbor, .waiting { opacity:.7; font-size:.74em; min-height:1.3em; }
.immersive .neighbor { opacity:.46; font-size:.6em; }
.immersive .music-current-lyrics { font-size:1.08em; }
.alternate { text-align:left; padding-inline:4%; }
.alternate.odd .neighbor { order:-1; }
.alternate.odd .music-current-lyrics, .alternate:not(.odd) .neighbor { text-align:right; }
@keyframes lyric-rise { from { opacity:.4; transform:translateY(.18em) } }
@media (prefers-reduced-motion:reduce) { .music-current-lyrics { animation:none; } }
</style>
