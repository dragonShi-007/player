<script setup>
import { ref, computed } from 'vue'
import { outline } from './learning/outline.js'
import { clock } from './learning/media-format.js'
const props = defineProps({ rows:Array })
defineEmits(['seek'])
const visible = ref(false)
const digest = computed(() => visible.value ? outline(props.rows) : null)
</script>
<template>
  <details @toggle="visible=$event.target.open">
    <summary>本地摘要 · 章节与关键词</summary>
    <div v-if="digest">
      <p>{{ digest.keywords.join('　·　') }}</p>
      <article v-for="row in digest.chapters" :key="row.start">
        <button title="跳至章节开头" @click="$emit('seek',row.start)">{{ clock(row.start) }}</button>
        <button title="跳至摘录原句" @click="$emit('seek',row.quote)">{{ row.text }}</button>
      </article>
    </div>
  </details>
</template>
<style scoped>
details { font-size:13px; padding:9px 14px; border-bottom:1px solid var(--line); }
summary { cursor:pointer; font-weight:600; }
details div { max-height:26vh; overflow:auto; }
p { color:var(--accent); line-height:1.65; }
article { display:flex; align-items:baseline; gap:6px; }
button { text-align:left; line-height:1.6; padding:4px; }
article button:first-child { font-variant-numeric:tabular-nums; color:var(--secondary); }
</style>
