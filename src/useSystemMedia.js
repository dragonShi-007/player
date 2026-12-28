import { computed, onBeforeUnmount, onMounted, watch } from 'vue'
import { invoke, isTauri } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { handleMediaCommand, updateBrowserSession } from './learning/system-media.js'

export function useSystemMedia({ media, player, enabled, step, notify }) {
  let native = isTauri(), disposed = false, unlisten, timer, previous, pending
  let sending = false
  const dispatch = event => {
    if (enabled.value && !disposed) handleMediaCommand(event, media.value, player.value, step)
  }
  const metadata = computed(() => {
    const item = media.value, target = player.value
    if (!enabled.value || !item || !target || target.loading || target.failure || target.conversion ||
        !Number.isFinite(target.duration) || target.duration <= 0) return null
    const track = target.track
    return {
      title: track?.title || item.name, artist: track?.artist || '', album: track?.album || '',
      artwork: target.thumbnail || null
    }
  })

  // Serialize native calls and coalesce repeated updates. Cover art only
  // crosses IPC on track changes or when the thumbnail finishes loading.
  async function publish() {
    if (sending) return
    sending = true
    try {
      while (pending !== undefined) {
        const snapshot = pending
        pending = undefined
        const state = snapshot && { ...snapshot, metadata: snapshot.metadata === previous ? null : snapshot.metadata }
        if (native) {
          try { await invoke('sync_now_playing', { status: state }) }
          catch (error) {
            native = false
            void invoke('sync_now_playing', { status: null }).catch(() => {})
            if (state) state.metadata = snapshot.metadata
            console.warn('原生媒体控制不可用', error)
            if (!disposed) notify('原生媒体控制不可用，已尝试使用浏览器媒体控制。')
          }
        }
        if (!native) updateBrowserSession(navigator.mediaSession, state, dispatch)
        previous = snapshot?.metadata
      }
    } catch (error) { console.warn('系统媒体信息更新失败', error) }
    finally { sending = false }
  }
  function sync() {
    const target = player.value
    const meta = metadata.value
    pending = meta ? {
      revision: media.value.revision, audio: media.value.kind === 'audio', metadata: meta,
      playing: target.playing, duration: target.duration, rate: target.speed || 1,
      position: Math.max(0, Math.min(target.current || 0, target.duration))
    } : null
    void publish()
  }
  // Let the OS advance the clock between updates. Nothing polls while
  // playback is paused, the library is idle or the user has opted out.
  watch([metadata, () => player.value?.playing, () => player.value?.speed, () => player.value?.duration], () => {
    clearInterval(timer)
    sync()
    if (metadata.value && player.value.playing) timer = setInterval(sync, 5000)
  }, { flush: 'post' })
  onMounted(async () => {
    if (native) {
      // A webview reload can outlive its previous JS playback session.
      sync()
      try {
        unlisten = await listen('system-media-action', event => dispatch(event.payload))
        if (disposed) unlisten()
      } catch (error) {
        console.warn('系统媒体控制监听失败', error)
        native = false
      }
    }
  })
  onBeforeUnmount(() => {
    disposed = true
    clearInterval(timer)
    unlisten?.()
    pending = null
    void publish()
  })
  return sync
}
