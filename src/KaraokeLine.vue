<script setup>
import { computed, inject } from 'vue'
import { lyricClock } from './useLyricClock.js'
import { lyricLines } from './learning/subtitle-file.js'
import { karaokeParts, sungPercent } from './learning/karaoke.js'

const props = defineProps({ row: Object, language: String, mode: String })
const now = inject(lyricClock)
const lines = computed(() => lyricLines(props.row, props.language))
const parts = computed(() => ['classic', 'simple'].includes(props.mode) ? [] :
  karaokeParts(props.row, lines.value[0], props.language))
const progress = computed(() => parts.value.map(part => part.start === undefined ? null : sungPercent(part, now.value)))
</script>

<template>
  <span class="karaoke-line" :class="{ study: mode === 'bilingual' }">
    <span v-if="parts.length" class="sweep"><span v-for="(part,i) in parts" :key="i"
      :class="{ token: progress[i] !== null, singing: progress[i] > 0 && progress[i] < 100 }"
      :style="progress[i] === null ? null : { '--sung': progress[i] + '%' }">{{ part.text }}</span></span>
    <span v-else>{{ lines[0] }}</span>
    <span v-if="lines[1] && mode !== 'simple'" class="translation">{{ lines[1] }}</span>
  </span>
</template>

<style scoped>
.karaoke-line { display:grid; min-width:0; white-space:pre-line; overflow-wrap:anywhere; color:var(--sung-color,currentColor); }
.sweep { white-space:pre-wrap; }
.token {
  display:inline-block; max-width:100%; transition:transform .14s;
  background:linear-gradient(90deg, currentColor max(0%,var(--sung) - 6%), var(--spark,currentColor) var(--sung), var(--unsung,#fff9) var(--sung));
  -webkit-background-clip:text; background-clip:text; -webkit-text-fill-color:transparent;
}
.singing { transform:scale(1.055) translateY(-.025em); filter:drop-shadow(0 0 .06em currentColor); }
.translation { font-size:.71em; color:var(--translation,#fff); font-weight:500; margin-top:.18em; }
.study .translation { font-size:.91em; margin-top:.36em; }
.study .singing { text-decoration:underline; text-underline-offset:.15em; }
@media (prefers-reduced-motion:reduce) { .singing { transform:none; filter:none; } }
</style>
