export const musicOptions = Symbol('musicOptions')
export const themes = {
  vinyl: '经典黑胶', neon: '霓虹 KTV', aurora: '极光', daylight: '清新白昼', album: '专辑原色', oled: '纯黑 OLED'
}
export const visualizers = { ring: '环形频谱', bars: '柱状频谱', wave: '实时波形', off: '关闭' }
export const orders = { sequence: '顺序播放', shuffle: '随机播放', single: '单曲循环', repeat: '列表循环' }
export function musicPreferences(saved) {
  const choice = (options, key) => Object.keys(options).includes(key) ? key : Object.keys(options)[0]
  return {
    theme: choice(themes, saved?.theme),
    visualizer: choice(visualizers, saved?.visualizer),
    order: choice(orders, saved?.order),
    motion: saved?.motion !== false,
    lowPower: saved?.lowPower === true,
    volume: Number.isFinite(saved?.volume) ? Math.min(1, Math.max(0, saved.volume)) : .8
  }
}

// A shuffle cycle visits each available track. Going back retraces actual
// choices, even when the library has been reordered or had items removed.
export function createPlayOrder(random = Math.random) {
  let history = [], remaining = [], expected
  return (paths, source, order, action) => {
    const index = paths.indexOf(source)
    if (index < 0) return -1
    const auto = action === 'ended'
    if (order !== 'shuffle' || expected !== source) {
      history = []
      remaining = []
    }
    if (order === 'shuffle') {
      const available = new Set(paths)
      history = history.filter(item => available.has(item))
      remaining = remaining.filter(item => available.has(item) && item !== source)
      if (action === 'previous' && history.length) {
        remaining.unshift(source)
        expected = history.pop()
      } else {
        if (!remaining.length) {
          remaining = paths.filter(path => path !== source)
          for (let i = remaining.length - 1; i > 0; i--) {
            const j = Math.floor(random() * (i + 1))
            const tmp = remaining[j]
            remaining[j] = remaining[i]
            remaining[i] = tmp
          }
        }
        history.push(source)
        if (history.length > paths.length) history.shift()
        expected = remaining.shift() ?? source
      }
      return paths.indexOf(expected)
    }
    expected = undefined
    if (auto && order === 'single') return index
    if (auto && order === 'sequence' && index === paths.length - 1) return -1
    return (index + (action === 'previous' ? -1 : 1) + paths.length) % paths.length
  }
}

// Choose the most prominent chromatic hue, ignoring transparent pixels,
// neutral letterboxing and near-white highlights.
export function coverHue(pixels) {
  const weights = new Float32Array(36)
  for (let i = 0; i + 3 < pixels.length; i += 4) {
    if (pixels[i + 3] < 128) continue
    const r = pixels[i], g = pixels[i + 1], b = pixels[i + 2]
    const high = Math.max(r, g, b), range = high - Math.min(r, g, b)
    if (range < 22 || high < 45) continue
    const hue = high === r ? (g - b) / range : high === g ? 2 + (b - r) / range : 4 + (r - g) / range
    weights[Math.round((hue + 6) * 6) % 36] += range
  }
  const best = Math.max(...weights)
  return best ? weights.indexOf(best) * 10 : 28
}
