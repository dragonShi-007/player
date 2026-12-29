<script setup>
import Icon from './Icon.vue'
import { scenes } from './learning/appearance.js'
const scene = defineModel({ type: String, required: true })
</script>

<template>
  <div class="scene-picker" role="group" aria-label="首页背景">
    <button v-for="item in scenes" :key="item.id" :title="item.name" :aria-label="item.name"
      :aria-pressed="scene === item.id" @click="scene = item.id">
      <img :src="item.image" alt="" />
      <span>{{ item.name }}</span>
      <i v-if="scene === item.id"><Icon name="check" :size="13" /></i>
    </button>
  </div>
</template>

<style scoped>
.scene-picker { display:flex; gap:12px; }
button { position:relative; flex:1; min-width:0; flex-direction:column; padding:4px 4px 8px; font-size:13px; border:1px solid var(--line); border-radius:12px; }
button[aria-pressed=true] { color:var(--accent); border-color:currentColor; background:var(--tint); }
img { display:block; width:100%; height:70px; object-fit:cover; object-position:right; border-radius:8px; }
i { display:grid; place-items:center; position:absolute; right:9px; top:9px; width:18px; height:18px; border-radius:50%; color:white; background:#146459; }
@media (max-width:650px) {
  .scene-picker { gap:6px; }
  button { font-size:12px; }
  img { height:56px; }
}
</style>
