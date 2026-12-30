import { onBeforeUnmount, provide, ref, shallowRef, triggerRef, watch } from 'vue'
import { listeningInterval, newStats, recordListening } from './learning/listening.js'
import { readPreference, savePreference } from './learning/lyric-window.js'

export const listening = Symbol('listening')
const key = 'music-listening-v1'
export function useListening(media, player, current, playing, notify) {
  const enabled = ref(readPreference('music-count-time') !== false)
  const years = shallowRef(new Map())
  const saved = readPreference(key)
  for (const [year,data] of Object.entries(saved || {})) {
    if (/^\d{4}$/.test(year)) years.value.set(year,newStats(data))
  }
  let previous, dirty = false, failed = false, updated = 0
  function flush() {
    if (!dirty) return
    try {
      const data = {}
      for (const [year,{days,songs}] of years.value) data[year] = {days:[...days],songs:[...songs]}
      localStorage.setItem(key, JSON.stringify(data))
      dirty = failed = false
    } catch {
      if (!failed) notify('听歌统计未能保存，请检查本机存储空间。')
      failed = true
    }
  }
  function reset() { previous = undefined }
  function clear() {
    reset()
    years.value = new Map()
    dirty = true
    flush()
  }
  watch(enabled, value => {
    reset()
    savePreference('music-count-time', value)
    flush()
  })
  watch([current, playing, () => media.value?.revision], () => {
    if (!enabled.value || media.value?.kind !== 'audio' || !player.value?.track) {
      reset()
      flush()
      return
    }
    const sample = { at:Date.now(), position:current.value, playing:playing.value, id:media.value.revision }
    const {ms:delta, credit} = listeningInterval(previous, sample)
    if (delta) {
      recordListening(years.value, player.value.track, sample.at, delta)
      dirty = true
      if (sample.at - updated >= 1000 || !sample.playing) {
        updated = sample.at
        triggerRef(years)
      }
    }
    if (!sample.playing || sample.id !== previous?.id) flush()
    previous = { ...sample, credit }
  })
  const timer = setInterval(flush, 15000)
  window.addEventListener('pagehide',flush)
  onBeforeUnmount(() => {
    clearInterval(timer)
    window.removeEventListener('pagehide',flush)
    flush()
  })
  provide(listening, { years, enabled, clear })
  return reset
}
