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
    <span>普通库视频解码
      <small>{{ available == null ? '正在检测 libmpv…' : available ? 'libmpv 2 已就绪' : '未检测到 libmpv 2，使用系统解码' }}</small>
    </span>
    <select v-model="options.videoEngine" aria-label="普通库视频解码">
      <option value="auto">自动</option>
      <option value="mpv">优先 libmpv</option>
      <option value="system">仅系统解码</option>
    </select>
  </label>
  <small>下次打开或导入视频时生效。自动模式先尝试系统直放，解码失败时尝试 libmpv。HDR 视频建议使用系统解码。</small>
  <small v-if="available === false">Mac 可用 Homebrew 安装 mpv，Windows 可将 libmpv-2.dll 放在应用程序旁。安装后请重启播放器。</small>
</template>
