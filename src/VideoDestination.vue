<script setup>
import { ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'

defineProps({ destination: Object, busy: Boolean })
const emit = defineEmits(['refresh'])
const changing = ref(false), error = ref('')
async function change(reset = false) {
  if (changing.value) return
  changing.value = true
  error.value = ''
  try {
    await invoke('select_video_destination', { reset })
    emit('refresh')
  } catch (e) { error.value = e.message || String(e) }
  finally { changing.value = false }
}
</script>

<template>
  <section v-if="destination">
    <small>新视频保存到</small>
    <div class="tools">
      <span class="path" :title="destination.path">{{ destination.path }}</span>
      <button :disabled="busy || changing" @click="change()">更改目录</button>
      <button v-if="destination.custom" :disabled="busy || changing" @click="change(true)">恢复默认</button>
    </div>
    <small>在所选目录下创建 Player Videos 文件夹，已有视频保留在原位置。</small>
    <p v-if="error" role="alert">{{ error }}</p>
  </section>
</template>

<style scoped>
section { margin-bottom:16px; padding:12px; border-radius:10px; background:var(--hover); }
section button { color:var(--accent); padding:6px; }
.path { flex:1; overflow:hidden; text-overflow:ellipsis; white-space:nowrap; font-size:13px; direction:ltr; text-align:left; }
.tools { display:flex; align-items:center; gap:8px; margin:4px 0; }
small { color:var(--secondary); font-size:12px; line-height:1.65; }
@media (max-width:560px) {
  .tools { flex-wrap:wrap; }
  .path { flex:1 0 100%; overflow-wrap:anywhere; white-space:normal; }
}
</style>
