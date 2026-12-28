<script setup>
import { computed, inject } from 'vue'
import { lyricClock } from './useLyricClock.js'
import KaraokeLine from './KaraokeLine.vue'
import KaraokeDisplay from './KaraokeDisplay.vue'

const props = defineProps({ rows: Array, language: String, mode: String })
const emit = defineEmits(['seek'])
const time = inject(lyricClock)
// Keep just the surrounding lines mounted. During a rest, preview the next
// line without highlighting it as sung.
const focus = computed(() => {
  let left = 0, right = props.rows.length
  while (left < right) {
    const middle = (left + right) >>> 1
    if (props.rows[middle].end <= time.value) left = middle + 1
    else right = middle
  }
  return left
})
const active = computed(() => props.rows[focus.value]?.start <= time.value ? focus.value : -1)
const windowRows = computed(() => {
  const rows = []
  for (let i = focus.value - 2; i <= focus.value + 2; i++) {
    rows.push({ index: i, row: props.rows[i], distance: Math.abs(i - focus.value) })
  }
  return rows
})
</script>

<template>
  <section class="music-stage" :class="mode" aria-label="全屏歌词">
    <KaraokeDisplay v-if="mode === 'alternate' || mode === 'simple'" :rows="rows" :mode="mode" :language="language" />
    <TransitionGroup v-else name="line">
      <button v-for="{ index, row, distance } in windowRows" :key="index"
        :class="['stage-row', { 'music-current-lyrics': index === active && row, near: distance === 1, far: distance === 2 }]"
        :aria-current="index === active && row ? 'true' : undefined" :disabled="!row"
        @click="emit('seek', row.start)">
        <KaraokeLine v-if="index === active && row" :row="row" :language="language" :mode="mode" />
        <span v-else>{{ row?.text }}</span>
      </button>
    </TransitionGroup>
  </section>
</template>

<style scoped>
.music-stage { position:relative; min-width:0; width:100%; display:flex; flex-direction:column; justify-content:center; gap:clamp(10px,2.8vh,32px); font-size:clamp(24px,min(3vw,5.2vh),60px); font-weight:700; line-height:1.3; overflow-wrap:anywhere; }
.stage-row { color:inherit; text-align:left; justify-content:start; min-height:1.4em; font-size:.68em; padding:0; opacity:.65; line-height:1.4; transform-origin:left; transition:opacity .4s, transform .45s; }
.stage-row:not(.music-current-lyrics) > span { display:-webkit-box; -webkit-line-clamp:2; -webkit-box-orient:vertical; overflow:hidden; }
.stage-row.far { opacity:.25; }
.stage-row.near { opacity:.5; }
.stage-row:disabled { opacity:0; }
.stage-row:hover:not(:disabled) { opacity:1; color:inherit; background:transparent; }
.stage-row.music-current-lyrics { font-size:1em; opacity:1; max-height:34vh; overflow:auto; scrollbar-width:none; }
.music-current-lyrics .karaoke-line { padding:.08em .12em; margin-left:-.1em; }
.immersive .stage-row:not(.music-current-lyrics):not(:hover):not(:disabled) { opacity:.22; }
.immersive .music-current-lyrics { font-size:1.1em; }
.line-enter-from, .line-leave-to { opacity:0; }
.line-leave-active { position:absolute; pointer-events:none; }
@media(max-height:640px), (max-width:760px) {
  .stage-row.far { display:none; }
  .music-stage { gap:12px; }
}
@media(prefers-reduced-motion:reduce) { .stage-row { transition:none; } }
</style>
