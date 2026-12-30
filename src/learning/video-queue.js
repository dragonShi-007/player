const collator = new Intl.Collator('zh-CN', { numeric:true, sensitivity:'base' })
const clean = name => name.normalize('NFKC').replace(/\.[a-z][a-z0-9]{1,4}$/i, '').trim()
const title = name => name.replace(/[\s._-]+/g, ' ').trim()

const numeral = /(?:\d{1,4}|[一二两三四五六七八九]?十[一二三四五六七八九]?|[零〇一二两三四五六七八九]{1,4})/.source
const chineseEpisode = new RegExp(String.raw`^(.+?)(?:第\s*(${numeral})\s*季[ ._-]*)?第\s*(${numeral})\s*[集话期]`)

function episodeNumber(value) {
  if (/^\d+$/.test(value)) return Number(value)
  const digits = '零一二三四五六七八九'
  const parts = value.replace(/两/g,'二').replace(/〇/g,'零').split('十')
  if (parts.length === 2) return 10 * digits.indexOf(parts[0] || '一') + digits.indexOf(parts[1])
  return Number(Array.from(value, c => digits.indexOf(c)).join(''))
}

// Require a series title. Bare episode numbers from unrelated folders must never be joined.
export function episode(name) {
  const text = clean(name)
  const chinese = text.match(chineseEpisode)
  const tagged = chinese || text.match(/^(.+?)(?:S(\d{1,2})[ ._-]*E|(?:\b|_)EP?\.?\s*)(\d{1,4})(?!\d)/i)
  const numbered = !tagged && text.match(/^(.+?)[ ._-]+(\d{1,3})$/)
  if (!tagged && !numbered) return null
  const label = title((tagged || numbered)[1])
  if (!label) return null
  return { label, key:label.toLowerCase(), season:episodeNumber(tagged?.[2] || '1'),
    number:episodeNumber(tagged?.[3] || numbered?.[2]) }
}

export function videoGroups(items) {
  const groups = new Map()
  const all = items.map(item => ({ item, ep:episode(item.name) }))
  for (const row of all) {
    const ep = row.ep
    if (!ep) continue
    if (!groups.has(ep.key)) groups.set(ep.key, { name:ep.label, key:ep.key, items:[] })
    groups.get(ep.key).items.push(row)
  }
  const compare = (a,b) => collator.compare(a.ep?.label || a.item.name, b.ep?.label || b.item.name) ||
    (a.ep?.season || 0) - (b.ep?.season || 0) || (a.ep?.number || 0) - (b.ep?.number || 0) ||
    collator.compare(a.item.name,b.item.name) || a.item.id.localeCompare(b.item.id)
  for (const group of groups.values()) group.items = group.items.sort(compare).map(row => row.item)
  return { all:all.sort(compare).map(row => row.item),
    series:[...groups.values()].filter(g=>g.items.length>1).sort((a,b)=>collator.compare(a.name,b.name)) }
}

export function videoQueue(groups, id, mode) {
  const group = groups.series.find(g => g.items.some(item=>item.id===id))
  const items = mode === 'all' || !group ? groups.all : group.items
  const index = items.findIndex(item=>item.id===id)
  const next = index >= 0 ? items[index+1] : null
  return { items, index, next, name: mode !== 'all' && group ? group.name : '全部视频',
    autoplay: !!next && (mode === 'all' || (mode === 'series' && !!group)) }
}
