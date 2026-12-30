import { ref, watch, onMounted, onBeforeUnmount } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { miniVisibility } from './learning/mini-window.js'
import { emitTo, listen } from '@tauri-apps/api/event'

// Only the main window owns playback. The overlay gets the lyric rows once,
// then just new recognition rows and translated lines, never the file path.
export function useDesktopLyrics({ desktop, media, player, transcript, command, notify, mode, delay, lowPower }) {
  const mini = ref(false), opened = ref(false), locked = ref(false), changing = ref(false)
  let ready = false, version = 0, sent = 0, disposed = false
  const cleanup = []
  const visibility = desktop ? miniVisibility(getCurrentWindow(), notify) : null
  function mainFocused() {
    // Dock, taskbar and tray can also bring the player back.
    if (mini.value && visibility?.hidden()) void control('close')
  }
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
  function song() {
    const active = player.value
    if (!mini.value || media.value?.kind !== 'audio') return null
    return { title:active?.track?.title || media.value.name, artist:active?.track?.artist || '',
      cover:active?.thumbnail || null }
  }
  function reset() {
    if (!ready) return
    version++
    // Send the first lines with the reset so translation updates never
    // briefly render a blank overlay between two IPC packets.
    const first = rows()?.slice(0, 100) || []
    sent = first.length
    send({ reset: true, mini:mini.value, song:song(), ...preferences(), language: transcript.value?.language, locked: locked.value, start: 0, rows: first })
    append()
  }
  function updateRow(index) {
    if (ready && rows()?.[index]) send({ start: index, rows: [rows()[index]] })
  }
  function closed() {
    if (!disposed) void visibility?.setMini(false)
    ready = opened.value = locked.value = mini.value = false
  }
  async function control(action) {
    if (changing.value) return
    changing.value = true
    try {
      if (action === 'close' && !disposed) {
        // Keep the return button available if the OS couldn't show the main window.
        const restored = await visibility.setMini(false)
        if (!restored && mini.value && media.value?.kind === 'audio') return
      }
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
    } catch (error) {
      if (action === 'open') closed()
      notify(error)
    }
    finally { changing.value = false }
  }
  async function switchWindow(wantMini) {
    if (changing.value || media.value?.kind !== 'audio') return
    if (opened.value && locked.value) {
      await control('unlock')
      if (locked.value || !wantMini) return
    }
    if (opened.value && mini.value === wantMini) return control('close')
    if (!wantMini && !(await visibility.setMini(false))) return
    mini.value = wantMini
    if (!opened.value) return control('open')
    if (ready) send({mini:wantMini, song:song()})
  }
  const toggle = () => switchWindow(false)
  const toggleMini = () => switchWindow(true)
  watch([() => player.value?.thumbnail, () => player.value?.track], () => {
    if (ready && mini.value) send({song:song()})
  }, {flush:'post'})
  watch([() => media.value?.revision, rows], () => {
    if (media.value?.kind !== 'audio') {
      if (opened.value) void control('close')
    } else reset()
  }, {flush:'post'})
  watch([mode, delay, lowPower], () => { if (ready) send(preferences()) })
  watch(() => rows()?.length, () => { if (ready) append() })
  onMounted(async () => {
    if (!desktop) return
    window.addEventListener('focus', mainFocused)
    cleanup.push(() => window.removeEventListener('focus', mainFocused))
    try {
      const handlers = await Promise.all([
        listen('lyrics-closed', closed),
        listen('lyrics-control', ({ payload }) => {
          if (payload === 'ready') {
            ready = opened.value = true
            reset()
          } else if (payload === 'mini-visible') {
            if (mini.value && opened.value && media.value?.kind === 'audio') void visibility.setMini(true)
          } else if (payload === 'layout-error') {
            void control('close')
            notify('小窗打开失败，已保留主窗口。')
          } else if (payload === 'close' || payload === 'lock') void control(payload)
          else if (payload === 'lyrics') void toggle()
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
  return { opened, locked, mini, toggle, toggleMini, updateRow }
}
