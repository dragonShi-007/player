import { lastStartedIndex, wordParts } from './video-transcript.js'

export const lyricModes = {
  classic: '经典整句', ktv: 'KTV 逐字', alternate: '双行交替',
  immersive: '沉浸', simple: '极简', bilingual: '双语学习'
}
export const validMode = mode => Object.keys(lyricModes).includes(mode) ? mode : 'ktv'
export const limitOffset = value => Number.isFinite(value) ? Math.round(Math.max(-30, Math.min(30, value)) * 10) / 10 : 0

// Keep the current pair on screen until the next line starts. Before
// the first timestamp, show a preview without advancing any word timing.
export function displayLyricIndex(rows, time) {
  if (!rows.length || !Number.isFinite(time)) return -1
  return Math.max(0, lastStartedIndex(rows, time))
}

// Bound the extrapolation between LibVLC samples. Stalled playback must
// never leave the lyrics running on the wall clock.
export function lyricTime(sample, elapsedMs, playing, delay) {
  return sample + (playing ? Math.min(0.35, Math.max(0, elapsedMs / 1000)) : 0) - delay
}

export function karaokeParts(row, source, language) {
  if (!row?.words?.length || source !== row.text) return []
  const parts = wordParts(row, 'text')
  if (!parts.some(part => part.start !== undefined)) return []
  // Only subdivide the timestamp of a multi-character Chinese token.
  // Preserve the recognizer's own boundaries in Japanese and Korean.
  if (!/^(zh|cmn|yue|mixed)(-|_|$)/.test(row.language || language)) return parts
  return parts.flatMap(part => {
    if (part.start === undefined || !/\p{Script=Han}/u.test(part.text)) return part
    const units = part.text.match(/\p{Script=Han}|[^\p{Script=Han}\p{P}\s]+|[\p{P}\s]+/gu)
    const count = units.filter(unit => /[\p{L}\p{N}]/u.test(unit)).length
    if (count < 2) return part
    let index = 0
    const at = i => part.start + (part.end - part.start) * i / count
    return units.map(text => /[\p{L}\p{N}]/u.test(text)
      ? { text, start: at(index), end: at(++index) } : { text })
  })
}

export function sungPercent(part, time) {
  return Math.max(0, Math.min(100, 100 * (time - part.start) / (part.end - part.start)))
}
