<script setup>
import { memoryTrend } from './learning/memory-trend.js'
import { onMounted, ref, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { ask } from '@tauri-apps/plugin-dialog'
import { readPreference, savePreference } from './learning/lyric-window.js'
import { newer, samples, sample } from './maintenance.js'

const props = defineProps({ busy:Boolean })
const emit = defineEmits(['writing'])
const status = ref(null), detail = ref(''), message = ref(''), running = ref(false)
const auto = ref(readPreference('signed-updates') === true)
watch(auto,value => savePreference('signed-updates', value))
async function run(action, writing=false) {
  if (running.value || (writing && props.busy)) return
  running.value = true
  if (writing) emit('writing',true)
  message.value = ''
  try { await action() }
  catch(e) { message.value = e.message || '操作失败，请稍后重试' }
  finally { running.value = false; if (writing) emit('writing',false) }
}
async function refresh() { status.value = await invoke('maintenance_status') }
onMounted(() => run(refresh))
function engine(offline) {
  run(async () => {
    if (!await invoke('install_engine',{offline})) return
    await refresh()
    message.value = '引擎校验通过。可以在本地 AI 中安装模型。'
  },true)
}
function update(install) {
  const version = install ? newer.value : null
  run(async () => {
    if (install && !await ask('安装 DaoWave ' + version + '？安装时可能退出应用。',{kind:'info'})) return
    newer.value = await invoke('desktop_update',{version})
    if (install) message.value = '更新完成，请退出后重新打开应用。'
    else if (!newer.value) message.value = '已是最新版本'
    if (install) newer.value = ''
  },install)
}
async function report() {
  const data = await sample()
  detail.value = JSON.stringify({...data, sustainedGrowth:memoryTrend(samples.value), memoryHistory:samples.value}, null, 2)
}
</script>
<template>
  <template v-if="status">
    <div class="row"><span>DaoWave {{ status.version }} · {{ status.lite ? '精简版' : '标准版' }}
      <small v-if="!status.updates">此构建未配置签名更新源。</small>
      <small v-else-if="newer">发现新版 {{ newer }}，请关闭媒体并暂停后台任务后安装。</small>
    </span>
    <button v-if="status.updates" :disabled="running" @click="update(false)">检查更新</button>
    <button v-if="newer" :disabled="busy || running" @click="update(true)">安装更新</button></div>
    <label class="row" v-if="status.updates">启动时检查更新<input type="checkbox" role="switch" v-model="auto" /></label>
    <div class="row" v-if="status.lite">
      <span>本地引擎<small>{{ status.engine ? '已安装' : 'AI、章节探测和转码需要配套引擎。安装时自动验证文件。' }}</small></span>
      <template v-if="!status.engine">
        <button v-if="status.download" :disabled="running || busy" @click="engine(false)">下载</button>
        <button :disabled="running || busy" @click="engine(true)">离线安装</button>
      </template>
    </div>
    <div class="row">
      <span>本机诊断<small>只在本机生成，含最近一小时主进程内存、异常类型和模型状态。</small></span>
      <button :disabled="running" @click="run(report)">生成报告</button>
    </div>
    <div class="trend" v-if="samples.length > 1">
      <i v-for="item in samples" :key="item.at" :style="{height:item.memoryMiB / Math.max(...samples.map(s=>s.memoryMiB),1)*100+'%'}"
        :title="new Date(item.at).toLocaleTimeString() + ' · ' + item.memoryMiB + ' MiB'" />
    </div>
    <small v-if="samples.length">主进程当前 {{ samples[samples.length-1].memoryMiB }} MiB · 采样峰值 {{ Math.max(...samples.map(s=>s.memoryMiB)) }} MiB</small>
  </template>
  <p role="status" v-if="running || message">{{ running ? '处理中…' : message }}</p>
  <textarea v-if="detail" readonly aria-label="本机诊断报告" :value="detail" @focus="$event.target.select()" />
</template>
<style scoped>
textarea { display:block; margin-top:10px; width:100%; height:145px; background:var(--hover); color:inherit; border:1px solid var(--line); border-radius:10px; padding:10px; font:12px/1.5 monospace; }
.trend { display:flex; height:52px; gap:2px; align-items:end; }
i { flex:1; max-width:10px; background:var(--accent); border-radius:3px 3px 0 0; }
</style>
