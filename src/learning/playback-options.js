import { fonts } from './lyric-window.js'

export const playbackOptions = Symbol('playbackOptions')
export const frequencies = [60,170,310,600,1000,3000,6000,12000,14000,16000]
export const presets = {
  平直: [0,0,0,0,0,0,0,0,0,0],
  人声: [-3,-2,0,2,3,4,2,1,0,-1],
  低音: [6,4,2,1,0,0,0,0,0,0],
  摇滚: [4,3,1,-2,-2,1,3,4,4,3],
  古典: [2,1,0,0,0,1,1,2,2,1]
}
const within = (n, low, high, fallback) => Number.isFinite(n) ? Math.min(high, Math.max(low, n)) : fallback
const color = (s, fallback) => /^#[0-9a-f]{6}$/i.test(s) ? s : fallback
export function playbackPreferences(value) {
  const saved = value || {}
  return {
    bands: frequencies.map((_,i) => within(saved.bands?.[i], -12, 12, 0)),
    videoEngine: ['system','mpv'].includes(saved.videoEngine) ? saved.videoEngine : 'auto',
    videoOrder: ['off','all'].includes(saved.videoOrder) ? saved.videoOrder : 'series',
    fullGain: saved.fullGain === true,
    normalize: saved.normalize === true,
    transition: ['gapless','fade'].includes(saved.transition) ? saved.transition : 'off',
    seconds: within(saved.seconds, 1, 8, 3),
    font: Object.keys(fonts).includes(saved.font) ? saved.font : 'system',
    scale: within(saved.scale, 70, 180, 100),
    bottom: within(saved.bottom, 2, 72, 6),
    color: color(saved.color,'#ffffff'),
    background: color(saved.background,'#050507'),
    opacity: within(saved.opacity,0,100,68)
  }
}
export function captionStyle(settings) {
  return { fontFamily: fonts[settings.font][1], color: settings.color, bottom: settings.bottom + '%',
    '--caption-scale': settings.scale / 100,
    '--caption-background': settings.background + Math.round(settings.opacity * 2.55).toString(16).padStart(2,'0') }
}
export function handoff(options, duration, current, warmupMs = 140) {
  if (options.transition === 'off' || duration < 2 || !Number.isFinite(current) || current >= duration) return null
  const fade = options.transition === 'fade' ? Math.min(duration / 3, options.seconds) : 0
  const wait = (duration - current - (fade || warmupMs / 1000)) * 1000
  if (wait > 650) return null
  return { wait: Math.max(0,wait), fadeMs: Math.round(Math.min(duration - current, fade) * 1000) }
}
export function loopPoints(points, time, which) {
  const [a] = points
  if (which === 'clear') return []
  if (which === 'a') return [time]
  if (a == null || time < a + .25) throw Error('请先设置 A 点，B 点至少晚 0.25 秒')
  return [a,time]
}
