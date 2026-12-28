export function normalizeTranscript(value) {
  if (!value || typeof value.language !== 'string' || !Array.isArray(value.segments) || value.segments.length > 30000) throw new Error('字幕全文格式无效，请重新生成字幕')
  let previousEnd = 0
  const segments = value.segments.map((row, id) => {
    if (!row || !Number.isFinite(row.start) || !Number.isFinite(row.end) || row.start < previousEnd || row.end <= row.start || row.end > 28800 ||
      !['text', 'en', 'zh'].every(key => typeof row[key] === 'string' && row[key].length <= 6000)) throw new Error('字幕文字或时间轴无效，请重新生成字幕')
    previousEnd = row.end
    let wordEnd = row.start
    const words = (Array.isArray(row.words) ? row.words.slice(0, 2000) : []).flatMap(word => {
      if (!word || typeof word.text !== 'string' || !word.text.trim() || !Number.isFinite(word.start) || !Number.isFinite(word.end) ||
        word.start < wordEnd || word.end <= word.start || word.end > row.end) return []
      wordEnd = word.end
      return [{ text: word.text, start: word.start, end: word.end }]
    })
    const translationStatus = value.version >= 3 && ['pending', 'translating', 'translated', 'error'].includes(row.translationStatus) ? row.translationStatus : 'translated'
    return { id, start: row.start, end: row.end, text: row.text, en: row.en, zh: row.zh, words,
      ...(value.language === 'mixed' && typeof row.language === 'string' && /^[a-z]{2,3}$/.test(row.language) ? { language: row.language } : {}),
      ...(value.version >= 3 ? { translationStatus, translationError: typeof row.translationError === 'string' ? row.translationError.slice(0, 1500) : '' } : {}) }
  })
  return { version: value.version || 1, ...(value.origin === 'embedded' || value.origin === 'ocr' ? { origin: value.origin } : {}), language: value.language, segments,
    partial: value.partial === true, processing: value.processing === true,
    counts: { total: segments.length, translated: segments.filter(row => !row.translationStatus || row.translationStatus === 'translated').length,
      failed: segments.filter(row => row.translationStatus === 'error').length } }
}

export const sourceLanguage = language => /^en(?:[-_]|$)/i.test(language) ? 'en' : /^(zh|cmn|yue)(?:[-_]|$)/i.test(language) ? 'zh' : null

// Recognition is append-only. A missing, duplicate or late event must never
// move a sentence to a different ID before translations start arriving.
export function appendRecognition(transcript, recognition) {
  const row = recognition?.segment
  if (!transcript?.recognizing || !transcript.processing || !row || recognition.language !== transcript.language ||
      row.id !== transcript.segments.length || row.id >= 30000 || row.start < (transcript.segments[row.id - 1]?.end ?? 0) ||
      typeof row.text !== 'string' || !row.text.trim()) return false
  const source = sourceLanguage(transcript.language === 'mixed' ? row.language : transcript.language)
  const chinese = source === 'zh'
  const [normalized] = normalizeTranscript({
    version: 3, language: transcript.language,
    segments: [{ ...row, en: source === 'en' ? row.text : '', zh: chinese ? row.text : '',
      translationStatus: chinese ? 'translated' : 'pending', translationError: '' }]
  }).segments
  normalized.id = row.id
  transcript.segments.push(normalized)
  transcript.counts.total++
  if (chinese) transcript.counts.translated++
  return true
}

// A live update can only replace the translation fields, never the source or its timing.
export function applyTranslation(transcript, update) {
  if (!transcript?.processing || transcript.recognizing || !Number.isInteger(update?.id)) return false
  const row = transcript.segments[update.id]
  if (!row || row.id !== update.id || sourceLanguage(row.language || transcript.language) === 'zh' ||
      !['translated', 'error'].includes(update.translationStatus) ||
      typeof update.zh !== 'string' || update.zh.length > 6000 || (update.translationStatus === 'translated' && !update.zh.trim())) return false
  const { translationStatus, zh } = update
  const translationError = typeof update.translationError === 'string' ? update.translationError.slice(0, 1500) : ''
  const counts = transcript.counts
  if (row.translationStatus === 'translated') counts.translated--
  if (row.translationStatus === 'error') counts.failed--
  if (translationStatus === 'translated') counts.translated++
  else counts.failed++
  transcript.segments[row.id] = { ...row, zh, translationStatus, translationError }
  return true
}

// Last item that has begun, including during the silence after its end.
export function lastStartedIndex(items, time) {
  if (!Number.isFinite(time)) return -1
  let left = 0, right = items.length - 1, found = -1
  while (left <= right) {
    const middle = (left + right) >>> 1
    if (items[middle].start <= time) { found = middle; left = middle + 1 } else right = middle - 1
  }
  return found
}

// Word highlighting and video captions still require an actual timed interval.
export function timedIndex(items, time) {
  const found = lastStartedIndex(items, time)
  return found >= 0 && time < items[found].end ? found : -1
}

export function wordParts(row, language) {
  const text = row[language] || row.text
  // Only source-language text can use the recognized word timestamps.
  if (text !== row.text || !row.words.length) return [{ text }]
  let cursor = 0
  const parts = []
  for (const word of row.words) {
    const token = word.text.trim()
    const index = text.indexOf(token, cursor)
    if (index < 0) continue
    if (index > cursor) parts.push({ text: text.slice(cursor, index) })
    parts.push({ text: token, start: word.start, end: word.end })
    cursor = index + token.length
  }
  if (cursor < text.length) parts.push({ text: text.slice(cursor) })
  // Chinese ASR can return character units. Merge only whole aligned units into lexical words.
  if (language === 'zh' && typeof Intl.Segmenter === 'function') {
    const ranges = [...new Intl.Segmenter('zh', { granularity: 'word' }).segment(text)]
    const merged = []
    let offset = 0, index = 0
    for (const range of ranges) {
      if (range.index !== offset) break
      let end = offset, next = index
      while (next < parts.length && end < range.index + range.segment.length) end += parts[next++].text.length
      if (end !== range.index + range.segment.length) return [...merged, ...parts.slice(index)]
      const group = parts.slice(index, next)
      const timed = group.filter(part => part.start !== undefined)
      merged.push({ text: range.segment, ...(timed.length ? { start: timed[0].start, end: timed[timed.length - 1].end } : {}) })
      offset = end; index = next
    }
    if (offset === text.length) return merged
  }
  return parts
}

export function learningTime(seconds) {
  const total = Math.max(0, Math.floor(seconds))
  return `${Math.floor(total / 60)}:${String(total % 60).padStart(2, '0')}`
}
