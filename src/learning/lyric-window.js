const clamp = (n, low, high) => Math.min(high, Math.max(low, n))
const number = (n, fallback) => Number.isFinite(n) ? n : fallback

// Keep the original preset IDs for existing preferences. Each stack ends
// with CJK and system fallbacks for mixed-language lyrics.
export const fonts = {
  system: ['系统字体', 'system-ui, "PingFang SC", "Microsoft YaHei", "Noto Sans CJK SC", sans-serif'],
  rounded: ['圆体', '"Yuanti SC", "YouYuan", "Hiragino Maru Gothic ProN", ui-rounded'],
  serif: ['宋体', '"Songti SC", "SimSun", "Noto Serif CJK SC", serif'],
  kai: ['楷体', '"Kaiti SC", STKaiti, KaiTi, "Noto Serif CJK SC", serif'],
  fangsong: ['仿宋', 'STFangsong, FangSong, "Songti SC", SimSun, serif'],
  brush: ['行书', '"Xingkai SC", STXingkai, "Kaiti SC", KaiTi, cursive'],
  hand: ['手写体', '"Hannotate SC", "HanziPen SC", "Segoe Print", "STXinwei", KaiTi, cursive'],
  black: ['黑体', '"Heiti SC", "Hiragino Sans GB", SimHei, "Microsoft YaHei"'],
  sans: ['西文无衬线', '"Avenir Next", "Segoe UI", "Helvetica Neue", Arial'],
  book: ['西文衬线', 'Baskerville, Georgia, "Times New Roman", "Songti SC", SimSun, serif'],
  mono: ['等宽', 'ui-monospace, Menlo, Consolas, "Noto Sans Mono CJK SC", monospace']
}
export const weights = { 300: '细体', 400: '常规', 500: '中等', 600: '半粗', 700: '粗体', 800: '特粗' }
const validFamily = name => typeof name === 'string' && name.trim() && name.length <= 200 && !/^[.@]|[\x00-\x1f\x7f]/.test(name)
const localName = id => typeof id === 'string' && id.startsWith('local:') && validFamily(id.slice(6)) ? id.slice(6) : ''
const preset = id => typeof id === 'string' && Object.prototype.hasOwnProperty.call(fonts, id)

export function lyricFamily(id) {
  const system = fonts.system[1]
  if (preset(id)) return id === 'system' ? system : fonts[id][1] + ', ' + system
  const name = localName(id)
  // Quote the entire family, including commas or quotes in its name.
  return name ? JSON.stringify(name) + ', ' + system : system
}

export function fontOptions(entries) {
  const options = new Map()
  if (!Array.isArray(entries)) return []
  for (const item of entries) {
    const family = typeof item?.family === 'string' ? item.family.trim() : ''
    if (!validFamily(family) || options.has(family)) continue
    const label = validFamily(item.label) ? item.label.trim() : family
    options.set(family, { id: 'local:' + family, family, label })
  }
  const collator = new Intl.Collator('zh-CN', { numeric: true })
  return [...options.values()].sort((a, b) => collator.compare(a.label, b.label))
}

export function lyricStyle(saved = {}) {
  return {
    size: clamp(number(saved?.size, 32), 16, 68),
    opacity: clamp(number(saved?.opacity, 12), 0, 95),
    color: /^#[\da-f]{6}$/i.test(saved?.color) ? saved.color : '#ffcf64',
    font: preset(saved?.font) || localName(saved?.font) ? saved.font : 'system',
    weight: Number.isFinite(saved?.weight) && weights[saved.weight] ? saved.weight : 600,
    spacing: clamp(number(saved?.spacing, 0.5), 0, 5),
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
