<script setup>
import { ref, onMounted } from 'vue'
import { invoke } from '@tauri-apps/api/core'
const devices = ref([]), selected = ref(''), error = ref(''), busy = ref(false)
async function refresh(id) {
  busy.value = true
  error.value = ''
  try {
    if (typeof id === 'string') await invoke('select_audio_device', { id })
    const [list, current] = await invoke('audio_devices')
    devices.value = list.filter(([key]) => key)
    selected.value = current
  } catch (e) { error.value = e.message || '无法读取音频输出设备' }
  finally { busy.value = false }
}
onMounted(refresh)
</script>
<template>
  <div class="row">
    <span>音乐输出设备<small>仅本次运行。部分设备需开始播放后刷新或切歌后生效。</small></span>
    <select aria-label="音乐输出设备" :value="selected" :disabled="busy" @change="refresh($event.target.value)">
      <option value="">系统默认</option>
      <option v-for="[id,title] in devices" :key="id" :value="id">{{ title }}</option>
    </select>
    <button @click="refresh()" :disabled="busy">刷新</button>
  </div>
  <small role="alert" v-if="error">{{ error }}</small>
</template>
<style scoped>select { max-width:45%; }</style>
