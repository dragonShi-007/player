import { ref, watch, onMounted, onBeforeUnmount } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { emitTo, listen } from '@tauri-apps/api/event'

// Only the main window owns playback. The overlay gets the lyric rows once,
// then just new recognition rows and translated lines, never the file path.
export function useDesktopLyrics({ desktop, media, transcript, command, notify, mode, delay, lowPower }) {
  const opened = ref(false), locked = ref(false), changing = ref(false)
  let ready = false, version = 0, sent = 0, disposed = false
  const cleanup = []
  let outbound = Promise.resolve()
  const rows = () => media.value?.kind === 'audio' ? transcript.value?.segments : null
  function send(data) {
    const packet = { version, ...data }
    outbound = outbound.then(() => {
      if (ready && version === packet.version) return emitTo('lyrics', 'lyrics-data', packet)
    }).catch(notify)
  }
  function append() {
    const items = rows() || []
    while (sent < items.length) {
      const batch = items.slice(sent, sent + 100)
      send({ start: sent, rows: batch })
      sent += batch.length
    }
  }
  const preferences = () => ({ mode: mode.value, delay: delay.value, lowPower: lowPower.value })
  function reset() {
    if (!ready) return
    version++
    // Send the first lines with the reset so translation updates never
    // briefly render a blank overlay between two IPC packets.
    const first = rows()?.slice(0, 100) || []
    sent = first.length
    send({ reset: true, ...preferences(), language: transcript.value?.language, locked: locked.value, start: 0, rows: first })
    append()
  }
  function updateRow(index) {
    if (ready && rows()?.[index]) send({ start: index, rows: [rows()[index]] })
  }
  function closed() {
    ready = opened.value = locked.value = false
  }
  async function control(action) {
    if (changing.value) return
    changing.value = true
    try {
      await invoke('floating_lyrics', { action })
      if (action === 'close') closed()
      else if (action === 'open') {
        opened.value = true
        if (disposed || media.value?.kind !== 'audio') {
          await invoke('floating_lyrics', { action: 'close' })
          closed()
        }
      } else {
        locked.value = action === 'lock'
        send({ locked: locked.value })
        if (locked.value) notify('桌面歌词已锁定。点击播放器上的「解锁歌词」恢复操作。')
      }
    } catch (error) { notify(error) }
    finally { changing.value = false }
  }
  function toggle() {
    return control(!opened.value ? 'open' : locked.value ? 'unlock' : 'close')
  }
  watch([() => media.value?.revision, rows], () => {
    if (media.value?.kind !== 'audio') {
      if (opened.value) void control('close')
    } else reset()
  })
  watch([mode, delay, lowPower], () => { if (ready) send(preferences()) })
  watch(() => rows()?.length, () => { if (ready) append() })
  onMounted(async () => {
    if (!desktop) return
    try {
      const handlers = await Promise.all([
        listen('lyrics-closed', closed),
        listen('lyrics-control', ({ payload }) => {
          if (payload === 'ready') {
            ready = opened.value = true
            reset()
          } else if (payload === 'close' || payload === 'lock') void control(payload)
          else if (media.value?.kind === 'audio') command(payload)
        })
      ])
      if (disposed) handlers.forEach(stop => stop())
      else cleanup.push(...handlers)
    } catch (error) { notify(error) }
  })
  onBeforeUnmount(() => {
    disposed = true
    cleanup.forEach(stop => stop())
    if (opened.value) void control('close')
  })
  return { opened, locked, toggle, updateRow }
}
