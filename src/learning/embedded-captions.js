import { normalizeCues, parseSubtitleFile } from './subtitle-file.js'
import { normalizeTranscript, sourceLanguage } from './video-transcript.js'

// Version 1 imports carry text but no translation state. Never use a missing
// status to decide whether an existing Chinese line should be replaced.
export function captionTranscript(data) {
  const segments = data.segments.map(row => {
    const chinese = sourceLanguage(row.language || data.language) === 'zh' && !row.en
    const zh = row.zh?.trim() || (chinese ? row.text : '')
    const done = !!zh || !/\p{L}/u.test(row.text)
    return { ...row, zh, translationStatus: done ? 'translated' : row.translationStatus === 'error' ? 'error' : 'pending' }
  })
  return normalizeTranscript({ ...data, version: 3, segments,
    partial: segments.some(s => s.translationStatus !== 'translated') })
}

const languages = { eng: 'en', jpn: 'ja', kor: 'ko', fra: 'fr', fre: 'fr', ger: 'de', deu: 'de',
  spa: 'es', rus: 'ru', ita: 'it', por: 'pt', zho: 'zh', chi: 'zh', cmn: 'zh', yue: 'zh' }

function unpack(track) {
  const code = track.language?.toLowerCase().split(/[-_]/)[0]
  const hint = languages[code] || (/^[a-z]{2,3}$/.test(code) && code !== 'und' ? code : '')
  const cues = track.cues.map(({ start, end, text }) => ({
    start, end, lines: text.split('\n').map(line => line.trim()).filter(Boolean)
  }))
  const data = normalizeCues(cues)
  // A tagged Japanese stream can contain entire cues written only in Kanji.
  if (hint === 'ja' && !data.segments.some(s => s.zh && s.text !== s.zh)) {
    for (const row of data.segments) { row.en = ''; row.zh = '' }
    data.language = 'ja'
  } else if (data.language === 'en' && hint && hint !== 'zh') {
    data.language = hint
    if (hint !== 'en') for (const row of data.segments) row.en = ''
  }
  data.origin = 'embedded'
  const name = [track.title, track.language].filter(Boolean).join(' · ') || data.language
  const bilingual = data.segments.some(s => s.zh && s.text !== s.zh)
  return { id: (track.index + 1) * 100, label: '轨道 ' + (track.index + 1) + ' · ' + name,
    bilingual, data: captionTranscript(data) }
}

// Match by overlapping time, never by line number. Leave uncertain cues
// untranslated for the normal per-sentence translation queue.
function pair(source, chinese) {
  const companion = chinese.data.segments
  let cursor = 0, matched = 0
  const segments = source.data.segments.map(row => {
    if (row.zh) return row
    while (cursor < companion.length && companion[cursor].end <= row.start) cursor++
    const lines = []
    for (let i = cursor; i < companion.length && companion[i].start < row.end; i++) {
      const other = companion[i]
      const overlap = Math.min(other.end, row.end) - Math.max(other.start, row.start)
      if (other.zh && overlap >= 0.6 * Math.max(row.end - row.start, other.end - other.start)) lines.push(other.zh)
    }
    if (!lines.length) return row
    matched++
    return { ...row, zh: lines.join('\n') }
  })
  if (!matched || matched < source.data.segments.length * 0.5) return null
  return { id: source.id + chinese.id / 100, label: source.label + ' + 中文轨道 ' + chinese.id / 100,
    bilingual: true, data: captionTranscript({ ...source.data, segments }) }
}

export function captionChoices(tracks, companions = []) {
  const choices = tracks.map(unpack)
  const zh = choices.filter(c => c.data.language === 'zh').sort((a, b) => b.data.segments.length - a.data.segments.length)[0]
  if (zh) {
    for (const choice of [...choices]) {
      if (choice.data.language === 'zh' || choice.bilingual) continue
      const combined = pair(choice, zh)
      if (combined) choices.push(combined)
    }
  }
  // Prefer full dialogue over a short signs-only stream.
  const longest = Math.max(0, ...choices.map(c => c.data.segments.length))
  function rank(c) {
    const coverage = c.data.segments.length / longest
    return coverage + (coverage < 0.4 ? 0 : c.bilingual ? 3 : c.data.language === 'zh' ? 1 : 0)
  }
  choices.sort((a, b) => rank(b) - rank(a))
  // Reserve a separate ID range for attachments from older private libraries.
  for (const [i, track] of companions.entries()) {
    try {
      const data = captionTranscript(parseSubtitleFile(track.text))
      choices.push({ id: 1000000 + i, label: track.name, data,
        bilingual: data.segments.some(s => s.zh && s.text !== s.zh) })
    } catch { /* Ignore unreadable legacy tracks individually. */ }
  }
  return choices
}
