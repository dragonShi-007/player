import { memoryTrend } from './learning/memory-trend.js'
import { shallowRef } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { readPreference } from './learning/lyric-window.js'

export const newer = shallowRef('')
export const samples = shallowRef([])
export async function sample() {
  const report = await invoke('diagnostics')
  if (Number.isFinite(report?.memoryMiB)) {
    const at = Date.now()
    const keep = at - (samples.value[samples.value.length-1]?.at || 0) < 50000 ? samples.value.slice(0,-1) : samples.value
    samples.value = [...keep.slice(-59), { at, memoryMiB:report.memoryMiB }]
  }
  return report
}

export function startMaintenance(notify) {
  // Never send error payloads, URLs, file names or transcript text to the logger.
  let last = 0
  function error(event) {
    if (Date.now()-last < 10000) return
    last = Date.now()
    void invoke('frontend_error', { rejection:event.type === 'unhandledrejection' }).catch(() => {})
  }
  window.addEventListener('error',error)
  window.addEventListener('unhandledrejection',error)
  let warned = false
  const snapshot = () => void sample().then(() => {
    if (!warned && memoryTrend(samples.value)) {
      warned = true
      notify('主进程内存持续增长，可以在「设置 → 更新与诊断」查看趋势。')
    }
  }).catch(() => {})
  snapshot()
  const timer = setInterval(snapshot,60000)
  if (readPreference('signed-updates') === true) {
    invoke('desktop_update',{ version:null }).then(version => {
      if (version) {
        newer.value = version
        notify('发现新版 DaoWave ' + version + '，请到设置的「更新与诊断」安装。')
      }
    }).catch(() => {})
  }
  return () => {
    window.removeEventListener('error',error)
    window.removeEventListener('unhandledrejection',error)
    clearInterval(timer)
  }
}
