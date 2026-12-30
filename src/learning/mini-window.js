import { lyricBounds } from './lyric-window.js'

// Only the position follows the user. Ignore dimensions saved by older releases.
export function miniBounds(saved, monitors, primary) {
  return lyricBounds({ ...saved, width:414, height:156 }, monitors, primary)
}

// Hide only after the mini window has acknowledged a successful show. A close
// arriving while hide() is in flight must still leave the player accessible.
export function miniVisibility(win, notify) {
  let hidden = false, wanted = false
  let pending = Promise.resolve()
  function setMini(active) {
    wanted = active
    pending = pending.then(async () => {
      if (wanted === hidden) return
      if (wanted) {
        await win.hide()
        hidden = true
      } else {
        await win.show()
        hidden = false
        await win.unminimize()
        await win.setFocus()
      }
    }).catch(notify)
    return pending.then(() => hidden === active)
  }
  return { setMini, hidden: () => hidden && wanted }
}
