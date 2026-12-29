import { collectionKey, validLists } from './music-collection.js'
import { correctionsPrefix, validTiming } from './corrections.js'

const positions = 'playback-positions-v1'
const caption = 'caption-track:'
const delay = 'music-lyric-delay:'
const record = value => value && typeof value === 'object' && !Array.isArray(value)
const recognized = key => key === collectionKey || key === positions ||
  [correctionsPrefix, caption, delay].some(prefix => key.startsWith(prefix) && key.length > prefix.length)
const validTime = t => Number.isFinite(t) && t >= 0 && t <= 28800
function check(ok) {
  if (!ok) throw Error('备份中的媒体记录无效')
}

function checked(key, value) {
  check(recognized(key))
  if (key === collectionKey) return validLists(value)
  if (key === positions) {
    check(Array.isArray(value) && value.length <= 200)
    return value.map(row => {
      check(typeof row?.id === 'string' && row.id && Number.isFinite(row.time) && row.time >= 0)
      return { id: row.id, time: row.time }
    })
  }
  if (key.startsWith(correctionsPrefix)) {
    const parts = JSON.parse(key.slice(correctionsPrefix.length))
    check(Array.isArray(parts) && parts.length === 4 && ['audio', 'video'].includes(parts[0]) &&
      typeof parts[1] === 'string' && parts[1] && (parts[2] === null || Number.isInteger(parts[2])) &&
      (['ai', 'import'].includes(parts[3]) || Number.isInteger(parts[3])) && record(value))
    return Object.fromEntries(Object.entries(value).map(([index, patch]) => {
      check(/^\d{1,5}$/.test(index) && Number(index) < 30000 && validTime(patch?.start) &&
        typeof patch.before === 'string' && typeof patch.keepTranslation === 'boolean' &&
        typeof patch.text === 'string' && patch.text.trim() && patch.text.length <= 6000 &&
        typeof patch.zh === 'string' && patch.zh.length <= 6000)
      const { before, text, zh, start, keepTranslation } = patch
      const result = { before, text, zh, start, keepTranslation }
      if (patch.timing !== undefined) {
        check(validTiming(patch.timing) && validTime(patch.timing.originalEnd) && patch.timing.originalEnd > start)
        result.timing = { start: patch.timing.start, end: patch.timing.end, originalEnd: patch.timing.originalEnd }
      }
      return [index, result]
    }))
  }
  if (key.startsWith(caption)) check(value === null || (Number.isInteger(value) && value >= 0))
  if (key.startsWith(delay)) check(Number.isFinite(value) && Math.abs(value) <= 30)
  return value
}

// Only portable media preferences. Never include tasks, access grants or model settings.
export function profileSnapshot(storage = localStorage) {
  const values = Object.create(null)
  for (let i = 0; i < storage.length; i++) {
    const key = storage.key(i)
    if (recognized(key)) values[key] = checked(key, JSON.parse(storage.getItem(key)))
  }
  return values
}

function merge(key, current, incoming, replace) {
  if (key === collectionKey) {
    const lists = new Map(current.map(list => [list.name, list]))
    for (const list of incoming) {
      const old = lists.get(list.name)
      lists.set(list.name, old && !replace ? { name: list.name, paths: [...old.paths, ...list.paths] } : list)
    }
    return validLists([...lists.values()])
  }
  if (key === positions) {
    const [first, second] = replace ? [incoming, current] : [current, incoming]
    const ids = new Set(first.map(item => item.id))
    return [...first, ...second.filter(item => !ids.has(item.id))].slice(0, 200)
  }
  if (key.startsWith(correctionsPrefix)) return replace ? { ...current, ...incoming } : { ...incoming, ...current }
  return replace ? incoming : current
}

export function restorePreferences(values, replace, storage = localStorage) {
  check(record(values))
  const changes = []
  for (const [key, data] of Object.entries(values)) {
    const incoming = checked(key, data)
    const previous = storage.getItem(key)
    const value = previous === null ? incoming : merge(key, checked(key, JSON.parse(previous)), incoming, replace)
    const next = JSON.stringify(value)
    if (previous !== next) changes.push({ key, previous, next })
  }
  const written = []
  function rollback() {
    for (const { key, previous } of written.reverse()) {
      if (previous === null) storage.removeItem(key)
      else storage.setItem(key, previous)
    }
  }
  try {
    for (const change of changes) {
      storage.setItem(change.key, change.next)
      written.push(change)
    }
  } catch {
    rollback()
    throw Error('本地存储空间不足，无法恢复媒体记录')
  }
  return { count: changes.length, rollback }
}
