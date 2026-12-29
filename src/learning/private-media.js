import { correctionsPrefix, applyCorrections } from './corrections.js'
import { normalizeTranscript, timedIndex } from './video-transcript.js'
import { captionChoices } from './embedded-captions.js'
import { captionLines, parseSubtitleFile } from './subtitle-file.js'

const history = 'playback-positions-v1'

export function canTryPrivateSource(item) {
  return /\.(mp4|m4v|mov|webm|mkv)$/i.test(item?.path || item?.name || '')
}

// Only a decode failure can trigger a second attempt. A lock invalidates the
// ticket and disposes of the staged files on the native side.
export async function preparePrivateVideo({ direct, stage, playable, locked, discard }) {
  let route = null
  try {
    for (const transcode of direct ? [false, true] : [true]) {
      if (locked()) return null
      route = await stage({ transcode, retry:route })
      if (locked()) return null
      const ok = await playable(route)
      if (locked()) return null
      if (ok) return route
    }
    throw Error('转码后仍无法播放，原文件已保留。')
  } catch (error) {
    if (route && !locked()) await discard(route).catch(() => {})
    throw error
  }
}

// A private item never gets a regular media session. Collect existing local
// edits by library ID, then discard just those records after a verified move.
export function privateRecords(item, storage = localStorage) {
  const edits = { patches: {}, caption: null }
  const keys = []
  if (!item) return { edits, forget() {} }
  const caption = item.id ? 'caption-track:' + item.id : null
  for (let i = 0; i < storage.length; i++) {
    const key = storage.key(i)
    if (key === caption) {
      edits.caption = JSON.parse(storage.getItem(key))
      keys.push(key)
    }
    if (!key.startsWith(correctionsPrefix)) continue
    const [kind, id, track, origin] = JSON.parse(key.slice(correctionsPrefix.length))
    if (kind !== 'video' || !id || (id !== item.id && id !== item.positionKey)) continue
    edits.patches[JSON.stringify([track, origin])] = JSON.parse(storage.getItem(key))
    keys.push(key)
  }
  const rows = JSON.parse(storage.getItem(history) || '[]')
  edits.position = rows.find(row => row.id === item.positionKey)?.time
  return { edits, forget() {
    for (const key of keys) storage.removeItem(key)
    const current = JSON.parse(storage.getItem(history) || '[]')
    storage.setItem(history, JSON.stringify(current.filter(row => row.id !== item.positionKey)))
  } }
}

export function restorePrivateRecords(item, edits, storage = localStorage) {
  if (!item?.id || !edits) return
  if (edits.caption != null) storage.setItem('caption-track:' + item.id, JSON.stringify(edits.caption))
  for (const [pair, patch] of Object.entries(edits.patches || {})) {
    const [track, origin] = JSON.parse(pair)
    const key = correctionsPrefix + JSON.stringify(['video', item.id, track, origin])
    storage.setItem(key, JSON.stringify(patch))
  }
}

export function validateAttachments(review, count) {
  try {
    if (!review.id || !count || review.tracks.length !== count) throw Error()
    for (const text of review.tracks) parseSubtitleFile(text)
  } catch {
    throw Error('有字幕无法解析，原文件已保留。请检查格式和时间轴后重试。')
  }
  return review.id
}

export function privateCaptions(records, track) {
  if (!records) return []
  const { caption, patches } = records.edits || {}
  const base = 'subtitles-' + track
  const options = []
  function add(name, origin, data, audio = track) {
    if (!data?.segments?.length) return
    try {
      const clean = normalizeTranscript(data)
      const source = audio === track ? origin : origin.includes('.imported.') ? 'import' : 'ai'
      const patch = patches?.[JSON.stringify([audio, source])]
      options.push({ name, origin, data: applyCorrections(clean, patch) })
    } catch { /* A malformed old track must not block video playback. */ }
  }
  add('识别字幕', 'ai', records[base + '.jsonl'])
  add('导入字幕', 'import', records[base + '.imported.jsonl'])
  try {
    for (const choice of captionChoices(records['embedded.json']?.tracks || [], records['companions.json'])) {
      add(choice.label, choice.id, records['captions-' + choice.id + '.jsonl'] || choice.data)
    }
  } catch {}
  for (const key of Object.keys(records)) {
    const other = /^subtitles-(\d+)(\.imported)?\.jsonl$/.exec(key)
    if (other && Number(other[1]) !== track) {
      const audio = Number(other[1])
      add((other[2] ? '导入' : '识别') + '字幕 · 音轨 ' + (audio + 1), 'track-' + key, records[key], audio)
    }
    const match = /^history-(\d+)\.jsonl$/.exec(key)
    if (match) add('历史字幕 · 音轨 ' + (Number(match[1]) + 1), 'legacy-' + match[1], records[key])
  }
  const embedded = Object.keys(records).filter(k => /^internal-\d+$/.test(k))
    .filter(k => !records['embedded.json']?.tracks?.some(t => t.index === Number(k.slice(9))))
    .map(k => records[k])
  const attached = [...(records.external || []), ...(records.added || []), ...embedded]
  for (const [i, entry] of attached.entries()) {
    try {
      add(entry.name, 'private-' + i, parseSubtitleFile(entry.text))
    } catch { /* Other tracks remain usable if a legacy subtitle is malformed. */ }
  }
  const selected = caption ?? (records[base + '.choice.json'] === false ? 'ai' : 'import')
  return options.sort((a,b) => Number(b.origin === selected) - Number(a.origin === selected))
}

export function privateLines(choice, time) {
  if (!choice) return []
  const { segments, language } = choice.data
  return captionLines(segments[timedIndex(segments, time)], 'bilingual', language)
}
