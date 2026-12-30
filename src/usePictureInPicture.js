import { onBeforeUnmount, ref, watch } from 'vue'
import { isTauri } from '@tauri-apps/api/core'
import { currentMonitor, getCurrentWindow, primaryMonitor } from '@tauri-apps/api/window'
import { floatPlayer } from './learning/picture-in-picture.js'

export function usePictureInPicture({ enabled = true, frame, video, keyboard, notify }) {
  const desktop = isTauri()
  const active = ref(false), compact = ref(false), changing = ref(false)
  let restore, transition, disposed = false

  // Where supported the browser can adopt the same player DOM, including
  // custom subtitles, without another decoder or a second audio clock.
  async function browserWindow(aspect) {
    const pip = await window.documentPictureInPicture.requestWindow({
      width: 480, height: Math.round(480 / aspect) + 54
    })
    const root = frame.value
    if (!root || disposed) { pip.close(); return }
    const marker = document.createComment('player')
    root.before(marker)
    for (const style of document.querySelectorAll('style,link[rel="stylesheet"]')) {
      pip.document.head.append(style.cloneNode(true))
    }
    pip.document.body.append(root)
    pip.addEventListener('keydown', keyboard)
    function dock() {
      if (!marker.parentNode) return
      marker.replaceWith(root)
      pip.removeEventListener('keydown', keyboard)
      active.value = compact.value = false
      restore = null
    }
    pip.addEventListener('pagehide', dock, { once: true })
    return () => { dock(); pip.close() }
  }

  async function enter() {
    const element = video.value
    const aspect = element.videoWidth / element.videoHeight || 16 / 9
    if (desktop) {
      const monitor = await currentMonitor() || await primaryMonitor()
      if (!monitor || disposed) return
      restore = await floatPlayer(getCurrentWindow(), monitor, aspect)
      compact.value = true
    } else if (window.documentPictureInPicture) {
      restore = await browserWindow(aspect)
      compact.value = !!restore
    } else if (document.pictureInPictureEnabled && element.requestPictureInPicture) {
      await element.requestPictureInPicture()
      restore = () => document.pictureInPictureElement === element && document.exitPictureInPicture()
      element.addEventListener('leavepictureinpicture', () => {
        active.value = false
        restore = null
      }, { once: true })
    } else if (element.webkitSupportsPresentationMode?.('picture-in-picture')) {
      element.webkitSetPresentationMode('picture-in-picture')
      restore = () => element.webkitSetPresentationMode('inline')
      const changed = () => {
        if (element.webkitPresentationMode === 'picture-in-picture') return
        element.removeEventListener('webkitpresentationmodechanged', changed)
        active.value = false
        restore = null
      }
      element.addEventListener('webkitpresentationmodechanged', changed)
    } else throw new Error('当前浏览器不支持画中画，请使用桌面版。')
    active.value = !!restore
    if (disposed) await dock()
  }

  async function dock() {
    const reset = restore
    restore = null
    try { await reset?.() }
    finally { active.value = compact.value = false }
  }
  function toggle() {
    if (!enabled || changing.value || disposed) return transition
    changing.value = true
    transition = (active.value ? dock() : enter())
      .catch(error => notify(error?.message || '画中画切换失败，请重试。'))
      .finally(() => { changing.value = false })
    return transition
  }
  async function exit() {
    if (changing.value) await transition
    if (active.value) await toggle()
  }
  function drag(resize = false) {
    if (!desktop || !compact.value) return
    const win = getCurrentWindow()
    void (resize ? win.startResizeDragging('SouthEast') : win.startDragging()).catch(notify)
  }
  // Keep the main window's controls out of the compact desktop layout.
  watch(compact, value => document.documentElement.classList.toggle('video-pip', desktop && value))
  onBeforeUnmount(() => {
    disposed = true
    document.documentElement.classList.remove('video-pip')
    if (restore) void dock().catch(notify)
  })
  return { active, compact, changing, toggle, exit, drag, desktop }
}
