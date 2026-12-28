import { normalizeCues, parseSubtitleFile } from './subtitle-file.js'

const maximumDuration = 8 * 60 * 60

function lrcTime(minutes, seconds, fraction) {
  const decimal = fraction ? Number(`0.${fraction}`) : 0
  return Number(minutes) * 60 + Number(seconds) + decimal
}

// Enhanced LRC tags mark word starts. Keep the optional final time tag
// as the last word's end, without including timestamps in exported text.
function parseLine(raw, offset) {
  const tags = [...raw.matchAll(/<(\d{1,3}):([0-5]\d)(?:[.:](\d{1,3}))?>/g)]
  if (!tags.length) return { text: raw, words: [] }
  const times = tags.map(([, m, s, f]) => lrcTime(m, s, f) + offset)
  const words = []
  let text = raw.slice(0, tags[0].index)
  for (const [i, tag] of tags.entries()) {
    const part = raw.slice(tag.index + tag[0].length, tags[i + 1]?.index)
    text += part
    if (part.trim()) words.push({ text: part.trim(), start: times[i], end: times[i + 1] })
  }
  return { text: text.trim(), words }
}

export function parseMusicLyrics(content, extension, duration = 0) {
  const suffix = extension.replace(/^\./, '').toLowerCase()
  if (suffix !== 'lrc') return parseSubtitleFile(content)

  const text = content.replace(/^\uFEFF/, '').replace(/\r\n?/g, '\n')
  const offset = Number(text.match(/^\[offset:([+-]?\d+)\]/im)?.[1] || 0) / 1000
  const entries = []
  for (const line of text.split('\n')) {
    const timestamps = [...line.matchAll(/\[(\d{1,3}):([0-5]\d)(?:[.:](\d{1,3}))?\]/g)]
    const lyric = line.replace(/\[[^\]]*\]/g, '').trim()
    if (!timestamps.length || !lyric) continue
    const first = lrcTime(...timestamps[0].slice(1)) + offset
    for (const [, minutes, seconds, fraction = ''] of timestamps) {
      const start = lrcTime(minutes, seconds, fraction) + offset
      const parsed = parseLine(lyric, offset + (start - first))
      if (parsed.text) entries.push({ start: Math.max(0, start), lines: [parsed] })
    }
  }
  entries.sort((left, right) => left.start - right.start)
  const merged = []
  for (const entry of entries) {
    const previous = merged[merged.length - 1]
    if (previous?.start === entry.start) previous.lines.push(...entry.lines)
    else merged.push(entry)
  }
  if (!merged.length || merged.some(entry => entry.start >= maximumDuration)) {
    throw new Error('没有找到有效的 LRC 歌词时间轴')
  }
  if (Number.isFinite(duration) && duration > 0 && merged[merged.length - 1].start > duration + 3) {
    throw new Error('LRC 歌词时间超出音频时长，无法可靠同步')
  }

  const cues = merged.map((entry, index) => {
    const next = merged[index + 1]
    const lastEnd = Math.min(duration || Infinity, entry.lines.reduce((end, line) => {
      const last = line.words[line.words.length - 1]
      return Math.max(end, last?.end ?? (last ? last.start + 1 : 0))
    }, entry.start + 8))
    const end = next?.start ?? Math.min(maximumDuration, Math.max(entry.start + 0.1, lastEnd))
    return { start: entry.start, end, lines: entry.lines.map(line => line.text) }
  })
  const result = normalizeCues(cues, '\n')
  for (const [i, row] of result.segments.entries()) {
    const source = merged[i].lines.find(line => line.text === row.text)
    for (const word of source?.words.slice(0, 2000) || []) {
      const start = Math.max(row.start, word.start)
      const end = Math.min(row.end, word.end ?? row.end)
      if (end > start && start >= (row.words[row.words.length - 1]?.end ?? row.start)) row.words.push({ ...word, start, end })
    }
  }
  return result
}
