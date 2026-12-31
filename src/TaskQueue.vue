<script setup>
import { pending } from './learning/task-queue.js'
import Icon from './Icon.vue'
defineProps({ queue: Object })
defineEmits(['close'])
const labels = { running: '处理中', queued: '排队中', completed: '已完成', paused: '已暂停',
  committing: '正在入库', pausing: '正在暂停', cancelling: '正在取消', cancelled: '已取消', failed: '失败' }
</script>

<template>
  <div class="dialog-title">
    <h2>后台任务</h2>
    <button title="关闭任务列表" @click="$emit('close')"><Icon name="close" /></button>
  </div>
  <p v-if="!queue.tasks.length" class="empty">暂无任务。转换视频、生成字幕或提取歌词后，可以在这里查看进度。</p>
  <template v-else>
    <div class="summary">
      <small>{{ queue.tasks.filter(pending).length }} 项未完成 · 依次处理，暂停后可继续其他任务</small>
      <button @click="queue.clearFinished" :disabled="queue.tasks.every(pending)">清除已结束</button>
    </div>
    <div v-for="task in queue.tasks" :key="task.request.taskId" class="task">
      <div class="task-title">
        <strong :title="task.name">{{ task.name }}</strong>
        <small>{{ task.request.batch ? '视频导入' : task.request.kind === 'conversion' ? '视频兼容处理' : task.request.audioTrack === null ? '歌词' : '字幕 · 音轨 ' + (task.request.audioTrack + 1) }}</small>
        <span :class="task.state">{{ labels[task.state] }}</span>
      </div>
      <progress v-if="pending(task)" :value="task.progress" max="100" />
      <div class="task-controls">
        <small>{{ task.detail }}</small>
        <template v-if="pending(task) && !['pausing', 'cancelling', 'committing'].includes(task.state)">
          <button v-if="task.state === 'paused'" @click="queue.resume(task)"><Icon name="play" :size="14" />继续</button>
          <button v-else @click="queue.stop(task, true)"><Icon name="pause" :size="14" />暂停</button>
          <button @click="queue.stop(task, false)">取消</button>
        </template>
      </div>
    </div>
  </template>
</template>

<style scoped>
.summary, .task-title, .task-controls { display:flex; align-items:center; gap:10px; }
.summary, .task-controls { justify-content:space-between; }
.task { padding:16px 0; border-top:1px solid var(--line); }
.task-title strong { flex:1; white-space:nowrap; min-width:0; overflow:hidden; text-overflow:ellipsis; }
span, small { font-size:13px; color:var(--secondary); }
.running, .completed { color:var(--accent); }
.failed { color:#dc7158; }
.task-controls { margin-top:8px; }
.task-controls small { flex:1; overflow-wrap:anywhere; }
.task-controls button { background:var(--hover); }
progress { display:block; margin-top:12px; height:5px; width:100%; accent-color:var(--primary); }
.empty { padding:30px 0; text-align:center; }
</style>
