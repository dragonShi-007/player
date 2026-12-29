import { correctionsPrefix, applyCorrections } from './corrections.js'
import { normalizeTranscript, timedIndex } from './video-transcript.js'
import { captionChoices } from './embedded-captions.js'
import { captionLines } from './subtitle-file.js'

const history = 'playback-positions-v1'

// A private item never gets a regular media session. Collect existing local
// edits by library ID, then discard just those records after a verified move.
export function privateRecords(item, storage = localStorage) {
  const edits = { patches: {}, caption: null }
  const keys = []
  if (!item) return { edits, forget() {} }
  const caption = 'caption-track:' + item.id
  for (let i = 0; i < storage.length; i++) {
    const key = storage.key(i)
    if (key === caption) {
      edits.caption = JSON.parse(storage.getItem(key))
      keys.push(key)
    }
    if (!key.startsWith(correctionsPrefix)) continue
    const [kind, id, track, origin] = JSON.parse(key.slice(correctionsPrefix.length))
    if (kind !== 'video' || (id !== item.id && id !== item.positionKey)) continue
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

export function privateCaptions(records, track) {
  if (!records) return []
  const { caption, patches } = records.edits || {}
  const base = 'subtitles-' + track
  const options = []
  function add(name, origin, data) {
    if (!data?.segments?.length) return
    try {
      const clean = normalizeTranscript(data)
      const patch = patches?.[JSON.stringify([track, origin])]
      options.push({ name, origin, data: applyCorrections(clean, patch) })
    } catch { /* A malformed old track must not block video playback. */ }
  }
  add('识别字幕', 'ai', records[base + '.jsonl'])
  add('导入字幕', 'import', records[base + '.imported.jsonl'])
  try {
    for (const choice of captionChoices(records['embedded.json']?.tracks || [])) {
      add(choice.label, choice.id, records['captions-' + choice.id + '.jsonl'] || choice.data)
    }
  } catch {}
  const selected = caption ?? (records[base + '.choice.json'] === false ? 'ai' : 'import')
  return options.sort((a,b) => Number(b.origin === selected) - Number(a.origin === selected))
}

export function privateLines(choice, time) {
  if (!choice) return []
  const { segments, language } = choice.data
  return captionLines(segments[timedIndex(segments, time)], 'bilingual', language)
}
