import { LogicalSize, PhysicalSize, PhysicalPosition } from '@tauri-apps/api/window'

const clamp = (value, min, max) => Math.min(max, Math.max(min, value))

// Window positions and monitor work areas are physical pixels, including
// negative coordinates on screens to the left of the primary display.
export function pipBounds(monitor, aspect) {
  const { size, position } = monitor.workArea || monitor
  const scale = monitor.scaleFactor || 1
  const margin = Math.round(18 * scale)
  const width = Math.min(Math.round((aspect < 1 ? 360 : 480) * scale), size.width - 2 * margin)
  const height = Math.min(Math.round(width / clamp(aspect || 16 / 9, 0.56, 2.4) + 54 * scale), size.height - 2 * margin)
  return { width, height, x: position.x + size.width - width - margin, y: position.y + size.height - height - margin }
}

export async function floatPlayer(win, monitor, aspect) {
  const [maximized, decorated, pinned, resizable, maximizable] = await Promise.all([
    win.isMaximized(), win.isDecorated(), win.isAlwaysOnTop(), win.isResizable(), win.isMaximizable()
  ])
  const bounds = pipBounds(monitor, aspect)
  let size, position
  async function restore() {
    // Attempt every step, even if a monitor was unplugged during playback.
    let failure
    const attempt = async operation => {
      try { await operation() } catch (error) { failure ||= error }
    }
    await attempt(() => win.setAlwaysOnTop(pinned))
    await attempt(() => win.setResizable(resizable))
    await attempt(() => win.setMaximizable(maximizable))
    await attempt(() => win.setDecorations(decorated))
    await attempt(() => win.setMinSize(new LogicalSize(1040, 640)))
    if (size) await attempt(() => win.setSize(size))
    if (position) await attempt(() => win.setPosition(position))
    if (maximized) await attempt(() => win.maximize())
    if (failure) throw failure
  }
  try {
    if (maximized) await win.unmaximize()
    size = await win.innerSize()
    position = await win.outerPosition()
    await win.setMinSize(new LogicalSize(320, 200))
    await win.setDecorations(false)
    await win.setSize(new PhysicalSize(bounds.width, bounds.height))
    await win.setPosition(new PhysicalPosition(bounds.x, bounds.y))
    await win.setMaximizable(false)
    await win.setResizable(false)
    await win.setAlwaysOnTop(true)
    return restore
  } catch (error) {
    await restore()
    throw error
  }
}
