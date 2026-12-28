const clamp = (n, low, high) => Math.min(high, Math.max(low, n))
const number = (n, fallback) => Number.isFinite(n) ? n : fallback
export const fonts = { system: '系统字体', rounded: '圆体', serif: '宋体', mono: '等宽' }
export const families = {
  system: 'system-ui, "PingFang SC", "Microsoft YaHei", sans-serif',
  rounded: 'ui-rounded, "Hiragino Maru Gothic ProN", "YouYuan", sans-serif',
  serif: '"Songti SC", SimSun, serif', mono: 'ui-monospace, Consolas, monospace'
}

export function lyricStyle(saved = {}) {
  return {
    size: clamp(number(saved?.size, 32), 16, 68),
    opacity: clamp(number(saved?.opacity, 12), 0, 95),
    color: /^#[\da-f]{6}$/i.test(saved?.color) ? saved.color : '#ffcf64',
    font: Object.prototype.hasOwnProperty.call(fonts, saved?.font) ? saved.font : 'system',
    outline: saved?.outline !== false, shadow: saved?.shadow !== false
  }
}

// Keep logical dimensions across DPI changes. Stored desktop coordinates are
// physical and may be negative on a secondary monitor.
export function lyricBounds(saved, monitors, primary) {
  const monitor = monitors.find(m => m.name && m.name === saved?.monitor) ||
    monitors.find(m => saved?.x >= m.position.x && saved.x < m.position.x + m.size.width &&
      saved.y >= m.position.y && saved.y < m.position.y + m.size.height) || primary || monitors[0]
  if (!monitor) return null
  const { position, size } = monitor.workArea || monitor
  const scale = monitor.scaleFactor || 1
  const width = clamp(Math.round(number(saved?.width, 820) * scale), 360 * scale, size.width)
  const height = clamp(Math.round(number(saved?.height, 180) * scale), 124 * scale, size.height)
  const x = clamp(number(saved?.x, position.x + (size.width - width) / 2), position.x, position.x + size.width - width)
  const y = clamp(number(saved?.y, position.y + size.height - height - 55 * scale), position.y, position.y + size.height - height)
  return { x: Math.round(x), y: Math.round(y), width, height }
}

export function readPreference(key) {
  try { return JSON.parse(localStorage.getItem(key)) } catch { return null }
}
export function savePreference(key, value) {
  try { localStorage.setItem(key, JSON.stringify(value)) } catch {}
}
