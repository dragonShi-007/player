import { sourceLanguage } from './video-transcript.js'
export const correctionsPrefix = 'corrections-v1:'
export function correctionKey(item, track, generated) {
  const id = item.kind === 'audio' ? item.source : item.entry?.id || item.positionKey
  if (!id) return null
  return correctionsPrefix + JSON.stringify([item.kind, id, track, item.embedded ?? (generated ? 'ai' : 'import')])
}
export function isChinese(row, language) {
  return !row.en && (sourceLanguage(row.language || language) === 'zh' || (row.text === row.zh && !!row.zh))
}
export function correction(row, language, original, translation) {
  const text = original.trim()
  if (!text || text.length > 6000 || translation.length > 6000) throw Error('原文不能为空，每栏最多 6000 个字符')
  const zh = isChinese(row, language) ? text : translation.trim()
  return { start: row.start, before: row.text, text, zh, keepTranslation: zh === row.zh }
}
export function validTiming(timing) {
  return Number.isFinite(timing?.start) && Number.isFinite(timing.end) &&
    timing.start >= 0 && timing.end <= 28800 && Math.round(timing.start * 1000) < Math.round(timing.end * 1000)
}

function applyTimings(segments, original, patches) {
  const times = segments.map((row, i) => {
    const timing = patches[row.id]?.timing
    return row.unedited && validTiming(timing) && timing.originalEnd === original[i].end ? timing : original[i]
  })
  // A re-import or backup merge can change a neighbour. Restore only conflicting
  // ranges so binary searches, click-to-seek and SRT export stay chronological.
  for (let i = 1; i < times.length; i++) {
    if (times[i - 1].end <= times[i].start ||
        (times[i - 1] === original[i - 1] && times[i] === original[i])) continue
    times[i - 1] = original[i - 1]
    times[i] = original[i]
    i = Math.max(0, i - 2)
  }
  for (let i = 0; i < times.length; i++) {
    if (times[i] === original[i]) continue
    const { start, end } = times[i]
    const row = segments[i]
    const scale = (end - start) / (row.end - row.start)
    const adjust = t => Math.min(end, Math.max(start, start + (t - row.start) * scale))
    const words = row.words.map(word => ({ ...word, start: adjust(word.start), end: adjust(word.end) }))
    segments[i] = { ...row, start, end, words }
  }
}

export function applyCorrections(data, patches) {
  if (!patches || data.processing) return data
  let changed = false
  const segments = data.segments.map(row => {
    const patch = patches?.[row.id]
    if (!patch || patch.start !== row.start || patch.before !== row.text ||
        typeof patch.text !== 'string' || typeof patch.zh !== 'string' ||
        !patch.text.trim() || patch.text.length > 6000 || patch.zh.length > 6000) return row
    changed = true
    const zh = patch.keepTranslation ? row.zh : patch.zh
    const status = zh ? 'translated' : row.translationStatus
    return { ...row, text: patch.text, en: row.en ? patch.text : '', zh,
      words: patch.text === row.text ? row.words : [], translationStatus: status,
      translationError: zh ? '' : row.translationError, unedited: row }
  })
  if (!changed) return data
  applyTimings(segments, data.segments, patches)
  const failed = segments.filter(s => s.translationStatus === 'error').length
  const translated = segments.filter(s => !s.translationStatus || s.translationStatus === 'translated').length
  return { ...data, segments, counts: { total: segments.length, translated, failed }, partial: translated < segments.length }
}
export function revise(data, index, key, changes, storage) {
  const segments = data.segments.map(row => row.unedited ?? row)
  const translated = segments.filter(s => !s.translationStatus || s.translationStatus === 'translated').length
  const failed = segments.filter(s => s.translationStatus === 'error').length
  const original = { ...data, segments, partial: translated < segments.length, counts: { total: segments.length, translated, failed } }
  const patches = JSON.parse(storage.getItem(key) || '{}')
  const row = original.segments[index]
  const start = changes ? changes.start ?? data.segments[index].start : row.start
  const end = changes ? changes.end ?? data.segments[index].end : row.end
  if (start < (data.segments[index - 1]?.end ?? 0) || end > (data.segments[index + 1]?.start ?? 28800)) {
    throw Error('与相邻句时间重叠，请先调整相邻句的起止时间')
  }
  if (changes) {
    const patch = correction(row, data.language, changes.text, changes.zh)
    if (start !== row.start || end !== row.end) {
      if (!validTiming({ start, end })) throw Error('结束时间须晚于开始时间，范围为 0 到 8 小时')
      patch.timing = { start, end, originalEnd: row.end }
    }
    patches[index] = patch
  } else delete patches[index]
  if (Object.keys(patches).length) storage.setItem(key, JSON.stringify(patches))
  else storage.removeItem(key)
  return applyCorrections(original, patches)
}
