import { normalizeTranscript, sourceLanguage, timedIndex } from './video-transcript.js'

export const subtitleLimit = 16 * 1024 * 1024
const invalid = '字幕格式无效，请选择 UTF-8 编码的 SRT、WebVTT 或字幕全文 JSON 文件'

export function seconds(value) {
  const match = /^(?:(\d{1,2}):)?([0-5]\d):([0-5]\d)[,.](\d{1,3})$/.exec(value)
  if (!match) throw new Error(`无法识别字幕时间：${value.slice(0, 32)}`)
  const [, hours = 0, minutes, secs, millis] = match
  return Number(hours) * 3600 + Number(minutes) * 60 + Number(secs) + Number(millis.padEnd(3, '0')) / 1000
}

function plainText(line) {
  return line.replace(/<\/?(?:[ibu]|font|c|v|lang|ruby|rt)\b[^>]*>|<\d[\d:.]*>/gi, '')
    .replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&nbsp;/g, ' ').replace(/&amp;/g, '&').trim()
}

function script(line) {
  // Kana and Hangul take precedence over Han in mixed-script lines.
  if (/[\p{Script=Hiragana}\p{Script=Katakana}]/u.test(line)) return 'ja'
  if (/\p{Script=Hangul}/u.test(line)) return 'ko'
  if (/\p{Script=Han}/u.test(line)) return 'zh'
  return 'en'
}

// Plain subtitle files have no reliable language metadata. Use evidence from
// the whole file, including the order of bilingual lines around Kanji-only cues.
export function normalizeCues(cues, separator = ' ') {
  const counts = { ja: 0, ko: 0, en: 0 }
  const order = { ja: 0, ko: 0 }
  for (const { lines } of cues) {
    const tags = lines.map(script)
    for (const tag of tags) if (tag !== 'zh') counts[tag]++
    if (tags.length === 2 && tags.includes('zh')) {
      const source = tags.find(tag => tag === 'ja' || tag === 'ko')
      if (source) order[source] += tags[0] === source ? 1 : -1
    }
  }
  const language = counts.ja || counts.ko ? (counts.ja >= counts.ko ? 'ja' : 'ko') : counts.en ? 'en' : 'zh'
  const segments = cues.map(({ start, end, lines }) => {
    const tags = lines.map(script)
    if (order[language] && lines.length === 2 && tags.every(tag => tag === 'zh')) {
      tags[order[language] > 0 ? 0 : 1] = language
    }
    const source = lines.filter((_, i) => tags[i] !== 'zh').join(separator)
    const zh = lines.filter((_, i) => tags[i] === 'zh').join('\n')
    return { start, end, text: source || zh, en: language === 'en' ? source : '', zh }
  })
  return normalizeTranscript({ language, segments })
}

export function parseSubtitleFile(content) {
  const text = content.replace(/^\uFEFF/, '').replace(/\r\n?/g, '\n').trim()
  if (text.startsWith('{')) {
    let data
    try { data = JSON.parse(text) } catch { throw new Error(invalid) }
    const transcript = normalizeTranscript({ ...data, processing: false })
    if (!transcript.segments.length) throw new Error('字幕文件中没有可显示的句子')
    return transcript
  }
  const cues = []
  for (const block of text.split(/\n[ \t]*\n+/)) {
    if (/^(?:WEBVTT|NOTE|STYLE|REGION)(?:\s|$)/.test(block)) continue
    const lines = block.trim().split('\n')
    if (!lines[0].includes('-->')) lines.shift()
    const match = /^(\S+)\s+-->\s+(\S+)/.exec(lines.shift()?.trim() || '')
    if (!match) throw new Error(invalid)
    const start = seconds(match[1]), end = seconds(match[2])
    const words = lines.map(plainText).filter(Boolean)
    if (!words.length) continue
    if (start >= end) throw new Error('字幕结束时间应晚于开始时间')
    const previous = cues[cues.length - 1]
    if (previous && previous.start === start && previous.end === end) {
      previous.lines.push(...words)
    } else {
      cues.push({ start, end, lines: words })
    }
  }
  if (!cues.length) throw new Error(invalid)
  return normalizeCues(cues)
}

export function captionLinesAt(transcript, time, mode = 'bilingual') {
  if (!transcript) return []
  const { segments, language } = transcript
  return captionLines(segments[timedIndex(segments, time)], mode, language)
}

export function captionLines(row, mode, language) {
  if (!row || mode === 'off') return []
  // Imported bilingual LRC/SRT can already include both lines in text.
  const source = language && !sourceLanguage(language) && language !== 'bilingual'
    ? row.text || row.en
    : row.en || row.text
  if (mode === 'original') return [source || row.text].filter(Boolean)
  if (mode !== 'bilingual') return row[mode] ? [row[mode]] : []
  return [...new Set([source, row.zh].filter(Boolean))]
}

export function lyricLines(row, language) {
  return captionLines(row, 'bilingual', language)
}

export function timestamp(seconds) {
  const millis = Math.round(seconds * 1000)
  const pad = value => String(value).padStart(2, '0')
  return `${pad(Math.floor(millis / 3600000))}:${pad(Math.floor(millis / 60000) % 60)}:${pad(Math.floor(millis / 1000) % 60)},${String(millis % 1000).padStart(3, '0')}`
}

export function exportSrt(transcript) {
  return transcript.segments.map((row, index) => {
    const lines = captionLines(row, 'bilingual', transcript.language)
    return `${index + 1}\n${timestamp(row.start)} --> ${timestamp(row.end)}\n${lines.join('\n') || row.text}\n`
  }).join('\n')
}
