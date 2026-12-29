<script setup>
import { onMounted, ref, shallowRef } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { ask } from '@tauri-apps/plugin-dialog'
import { bytes } from './learning/media-format.js'
import { profileSnapshot, restorePreferences } from './learning/library-backup.js'

const props = defineProps({ busy: Boolean, working: Boolean, activeMedia: Boolean, protectedIds: Array })
const emit = defineEmits(['restored', 'writing'])
const scan = shallowRef(null)
const replace = ref(false), operation = ref(''), error = ref(''), message = ref('')
async function run(name, action) {
  if (operation.value) return
  operation.value = name
  error.value = message.value = ''
  if (name !== '检查') emit('writing', true)
  try {
    await action()
  } catch (e) { error.value = e.message || String(e) }
  finally {
    if (name !== '检查') emit('writing', false)
    operation.value = ''
  }
}
async function inspect(clean = false) {
  if (clean && !await ask('仅删除超过 7 天且不在任务队列中的进度文件。是否继续？',
    { title: '清理临时缓存', kind: 'warning' })) return
  const result = await invoke('inspect_data', { protected: props.protectedIds, clean })
  if (clean) message.value = '已清理 ' + result.count + ' 个文件 · ' + bytes(result.bytes)
  scan.value = clean ? { missing: result.missing, count: 0, bytes: 0 } : result
}
async function backup() {
  const count = await invoke('backup_data', { preferences: profileSnapshot() })
  if (count != null) message.value = '已备份媒体记录及 ' + count + ' 个数据文件'
}
async function restore() {
  const overwrite = replace.value
  if (overwrite && !await ask('同名歌单、相同位置的编辑、字幕和播放记录会被备份覆盖。建议先导出当前数据。',
    { title: '确认覆盖已有记录', kind: 'warning', okLabel: '继续恢复', cancelLabel: '取消' })) return
  const plan = await invoke('restore_data', { replace: overwrite })
  if (!plan) return
  let changes, result
  try {
    if (props.activeMedia || props.working) throw Error('请先关闭当前媒体并暂停后台任务')
    changes = restorePreferences(plan.preferences, overwrite)
    result = await invoke('finish_restore', { token: plan.token, commit: true })
  } catch (e) {
    if (changes) changes.rollback()
    else await invoke('finish_restore', { token: plan.token, commit: false }).catch(() => {})
    throw e
  }
  replace.value = false
  emit('restored')
  message.value = '已更新 ' + changes.count + ' 项记录，恢复 ' + result.count + ' 个文件' +
    (result.skipped ? '，跳过已有或未匹配的文件 ' + result.skipped + ' 个' : '')
}
onMounted(() => run('检查', inspect))
</script>

<template>
  <div class="row">
    <span>数据备份<small>保存歌单、字幕、歌词、译文、编辑和视频进度。ZIP 内含本地路径，不含媒体原件和模型。</small></span>
    <button :disabled="busy || working || !!operation" @click="run('备份', backup)">导出备份</button>
  </div>
  <div class="row">
    <span>恢复备份<small>请保留原媒体库和文件路径。默认补齐缺失记录，同名歌单会合并。</small>
      <label><input v-model="replace" type="checkbox" :disabled="!!operation" />覆盖冲突记录</label>
    </span>
    <button :disabled="busy || working || activeMedia || !!operation" @click="run('恢复', restore)">选择备份</button>
  </div>
  <small v-if="working || activeMedia">{{ working ? '请先暂停后台任务，再备份、恢复或清理。' : '恢复前请关闭当前媒体。' }}</small>
  <p v-if="error" role="alert">{{ error }}</p>
  <p v-else-if="operation || message" role="status">{{ operation ? '正在' + operation + '…' : message }}</p>
  <div class="row">
    <span>媒体库检查
      <small v-if="scan">{{ scan.missing.length ? scan.missing.length + ' 项不可用，可能是外接磁盘未连接。' : '未发现失效文件。' }}</small>
      <details v-if="scan?.missing.length"><summary>查看不可用项目</summary>
        <small v-for="(name, i) in scan.missing.slice(0, 100)" :key="i">{{ name }}</small>
        <small v-if="scan.missing.length > 100">仅列出前 100 项</small>
      </details>
    </span>
    <button :disabled="busy || !!operation" @click="run('检查', inspect)">重新检查</button>
  </div>
  <div v-if="scan" class="row">
    <span>临时缓存 · {{ bytes(scan.bytes) }}<small>只清理超过 7 天的任务残留。保留队列中的任务、媒体和字幕。</small></span>
    <button :disabled="busy || working || !!operation || !scan.count" @click="run('清理', () => inspect(true))">清理缓存</button>
  </div>
</template>

<style scoped>
.row > span { min-width:0; overflow-wrap:anywhere; }
.row > button { font-weight:600; background:var(--tint); color:var(--accent); }
label, summary { display:flex; align-items:center; gap:6px; margin-top:8px; cursor:pointer; font-size:13px; }
summary { display:list-item; color:var(--accent); }
p { font-size:13px; margin:0; padding:10px; background:var(--hover); border-radius:8px; overflow-wrap:anywhere; }
p[role=status] { color:var(--accent); }
</style>
