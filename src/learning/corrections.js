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
  if (changes) patches[index] = correction(row, data.language, changes.text, changes.zh)
  else delete patches[index]
  if (Object.keys(patches).length) storage.setItem(key, JSON.stringify(patches))
  else storage.removeItem(key)
  return applyCorrections(original, patches)
}
