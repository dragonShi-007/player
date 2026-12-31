<script setup>
import { inject, onMounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { playbackOptions } from './learning/playback-options.js'

const { options } = inject(playbackOptions)
const available = ref(null)
onMounted(async () => {
  try { available.value = await invoke('mpv_available') }
  catch { available.value = false }
})
</script>

<template>
  <label class="row">
    <span>视频解码
      <small>{{ available == null ? '正在检测 libmpv…' : available ? 'libmpv 2 已就绪' : '未检测到 libmpv 2，使用系统解码' }}</small>
    </span>
    <select v-model="options.videoEngine" aria-label="视频解码">
      <option value="mpv">内置 libmpv（默认）</option>
      <option value="system">仅系统解码</option>
    </select>
  </label>
  <small>下次打开或导入视频时生效。音乐始终使用 libmpv。HDR 视频建议使用系统解码。</small>
  <small v-if="available === false">内置播放组件缺失或损坏，请重新安装 DaoWave。</small>
</template>
