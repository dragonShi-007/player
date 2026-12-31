<script setup>
import { ref, onMounted, onBeforeUnmount } from 'vue'
import { showPerformance } from './ui-performance.js'

const report = ref('正在测量界面刷新率…')
let start, last, frame, observer, count, stalls, tasks
function sample(now) {
  if (last && now-last > 50) stalls++
  last = now
  count++
  if (now-start >= 1000) {
    report.value = '界面 ' + Math.round(count*1000/(now-start)) + ' FPS · 超过 50 ms 的帧间隔 ' + stalls
      + (observer ? ' · 长任务 ' + tasks : '')
    count = tasks = stalls = 0
    start = now
  }
  frame = requestAnimationFrame(sample)
}
function restart() {
  cancelAnimationFrame(frame)
  observer?.disconnect()
  count = tasks = stalls = last = 0
  if (document.hidden) return
  start = performance.now()
  observer?.observe({entryTypes:['longtask']})
  frame = requestAnimationFrame(sample)
}
onMounted(() => {
  if (window.PerformanceObserver?.supportedEntryTypes?.includes('longtask')) {
    observer = new PerformanceObserver(list => { tasks += list.getEntries().length })
  }
  document.addEventListener('visibilitychange',restart)
  restart()
})
onBeforeUnmount(() => {
  document.removeEventListener('visibilitychange',restart)
  observer?.disconnect()
  cancelAnimationFrame(frame)
})
</script>
<template>
  <button class="ui-report" title="关闭界面性能监测" @click="showPerformance=false">{{ report }} ×</button>
</template>
<style scoped>
.ui-report { position:fixed; bottom:8px; right:8px; z-index:1000; padding:6px 10px; background:#111e; color:#fff; font:12px monospace; }
</style>
