import { normalizeTranscript } from './video-transcript.js'
import { parseSubtitleFile } from './subtitle-file.js'

const maximumDuration = 8 * 60 * 60

function lrcTime(minutes, seconds, fraction) {
  const decimal = fraction ? Number(`0.${fraction}`) : 0
  return Number(minutes) * 60 + Number(seconds) + decimal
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
    for (const [, minutes, seconds, fraction = ''] of timestamps) {
      entries.push({ start: Math.max(0, lrcTime(minutes, seconds, fraction) + offset), text: lyric })
    }
  }
  entries.sort((left, right) => left.start - right.start)
  const merged = []
  for (const entry of entries) {
    const previous = merged[merged.length - 1]
    if (previous?.start === entry.start) previous.text = `${previous.text}\n${entry.text}`
    else merged.push(entry)
  }
  if (!merged.length || merged.some(entry => entry.start >= maximumDuration)) {
    throw new Error('没有找到有效的 LRC 歌词时间轴')
  }
  if (Number.isFinite(duration) && duration > 0 && merged[merged.length - 1].start > duration + 3) {
    throw new Error('LRC 歌词时间超出音频时长，无法可靠同步')
  }

  const chinese = line => /\p{Script=Han}/u.test(line)
  const segments = merged.map((entry, index) => {
    const next = merged[index + 1]
    const lastEnd = Math.min(duration || Infinity, entry.start + 8)
    const end = next?.start ?? Math.min(maximumDuration, Math.max(entry.start + 0.1, lastEnd))
    const lines = entry.text.split('\n')
    return {
      start: entry.start,
      end,
      text: entry.text,
      en: lines.filter(line => !chinese(line)).join('\n'),
      zh: lines.filter(chinese).join('\n')
    }
  })
  return normalizeTranscript({ language: /\p{Script=Han}/u.test(merged[0].text) ? 'zh' : 'en', segments })
}
